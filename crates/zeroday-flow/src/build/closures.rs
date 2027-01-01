//! Runs closures and other code that gets a place of its own.
//!
//! Nobody knows how often a closure runs and when. So we put its code where it goes into a call, as a
//! loop that can also run zero times. Code that runs at the same time as the rest of the function, as
//! after `spawn(..)`, is there twice: where it starts and at the end.

use std::collections::HashMap;

use zeroday_ast::{Callable, Kind, NodeId, Place, Through};

use super::calls::OpenCall;
use super::links::Link;
use super::reading::{After, Reading};
use super::{Builder, Exit, FIXED, MAX_TARGETS};
use crate::fields::Path;
use crate::graph::{Action, Handed, StepId, Value, Var};
use crate::library;

/// What an argument can run.
#[derive(Default)]
pub(super) struct Passed {
    /// The variables that hold them.
    of: Vec<Var>,
    pub closures: Vec<NodeId>,
    pub functions: Vec<NodeId>,
    /// Whether it can only be one of these closures.
    is_all: bool,
    /// Whether it can be something else than these closures and functions.
    pub is_unclear: bool,
    /// Whether there is no other code to run, as in `Box::new(|x| x + 1)`.
    is_plain: bool,
}

impl Passed {
    /// Whether this is only a closure, so that nothing happens before somebody runs it.
    pub fn is_closure(&self) -> bool {
        self.is_plain && !self.closures.is_empty()
    }
}

/// Who runs a closure.
pub(super) struct Giver {
    /// The call that gets it, and the number of the argument. `None` if it runs right there.
    pub by: Option<(NodeId, usize)>,
    /// What the closure gets.
    pub inputs: Vec<Value>,
}

/// Code that a function starts, and that shares a value with what comes after it.
/// In `spawn(async { rx.recv() }); tx.send(name);` that is the `async` block.
#[derive(Clone)]
pub(super) enum Late {
    /// An `async` block, or something like `stream!`.
    Async(NodeId),
    /// A closure, what it gets, and the call that gets it, with the number of the argument.
    Closure(NodeId, Value, (NodeId, usize)),
    /// The call of an `async` function, as in `spawn(work(rx))`.
    Call(NodeId),
}

impl Builder<'_> {
    // Putting code somewhere

    /// A closure or an `async` block where it is written. `None` if it is for a call, which then
    /// runs it.
    pub(super) fn read_function(&mut self, reading: &Reading, node: NodeId) -> Option<Value> {
        let Kind::Closure { body, .. } = *self.tree.kind(node) else {
            return Some(self.run_later(node));
        };
        if self.is_passed_on(reading, node) {
            return None;
        }
        // Nobody calls it here, so nothing is known about its inputs.
        let result = self.closure(node, None, |_, _| None);
        Some(self.made_of(body, vec![result]))
    }

    /// Whether a closure, or a `Box` with one, goes into a call. Then that one runs it.
    pub(super) fn is_passed_on(&self, reading: &Reading, node: NodeId) -> bool {
        let mut inner = node;
        for around in self.tree.around(node) {
            let callee = self.tree.name_node(around);
            let called = self
                .tree
                .call(around)
                .map(|call| (call.what, call.receiver));
            match (called, self.tree.behind(around)) {
                (None, Some((_, Through::Ref { .. } | Through::Cast))) => {}
                (Some((Callable::Macro, _)), _) => return true,
                (Some((Callable::Method, receiver)), _) => return receiver != Some(inner),
                // `(|| load(name))()`
                (Some((Callable::Function, _)), _) if callee == inner => {
                    return matches!(self.tree.kind(node), Kind::Closure { .. });
                }
                // A function in a variable or a field can keep the closure and run it later.
                (Some((Callable::Function, _)), _) => {
                    let is_value = matches!(self.tree.kind(callee), Kind::Closure { .. })
                        || self.file.names.variable(callee).is_some()
                        || matches!(reading.value_of(callee), Some(Value::In(..)))
                        || self.constants.contains(&callee)
                        || self.about.picked.contains_key(&self.place(callee));
                    return !is_value && !self.is_err(callee);
                }
                _ => return false,
            }
            inner = around;
        }
        false
    }

    /// Whether some code is a closure that goes into a call, so that nobody needs its value here.
    pub(super) fn is_for_a_call(&mut self, reading: &Reading, node: NodeId) -> bool {
        self.is_passed_on(reading, node) && self.passed(node).is_closure()
    }

    /// Puts the code of a closure here. It can run any number of times. `input` gives the value of an
    /// input, by its node and number. If it is not called here but passed on, `by` is the call that
    /// gets it, and the number of the argument.
    pub(super) fn closure(
        &mut self,
        node: NodeId,
        by: Option<(NodeId, usize)>,
        input: impl Fn(NodeId, usize) -> Option<Value>,
    ) -> Value {
        let Kind::Closure { params, .. } = self.tree.kind(node) else {
            return FIXED;
        };
        let result = self.new_value();
        self.set(node, result, Vec::new());
        let (head, after, done) = (self.new_block(), self.new_block(), self.new_block());
        self.go(head, None);
        self.go(after, None);
        self.current = head;
        let inputs = params.iter().enumerate();
        let inputs = inputs.map(|(number, &param)| input(param, number).unwrap_or(FIXED));
        let inputs = inputs.collect();
        self.run_body(node, result, Some(Giver { by, inputs }));
        self.go(done, None);
        self.current = done;
        self.go(head, None);
        self.go(after, None);
        self.current = after;
        Value::In(result, node, Path::WHOLE)
    }

    /// Code in an `async` block or in `stream! { yield x; }`. It may never run to
    /// its end, or not run at all.
    fn run_later(&mut self, node: NodeId) -> Value {
        if self.uses_shared(node)
            && let Some(late) = &mut self.late
        {
            late.push(Late::Async(node));
        }
        let result = self.new_value();
        let after = self.new_block();
        self.set(node, result, Vec::new());
        self.go(after, None);
        self.split(None);
        self.run_body(node, result, None);
        self.go(after, None);
        self.current = after;
        Value::In(result, node, Path::WHOLE)
    }

    /// The body of a closure or `async` block, to its end.
    fn run_body(&mut self, node: NodeId, result: Var, giver: Option<Giver>) {
        let known = self.late.as_ref().map_or(0, Vec::len);
        let leave = self.new_block();
        self.exits.push(Exit { leave, result });
        self.read_code(node, After::Leaves, giver);
        self.exits.pop();
        self.current = leave;
        self.run_late(known);
    }

    /// Runs some code again, as if it was written here. Gives its value.
    pub(super) fn on_its_own(&mut self, code: NodeId) -> Value {
        let after = self.new_block();
        let value = self.read_code(code, After::GoesOn(after), None);
        self.current = after;
        value
    }

    /// At the end of a function, puts code there that may run last. `known` is how
    /// much of it was there before the function.
    pub(super) fn run_late(&mut self, known: usize) {
        let Some(mut late) = self.late.take() else {
            return;
        };
        for code in late.drain(known..) {
            if self.is_full_of_copies() {
                break;
            }
            match code {
                Late::Async(node) => self.run_later(node),
                Late::Closure(node, given, by) => {
                    self.closure(node, Some(by), |param, _| Some(given.read_at(param)))
                }
                Late::Call(node) => self.on_its_own(node),
            };
        }
        self.late = Some(late);
    }

    /// The variables of an input also get what a function gives to it by itself. `first` is the first
    /// step of the input, and `number` says which one it is.
    pub(super) fn hand_over(
        &mut self,
        param: NodeId,
        pattern: NodeId,
        (call, argument): (NodeId, usize),
        (first, number): (usize, usize),
    ) {
        let handed = Handed {
            call,
            argument,
            input: Some(number),
        };
        let steps = (first..self.steps.len()).map(|step| (StepId(step as u32), handed));
        self.inputs_of_closures.extend(steps);
        let bindings = self.tree.inside(pattern);
        let bindings = bindings.filter(|&id| matches!(self.tree.kind(id), Kind::Binding { .. }));
        let vars: Vec<Var> = bindings.filter_map(|id| self.variable(id)).collect();
        if vars.is_empty() {
            return;
        }
        let given = self.new_value();
        self.step(param, Action::Given(given, handed));
        for var in vars {
            let value = Value::In(given, param, Path::WHOLE);
            self.step(param, Action::Add(var, Path::WHOLE, value));
        }
    }

    // What a call can run

    /// The closures and functions that some code can be, as in `list.map(run)` after
    /// `let run = |x| x + 1`. They can also be in a `Box`, or at the end of a block.
    pub(super) fn passed(&mut self, code: NodeId) -> Passed {
        /// Nobody reads a longer one either.
        const MAX_NODES: usize = 100;

        let mut passed = Passed {
            is_all: true,
            is_plain: true,
            ..Passed::default()
        };
        let mut todo = vec![code];
        let mut count = 0;
        while let Some(code) = todo.pop() {
            count += 1;
            if count > MAX_NODES {
                passed.is_all = false;
                passed.is_unclear = true;
                break;
            }
            if let Some(call) = self.tree.call(code)
                && let ([arg], true) = (call.args, call.is_function())
                && self.is_wrapper(self.tree.name_node(code))
            {
                todo.push(*arg);
                continue;
            }
            if let Some((value, through)) = self.tree.behind(code)
                && let Through::Ref { .. } | Through::Cast | Through::Block { .. } = through
            {
                passed.is_plain &= !matches!(through, Through::Block { .. });
                todo.push(value);
                continue;
            }
            match self.tree.kind(code) {
                Kind::Closure { .. } => passed.closures.push(code),
                Kind::If {
                    then,
                    otherwise: Some(otherwise),
                    ..
                } => {
                    passed.is_plain = false;
                    todo.extend([*otherwise, *then]);
                }
                Kind::Match { arms, .. } => {
                    passed.is_plain = false;
                    todo.extend(arms.iter().filter_map(|&arm| match self.tree.kind(arm) {
                        Kind::Arm { body, .. } => Some(*body),
                        _ => None,
                    }));
                }
                Kind::Path { .. } => match self.variable(code) {
                    Some(var) => {
                        let closures = self.closures.get(&var);
                        let functions = self.functions.get(&var);
                        passed.is_all &= closures.is_some() && functions.is_none();
                        passed.is_unclear |= closures.is_none() && functions.is_none();
                        passed.is_unclear |= self.unclear.contains(&var);
                        passed.closures.extend(closures.into_iter().flatten());
                        passed.functions.extend(functions.into_iter().flatten());
                        passed.of.push(var);
                    }
                    None => {
                        passed.is_all = false;
                        let names = self.file.names.globals(code);
                        let name = self.tree.kind(code).name();
                        let name = name.map_or("", |name| self.text(name));
                        if !names.is_empty() && !library::is_plain_value(self.project, name, names)
                        {
                            passed.functions.push(code);
                        }
                    }
                },
                _ => {
                    passed.is_all = false;
                    passed.is_unclear = true;
                }
            }
        }
        passed
    }

    /// Notes that a variable is now a function, if it is one.
    pub(super) fn name_function(&mut self, var: Var, code: NodeId) {
        let Passed {
            closures,
            functions,
            is_all,
            is_unclear,
            ..
        } = self.passed(code);
        if is_unclear {
            self.unclear.insert(var);
        }
        let add = |all: &mut HashMap<Var, Vec<NodeId>>, new: Vec<NodeId>| {
            let known = all.entry(var).or_default();
            for code in new {
                if !known.contains(&code) {
                    known.push(code);
                }
            }
        };
        if !closures.is_empty() {
            add(&mut self.closures, closures);
            if !is_all {
                // It can also be something else.
                add(&mut self.functions, Vec::new());
            }
        }
        if !functions.is_empty() {
            add(&mut self.functions, functions);
        }
    }

    /// The closures that a rule asks for, with the number of the argument. See [`Call::itself`].
    pub(super) fn picked_closures(&mut self, passed: &[Passed]) -> Vec<(usize, Value)> {
        let mut picked = Vec::new();
        for (number, passed) in passed.iter().enumerate() {
            for &code in &passed.closures {
                if self.about.picked.contains_key(&self.place(code)) {
                    picked.push((number, self.if_picked(code, FIXED)));
                }
            }
        }
        picked
    }

    /// Runs the closures in the arguments, and says which arguments those are. What they give
    /// back takes the place of the argument.
    pub(super) fn run_passed(&mut self, open: &mut OpenCall) -> Vec<usize> {
        let mut given = self.given_to_closures(open);
        let mut numbers: Vec<usize> = (0..open.passed.len()).collect();
        // `map(Err)` is the same as `map(|e| Err(e))`.
        numbers.retain(|&number| {
            !open.passed[number].closures.is_empty() || self.is_err(open.args[number])
        });
        // `pipe(|| read(), |x| run(x))` can give the result of one to another, so
        // those without an input come first.
        let has_input = |&code: &NodeId| match self.tree.kind(code) {
            Kind::Closure { params, .. } => !params.is_empty(),
            _ => false,
        };
        numbers.sort_by_key(|&number| open.passed[number].closures.iter().any(has_input));
        // Code that somebody wrote has a few at most.
        let share_results = numbers.len() <= MAX_TARGETS
            && self
                .name_of(open.node)
                .is_none_or(|name| library::passes(self.project.libraries(), name).is_none());
        for &number in &numbers {
            let result = self.run_argument(open, number, &given);
            open.values[number] = result;
            if share_results {
                given.push(result);
            }
        }
        numbers.sort_unstable();
        numbers
    }

    /// Everything that a call can give to its closures.
    fn given_to_closures(&self, open: &OpenCall) -> Vec<Value> {
        let mut given: Vec<Value> = open.values.iter().copied().chain(open.function).collect();
        // After `handlers.add(|request| ..)`, nobody gives the other handlers to this one. But
        // the `retain` of a library gives it the names of the handlers.
        let calls = self.project.calls();
        let is_own = || {
            !calls
                .named_targets(self.project, self.place(open.node))
                .is_empty()
        };
        if let Some(&receiver) = open.receiver()
            && is_own()
            && let Some(ty) = self.project.type_of(self.place(receiver))
            && self.about.fields.only_holds_functions(&ty.name)
        {
            given[0] = FIXED;
        }
        given
    }

    /// Runs the closures in one argument. They can get everything that is `given`.
    fn run_argument(&mut self, open: &OpenCall, number: usize, given: &[Value]) -> Value {
        let node = open.node;
        let name = self.name_of(node);
        let given = &*self.given_to(open, number, given);
        let gets_an_error = number == 1
            && !self.follows_errors()
            && name.is_some_and(|name| library::gives_the_error(self.project.libraries(), name))
            && open
                .receiver()
                .is_some_and(|&receiver| self.has_harmless_error(receiver, 0));
        let names = self.file.names.globals(self.tree.name_node(node));
        let is_state = library::gives_state(self.project.libraries(), names);
        let any = match *given {
            _ if gets_an_error => FIXED,
            // The others are no state.
            [state, ..] if is_state => state,
            [only] => only,
            _ => self.made_of(node, given.to_vec()),
        };
        // Your own function can give anything to it.
        let any = match open.keeps_fields || is_state {
            true => any,
            false => any.part(Path::VAGUE),
        };
        // `list.retain_mut(|item| ..)` lets the closure change the list, and so can a method of
        // your own.
        if open.has_receiver
            && (name.is_some_and(|name| library::gives_a_part(self.project.libraries(), name))
                || self.changes_itself(node))
            && let Value::In(item, ..) = any
        {
            let list = self.behind(open.values[0], true).into_iter();
            let items = list.map(|link| Link {
                is_an_item: true,
                ..link
            });
            let items = items.map(|link| open.link(link)).collect();
            self.point_to(item, items);
        }
        let (project, state) = (self.project, self.place(open.args[0]));
        let input = |param, _| match given.len() {
            _ if is_state => {
                let place = Place {
                    node: param,
                    ..state
                };
                let part = match library::gets_all_of_state(project, state, place) {
                    true => any,
                    false => any.part(Path::VAGUE),
                };
                library::is_state(project, place).then_some(part)
            }
            0 | 1 => Some(any),
            _ => Some(any.read_at(param)),
        };
        let by = (node, number);
        let Passed { of, closures, .. } = &open.passed[number];
        let results = match self.is_err(open.args[number]) {
            true => vec![self.new_error(open.args[number], any)],
            false => self.run_closures(of, closures, Some(by), input),
        };
        if self.late.is_some()
            && name.is_some_and(|name| library::may_run_later(self.project.libraries(), name))
        {
            let used = closures.iter().filter(|&&code| self.uses_shared(code));
            let used: Vec<_> = used.map(|&code| Late::Closure(code, any, by)).collect();
            if let Some(late) = &mut self.late {
                late.extend(used);
            }
        }
        match results[..] {
            [result] => result,
            _ => self.made_of(node, results),
        }
    }

    /// Puts the code of closures here, one after another. While we are in them,
    /// the variables `of` that hold them have none, so that this ends. For `by`, see
    /// [`Builder::closure`].
    pub(super) fn run_closures(
        &mut self,
        of: &[Var],
        closures: &[NodeId],
        by: Option<(NodeId, usize)>,
        input: impl Fn(NodeId, usize) -> Option<Value>,
    ) -> Vec<Value> {
        let known = of.iter().filter_map(|&var| {
            let known = self.closures.insert(var, Vec::new())?;
            Some((var, known))
        });
        let known: Vec<_> = known.collect();
        let mut results = Vec::new();
        for &closure in closures {
            if self.is_full_of_copies() {
                break;
            }
            results.push(self.closure(closure, by, &input));
        }
        // The first one is right if a variable is in there twice.
        self.closures.extend(known.into_iter().rev());
        results
    }

    /// Whether some code uses a value that other code can change at the same time.
    pub(super) fn uses_shared(&self, code: NodeId) -> bool {
        let is_shared = |var: &Var| {
            let note = &self.notes[var.0 as usize];
            note.is_shared || note.belongs_to_caller
        };
        self.tree.inside(code).any(|id| {
            let is_name = matches!(self.tree.kind(id), Kind::Path { .. });
            let variable = is_name.then(|| self.file.names.variable(id)).flatten();
            let var = variable.and_then(|variable| self.known.get(&variable));
            var.is_some_and(|var| {
                let note = &self.notes[var.0 as usize];
                is_shared(var)
                    || note
                        .targets
                        .iter()
                        .chain(&note.owner)
                        .any(|link| is_shared(&link.to))
            })
        })
    }
}
