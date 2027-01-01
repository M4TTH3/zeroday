//! Goes through the steps of a function, and adds to the graph what each of them means.
//!
//! A value without a name gets no step here. Whoever reads it reads the variable behind it, so
//! `f(&user.name)` is one step with the part `name` of `user`.

use std::ops::RangeInclusive;
use std::rc::Rc;

use zeroday_ast::steps::{
    self, BuiltIn, Callee, Const, EndKind, Mark, Part, Reader, Shape, Sign, Spot, StepKind,
};
use zeroday_ast::{ExitKind, InputCode, Kind, NodeId, VariableId};

use super::closures::Giver;
use super::reading::{After, Code, Reading, Role};
use super::{Builder, FIXED, Link};
use crate::fields::Path;
use crate::graph::{About, Action, Value, Var};

impl Builder<'_> {
    /// Adds the steps of some code to the current block and to new ones. Gives its value if the code
    /// around it goes on.
    pub(super) fn read_code(&mut self, root: NodeId, after: After, giver: Option<Giver>) -> Value {
        let Some(code) = self.code_of(root, after) else {
            return FIXED;
        };
        let others = 1..code.body.blocks.len();
        let blocks = std::iter::once(self.current).chain(others.map(|_| self.new_block()));
        let blocks = blocks.collect();
        let mut reading = Reading::new(Rc::clone(&code), after, giver, blocks);
        for (number, block) in code.body.blocks.iter().enumerate() {
            self.current = reading.blocks[number];
            for (place, step) in block.steps.iter().enumerate() {
                if self.is_full() {
                    return FIXED;
                }
                // Nobody asks for the value of `panic!()`.
                let is_over = is_over(block, place);
                self.read_step(&mut reading, step, is_over);
            }
            let is_endless = matches!(
                block.steps.last().map(|step| &step.kind),
                Some(StepKind::Mark(Mark::Endless))
            );
            self.read_end(&mut reading, &block.end, is_endless);
            if self.is_on_the_way(block) {
                self.on_the_way.insert(reading.blocks[number]);
            }
        }
        reading.result
    }

    /// Whether a block is no code of its own. An empty `else` of an `if` is.
    fn is_on_the_way(&self, block: &steps::Block) -> bool {
        // Some code can leave in the middle, such as `x?`, or a macro of the project.
        let is_exit = matches!(block.end.kind, EndKind::Leave { how: Some(how), .. }
            if how != ExitKind::End)
            && block
                .steps
                .iter()
                .all(|step| step.node == block.end.node && !step.is_done);
        let is_in_an_if = |node| {
            let around = self.tree.around(node).next();
            around.is_some_and(|id| matches!(self.tree.kind(id), Kind::If { .. }))
        };
        let is_nothing = |step: &steps::Step| match step.kind {
            StepKind::Mark(Mark::Answer { is: false, .. }) => !is_in_an_if(step.node),
            // For a build without `#[cfg(unix)] a()`, and for the no of `a && b`.
            StepKind::Const {
                value: Const::Nothing | Const::Bool(false),
                ..
            } => !step.is_done,
            _ => false,
        };
        is_exit || block.steps.iter().all(is_nothing)
    }

    fn code_of(&mut self, root: NodeId, after: After) -> Option<Rc<Code>> {
        let is_question = matches!(after, After::Asks(..));
        if let Some(known) = self.codes.get(&(root, is_question)) {
            return known.clone();
        }
        let place = self.place(root);
        let language = self.tree.language();
        let body = language.and_then(|language| match is_question {
            true => language.question(self.project, place, Reader::Data),
            false => language.body(self.project, place, Reader::Data),
        });
        let code = body.map(|body| Rc::new(Code::new(body)));
        self.codes.insert((root, is_question), code.clone());
        code
    }

    // Steps

    fn read_step(&mut self, reading: &mut Reading, step: &steps::Step, is_over: bool) {
        let node = step.node;
        step.kind.each_read(&mut |var| self.read_name(reading, var));
        let (to, value) = match &step.kind {
            StepKind::Input { to, first, last } => {
                return self.read_input(reading, node, *to, *first as usize..=*last as usize);
            }
            StepKind::Const { to, value } => match (reading.code.roles[to.index()], *value) {
                // `let a;` gives it no value yet, and some builds have no `#[cfg(unix)] { a }`.
                (Role::Named(_) | Role::Answer, _) | (_, Const::Nothing) => return,
                (_, Const::Bool(is)) => (*to, Value::Fixed(Some(is))),
                (_, Const::Name(name)) if self.constants.contains(&name) => {
                    (*to, self.constant(name))
                }
                _ => (*to, FIXED),
            },
            // The error of `x?`.
            StepKind::Copy { to, from }
                if reading.code.body.names[to.index()].is_none()
                    && from.parts[..] == [Part::Error] =>
            {
                reading.values[to.index()] = self.error_to_return(reading, from.var);
                return;
            }
            // `a` gets another value before somebody reads this copy of it.
            StepKind::Copy { to, from } if reading.code.is_kept[to.index()] => {
                let value = self.read_spot(reading, node, from);
                let copy = self.new_value();
                self.set(node, copy, vec![value]);
                (*to, Value::In(copy, node, Path::WHOLE))
            }
            // The last value of a branch.
            StepKind::Copy { to, from } if reading.code.roles[to.index()] == Role::Result => {
                (*to, reading.value(from.var))
            }
            StepKind::Copy { to, from } | StepKind::Ref { to, of: from, .. } => {
                let value = self.read_spot(reading, node, from);
                if let Role::Named(name) = reading.code.roles[to.index()] {
                    return self.fill(reading, step, name, from, value);
                }
                (*to, value)
            }
            StepKind::Op { to, sign, args } => (*to, self.operate(reading, node, *sign, args)),
            StepKind::Make { to, what, .. }
                if *what != Shape::Result && self.is_no_value(reading, node, *to) =>
            {
                return;
            }
            StepKind::Make {
                to,
                what,
                parts,
                base,
            } => match (what, &parts[..]) {
                // What `x?` and `bail!` give back.
                (Shape::Result, &[(_, inside)])
                    if !step.is_done || self.to_answer.around.contains(&node) =>
                {
                    reading.values[to.index()] = reading.values[inside.index()];
                    reading.sources[to.index()] = Some(node);
                    return;
                }
                (Shape::Result, &[(part, inside)]) => {
                    match self.make_result(reading, node, part, inside) {
                        Some(value) => (*to, value),
                        None => return,
                    }
                }
                _ => (*to, self.make_parts(reading, node, *what, parts, *base)),
            },
            StepKind::Call { to, callee, args } => {
                match self.read_call(reading, node, *callee, args) {
                    Some(value) => (*to, value),
                    None => return,
                }
            }
            StepKind::Function { to, .. } => match self.read_function(reading, node) {
                Some(value) => (*to, value),
                None => return,
            },
            // The text of an error that nobody follows.
            StepKind::Unknown { .. } if !step.is_done && !self.follows_errors() => return,
            StepKind::Unknown { to, uses } => {
                let values = uses.iter().map(|&var| reading.value(var)).collect();
                (*to, self.mixed(node, values))
            }
            StepKind::Replace { at, from } => {
                return self.write(reading, node, at, *from, false);
            }
            StepKind::Add { at, from, .. } => return self.write(reading, node, at, *from, true),
            StepKind::Mark(Mark::Answer {
                is,
                only_no_error: false,
            }) => return self.says(node, *is),
            StepKind::Mark(Mark::Done) => return self.done(reading, node),
            StepKind::Mark(_) => return,
        };
        self.note_reference(reading, step);
        self.gets(reading, node, to, value, is_over);
    }

    /// Remembers what the code of a step can change, and whether that is an item of a list.
    fn note_reference(&mut self, reading: &Reading, step: &steps::Step) {
        let (of, is_mutable, is_same) = match &step.kind {
            StepKind::Ref { of, is_mutable, .. } => (of, *is_mutable, false),
            StepKind::Copy { from, .. } => (from, false, from.parts.is_empty()),
            StepKind::Op { sign, args, .. } => {
                if let &[only] = &args[..]
                    && let Some(before) = reading.code_of(only)
                {
                    self.same_reference(before, step.node, *sign == Sign::As);
                }
                return;
            }
            _ => return,
        };
        let mut parts = of.parts.iter();
        if parts.any(|part| matches!(part, Part::At(_) | Part::Slice | Part::Any)) {
            self.items.insert(step.node);
        }
        if is_mutable {
            self.lent.insert(step.node);
        }
        if let Some(before) = reading.code_of(of.var) {
            self.same_reference(before, step.node, is_same);
        }
    }

    /// Notes that some code gives a part of what other code gives. `is_same` is for all of it.
    fn same_reference(&mut self, before: NodeId, code: NodeId, is_same: bool) {
        if self.items.contains(&before) {
            self.items.insert(code);
        }
        if is_same && self.lent.contains(&before) {
            self.lent.insert(code);
        }
    }

    /// Puts the value of a variable with a name where the next step looks for it. Its code is where
    /// it was created, because that has a type.
    pub(super) fn read_name(&mut self, reading: &mut Reading, var: steps::Var) {
        if let Some(name) = reading.name_of(var) {
            let code = self.file.names.created_at(name);
            let value = Value::In(self.named(name), code, Path::WHOLE);
            reading.values[var.index()] = Some(value);
            reading.sources[var.index()] = Some(code);
        }
    }

    /// Gives a variable without a name its value.
    fn gets(
        &mut self,
        reading: &mut Reading,
        node: NodeId,
        to: steps::Var,
        value: Value,
        is_over: bool,
    ) {
        let place = to.index();
        if reading.code.roles[place] != Role::Result {
            // Without this, the last step of `x?` would look like the error that it takes out.
            let is_all = !is_over && {
                let mut values = reading.code.body.values_of(node);
                values.any(|var| var == to)
            };
            reading.values[place] = Some(value);
            reading.sources[place] = Some(node);
            if is_all {
                reading.values[place] = Some(self.finished(reading, node, Some(to), value));
            }
            return;
        }
        let var = match reading.values[place] {
            Some(Value::In(var, ..)) => var,
            _ => self.new_value(),
        };
        match self.tree.kind(node) {
            // Each round of the loop around it can add another one.
            Kind::Break { .. } => self.add(node, var, value),
            _ => self.set(node, var, vec![value]),
        }
        reading.values[place] = Some(Value::In(var, node, Path::WHOLE));
    }

    /// All of some code has run.
    fn done(&mut self, reading: &mut Reading, node: NodeId) {
        match *self.tree.kind(node) {
            Kind::Let {
                pattern,
                value: Some(code),
                otherwise: None,
                ..
            } if !self.is_another_type(node) => self.share_all(node, pattern, code),
            _ if let Some(input) = self.tree.input(node) => {
                return self.input_done(reading, node, input.pattern);
            }
            // They have no value. For `a = b`, a rule finds what goes in at the `b`.
            Kind::Arm { .. }
            | Kind::AnyOf { .. }
            | Kind::Assign { .. }
            | Kind::Binding { .. }
            | Kind::Break { .. }
            | Kind::Continue { .. }
            | Kind::Literal(_)
            | Kind::Path { .. }
            | Kind::Pattern { .. }
            | Kind::Return { .. } => return,
            _ => {}
        }
        let code = Rc::clone(&reading.code);
        let var = code.body.values_of(node).next();
        let Some(var) = var.filter(|var| !matches!(code.roles[var.index()], Role::Named(_))) else {
            self.finished(reading, node, None, FIXED);
            return;
        };
        let place = var.index();
        // For `x?`, the value comes after the question. That of a function or a block never does.
        let is_result = code.roles[place] == Role::Result;
        if !is_result
            && reading
                .real_maker(var)
                .is_some_and(|step| step.node == node)
        {
            return;
        }
        let is_new = reading.sources[place].replace(node).is_none();
        let value = match reading.value(var) {
            // The result of an `if`.
            value if is_new => value.read_at(node),
            value => value,
        };
        reading.values[place] = Some(self.finished(reading, node, Some(var), value));
    }

    /// The value of some code is there now. A rule can ask for it, and it can be what the function
    /// gives.
    fn finished(
        &mut self,
        reading: &Reading,
        node: NodeId,
        var: Option<steps::Var>,
        value: Value,
    ) -> Value {
        if self.to_answer.code.remove(&node) {
            return self.answer(reading, node, var, value);
        }
        if !self.about.picked.contains_key(&self.place(node)) {
            return value;
        }
        // In `list.map(run)`, nobody reads what is in `run`.
        let is_name = matches!(self.tree.kind(node), Kind::Path { .. });
        if is_name && self.is_for_a_call(reading, node) {
            return value;
        }
        let is_apart = var.is_some_and(|var| {
            // Whoever writes to it asks for it there. For `a == b` and an earlier question, it is
            // about what they compare.
            reading.code.is_written_to[var.index()]
                || self.is_asked(reading, var) && self.asks_for_parts(reading, var)
        });
        match is_apart {
            true => value,
            false => self.if_picked(node, value),
        }
    }

    /// Whether nobody needs what some code makes. That is so for the left side of
    /// `(a, b) = (c, d)`, and for the right side of `let (Some(a), Some(b)) = (c, d) else {}`.
    fn is_no_value(&self, reading: &Reading, node: NodeId, var: steps::Var) -> bool {
        let is_in_let = || {
            let around = self.tree.around(node).next();
            around.is_some_and(|id| matches!(self.tree.kind(id), Kind::Let { .. }))
        };
        match reading.code.roles[var.index()] {
            Role::Unused => true,
            _ => !reading.code.is_read[var.index()] && is_in_let(),
        }
    }

    /// What an operator gives.
    fn operate(
        &mut self,
        reading: &Reading,
        node: NodeId,
        sign: Sign,
        args: &[steps::Var],
    ) -> Value {
        let sign = match sign {
            Sign::Written(sign) => self.text(sign),
            // Both only give a yes or a no.
            Sign::Equal | Sign::NotEqual => "==",
            Sign::As => "as",
        };
        match (sign, args) {
            ("!", &[only]) => match reading.value(only) {
                Value::Fixed(known) => Value::Fixed(known.map(|known| !known)),
                value => self.made_of(node, vec![value.read_at(node)]),
            },
            (_, &[only]) => reading.value(only).read_at(node),
            ("==" | "!=" | "<" | ">" | "<=" | ">=", _) => FIXED,
            _ => {
                let parts = args.iter().map(|&var| reading.value(var)).collect();
                self.mixed(node, parts)
            }
        }
    }

    /// What a call gives. `None` if it runs at another place.
    fn read_call(
        &mut self,
        reading: &Reading,
        node: NodeId,
        callee: Callee,
        args: &[steps::Var],
    ) -> Option<Value> {
        let value = args.first().map_or(FIXED, |&first| reading.value(first));
        let changing = |builder: &Self, value| {
            let source = args.first().and_then(|&first| reading.source(first));
            source.map_or(value, |source| builder.unless_changing(source, value))
        };
        Some(match callee {
            Callee::BuiltIn(BuiltIn::Await) => changing(self, value.read_at(node)),
            Callee::BuiltIn(BuiltIn::Next) => changing(self, value),
            Callee::BuiltIn(BuiltIn::Into) => {
                let error = reading.values[args.first()?.index()]?;
                self.ask_about(node, vec![error], About::NewError)
            }
            Callee::BuiltIn(BuiltIn::Yield) => {
                self.hand_out(node, value);
                FIXED
            }
            _ => return self.any_call(reading, node, callee, args),
        })
    }

    /// In `stream! { yield x; }`, the result of the macro has `x`.
    fn hand_out(&mut self, node: NodeId, value: Value) {
        if let Some(exit) = self.exits.last() {
            self.add(node, exit.result, value);
        }
    }

    // Variables

    fn read_input(
        &mut self,
        reading: &mut Reading,
        param: NodeId,
        to: steps::Var,
        numbers: RangeInclusive<usize>,
    ) {
        let Some(InputCode { pattern, .. }) = self.tree.input(param) else {
            return;
        };
        let name = match reading.code.roles[to.index()] {
            Role::Named(_) => self.variable(pattern),
            _ => None,
        };
        let value = match &reading.giver {
            Some(giver) => {
                let given = giver.inputs.get(*numbers.end()).copied().unwrap_or(FIXED);
                reading.input = (self.steps.len(), *numbers.end());
                match name {
                    Some(var) => {
                        let given = self.if_picked(pattern, given);
                        self.set(param, var, vec![given]);
                        return;
                    }
                    None => self.input_of_closure(param, given),
                }
            }
            None => self.input(param, pattern, name, numbers),
        };
        reading.values[to.index()] = Some(value);
        reading.sources[to.index()] = Some(param);
    }

    /// An input of the function itself.
    pub(super) fn input(
        &mut self,
        param: NodeId,
        pattern: NodeId,
        name: Option<Var>,
        numbers: RangeInclusive<usize>,
    ) -> Value {
        let input = name.unwrap_or_else(|| self.new_value());
        let belongs_to_caller = self.belongs_to_caller(param);
        self.note(input).belongs_to_caller = belongs_to_caller;
        if self.finds_given {
            self.mark_input(input, param);
        }
        let code = name.map_or(param, |_| pattern);
        let is_seen = belongs_to_caller || self.can_change_inside(code);
        let is_own_copy = matches!(self.tree.kind(pattern), Kind::Binding { mutable: true, .. });
        let variable = &mut self.vars[input.0 as usize];
        variable.is_seen_by_caller = is_seen;
        variable.is_own_copy = is_own_copy;
        let is_sure = numbers.start() == numbers.end();
        for number in numbers {
            self.step(param, Action::Input(input, number));
        }
        if !is_sure {
            // It is not known to be `true` or `false`.
            self.step(param, Action::Add(input, Path::WHOLE, FIXED));
        }
        Value::In(input, param, Path::WHOLE)
    }

    fn input_done(&mut self, reading: &Reading, param: NodeId, pattern: NodeId) {
        if let Some(by) = reading.giver.as_ref().and_then(|giver| giver.by) {
            self.hand_over(param, pattern, by, reading.input);
        }
    }

    /// Puts a value into a variable with a name.
    pub(super) fn fill(
        &mut self,
        reading: &Reading,
        step: &steps::Step,
        name: VariableId,
        from: &Spot,
        value: Value,
    ) {
        let node = step.node;
        if let Kind::Assign {
            target,
            value: code,
            ..
        } = *self.tree.kind(node)
        {
            let var = self.named(name);
            let value = self.if_picked(node, value);
            if let Kind::Path { .. } = self.tree.kind(target) {
                self.name_function(var, code);
            }
            let value = match self.target_of(target, var) {
                Some(name) => self.if_picked(name, value),
                None => value,
            };
            return self.set(node, var, vec![value]);
        }
        let statement = self.statement_of(node);
        let value = self.if_picked(node, value);
        let var = self.named(name);
        if let (Value::In(from, _, part), StepKind::Ref { is_mutable, .. }) = (value, &step.kind)
            && *is_mutable
        {
            let link = Link {
                part,
                ..Link::whole(from)
            };
            self.point_to(var, vec![link]);
        }
        self.set(statement, var, vec![value]);
        if reading.is_one_of_several(from) {
            self.is_one_of_several(var);
        }
        // `let run = load;`
        if from.parts.is_empty()
            && !self.is_another_type(statement)
            && let Some(code) = reading.source(from.var)
            && !matches!(self.tree.kind(code), Kind::Named { .. })
        {
            self.name_function(var, code);
        }
    }

    /// The name of a variable on the left side of `name = a` or `(name, _) = a`.
    fn target_of(&mut self, target: NodeId, var: Var) -> Option<NodeId> {
        let mut todo = vec![target];
        while let Some(code) = todo.pop() {
            match self.tree.kind(code) {
                Kind::List { items } => todo.extend(items.iter().rev()),
                Kind::Path { .. } if self.variable(code) == Some(var) => return Some(code),
                _ => {}
            }
        }
        None
    }

    /// The code that gives a variable of a pattern its value, such as the `let`. For an arm of a
    /// `match`, that is its pattern.
    pub(super) fn statement_of(&self, binding: NodeId) -> NodeId {
        let is_pattern = |node| {
            matches!(
                self.tree.kind(node),
                Kind::AnyOf { .. }
                    | Kind::Binding { .. }
                    | Kind::Named { .. }
                    | Kind::Pattern { .. }
            )
        };
        if !is_pattern(binding) {
            return binding;
        }
        let mut pattern = binding;
        for around in self.tree.around(binding) {
            match self.tree.kind(around) {
                _ if is_pattern(around) => pattern = around,
                // `matches!(x, Some(y) if y > 1)` is a `match` with one arm.
                Kind::Arm { .. } => {
                    let code = self.tree.around(around).nth(1);
                    return code
                        .filter(|&code| self.is_matches(code))
                        .unwrap_or(pattern);
                }
                _ => return around,
            }
        }
        pattern
    }

    fn is_matches(&self, code: NodeId) -> bool {
        self.library_macro(code) == Some("matches")
    }

    /// Whether this is something like `let user: &User = &guard;`, where the value turns into one
    /// of another type.
    pub(super) fn is_another_type(&self, statement: NodeId) -> bool {
        match *self.tree.kind(statement) {
            Kind::Let {
                pattern,
                ty: Some(_),
                value: Some(code),
                otherwise: None,
            } => self.is_a_reference(pattern, code) && self.is_changing(code),
            _ => false,
        }
    }

    /// `at = from`, or `at += from`. The variable leads to the place.
    fn write(
        &mut self,
        reading: &Reading,
        node: NodeId,
        at: &Spot,
        from: steps::Var,
        is_added: bool,
    ) {
        let from = self.if_picked(node, reading.value(from));
        // Mostly there is a reference to the part, and the code of that is `user.name`.
        let target = match at.parts[..] {
            [] => reading.source(at.var).unwrap_or(node),
            _ => node,
        };
        if let (Some(var), Kind::Assign { value, .. }) =
            (self.variable(target), self.tree.kind(node))
        {
            self.name_function(var, *value);
        }
        let from = self.if_picked(target, from);
        let place = match self.set_through_a_method(target) {
            // For us, `*request.uri_mut() = a` is `request.uri_mut(a)`.
            Some((call, receiver)) => self.write_through(reading, call, receiver, from),
            None => self.read_spot(reading, target, at),
        };
        // But `left -= 4` reads what was in there.
        if is_added {
            self.if_picked(target, place);
        }
        // `user.name = a` leaves nothing of the old name.
        let replaced = match place {
            Value::In(var, ..) if !is_added && reading.is_a_field(at) => Some(var),
            _ => None,
        };
        let links = self.behind(place, true).into_iter();
        for link in links.filter(|link| !link.is_shared) {
            let (var, part) = (link.to, link.part);
            let is_all_new = !part.is_vague() && !link.is_an_item;
            self.link_part(var, part, from);
            let action = match replaced == Some(var) && is_all_new {
                true => Action::Replace(var, target, part, from),
                false => Action::Add(var, part, from),
            };
            self.step(node, action);
        }
    }
}

/// Whether a function never goes on after one of its steps, as after `panic!()`. The steps after it
/// only make the error.
fn is_over(block: &steps::Block, place: usize) -> bool {
    let node = block.steps[place].node;
    let stops = match block.end.kind {
        EndKind::Leave { how: Some(_), .. } | EndKind::Never => block.end.node == node,
        _ => false,
    };
    stops && {
        let mut others = block.steps[place + 1..].iter();
        others.all(|step| step.node == node && !step.is_done)
    }
}
