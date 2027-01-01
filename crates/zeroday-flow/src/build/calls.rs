//! Puts a call together: what goes in, what it can change, and what its result is a part of.

use std::collections::{BTreeSet, HashMap};

use zeroday_ast::steps::{self, Callee};
use zeroday_ast::{CallFact, Kind, NodeId, macro_name};

use super::closures::{Late, Passed};
use super::links::Link;
use super::reading::Reading;
use super::{Builder, FIXED};
use crate::fields::Path;
use crate::graph::{About, Action, Call, Change, Value, Var};
use crate::library;

/// An argument of a call. The receiver of a method is one too.
#[derive(Clone, Copy)]
pub(super) struct Arg {
    pub code: NodeId,
    pub value: Value,
    /// Whether this is exactly what the call gets. The value of any other one can still turn into
    /// something else on the way, and that of a closure is what it gives back.
    pub is_ready: bool,
}

/// A call that has no step yet.
pub(super) struct OpenCall {
    pub node: NodeId,
    /// The code of each argument. The receiver of a method is the first one.
    pub args: Vec<NodeId>,
    pub has_receiver: bool,
    /// For `run(x)` where `run` is a variable, what `run` is.
    pub function: Option<Value>,
    /// What each argument is. For a closure that ran, that is what it gave back.
    pub values: Vec<Value>,
    /// What each argument can run.
    pub passed: Vec<Passed>,
    /// See [`Graph::keeps_fields`](crate::graph::Graph::keeps_fields).
    pub keeps_fields: bool,
    /// Where in its first argument the result is, if it has the same fields as what is there.
    part: Option<Path>,
}

impl Arg {
    fn new(code: NodeId, value: Value) -> Self {
        Arg {
            code,
            value,
            is_ready: false,
        }
    }

    pub fn ready(code: NodeId, value: Value) -> Self {
        Arg {
            is_ready: true,
            ..Arg::new(code, value)
        }
    }
}

impl OpenCall {
    pub fn receiver(&self) -> Option<&NodeId> {
        self.args.first().filter(|_| self.has_receiver)
    }

    /// The same link for the result, which can have other fields.
    pub fn link(&self, link: Link) -> Link {
        match self.part {
            Some(part) => Link {
                part: link.part.then(part),
                ..link
            },
            None => link.vague(),
        }
    }
}

impl Builder<'_> {
    /// What a call gives that somebody wrote. `None` if it runs at another place.
    pub(super) fn any_call(
        &mut self,
        reading: &Reading,
        node: NodeId,
        callee: Callee,
        vars: &[steps::Var],
    ) -> Option<Value> {
        let tree = self.tree;
        let values: Vec<Value> = vars.iter().map(|&var| reading.value(var)).collect();
        let with_values = |args: &[NodeId], values: &[Value]| -> Vec<Arg> {
            let all = args.iter().zip(values);
            all.map(|(&code, &value)| Arg::new(code, value)).collect()
        };
        match tree.kind(node) {
            Kind::MethodCall { receiver, args, .. } => {
                if self.is_set_through(node) {
                    return None;
                }
                let (&value, values) = values.split_first()?;
                let args = with_values(args, values);
                Some(self.method_call(node, *receiver, value, args))
            }
            Kind::Macro { path, args } => {
                Some(self.macro_call(node, *path, with_values(args, &values)))
            }
            // `check.then(|| load(name))` runs the closure right here.
            Kind::Closure { .. } => {
                let mut results = self.run_closures(&[], &[node], None, |_, _| None);
                Some(results.pop().unwrap_or(FIXED))
            }
            Kind::Call { callee: code, args } => {
                // `Box::new(|x| x + 1)` in another call is only the closure.
                if self.is_for_a_call(reading, node) {
                    return None;
                }
                let function = self.function_value(reading, callee, *code);
                Some(self.call(node, *code, function, with_values(args, &values)))
            }
            _ => None,
        }
    }

    /// What is called in `run(x)`, which is fixed for the name of a function.
    fn function_value(&mut self, reading: &Reading, callee: Callee, code: NodeId) -> Value {
        let value = match callee {
            Callee::Value(var) => match reading.name_of(var) {
                Some(name) => Value::In(self.named(name), code, Path::WHOLE),
                // A rule asked for this one where it was made.
                None => return reading.value(var),
            },
            _ if self.constants.contains(&code) => self.constant(code),
            _ => FIXED,
        };
        self.if_picked(code, value)
    }

    pub(super) fn call(
        &mut self,
        node: NodeId,
        callee: NodeId,
        function: Value,
        args: Vec<Arg>,
    ) -> Value {
        let values: Vec<Value> = args.iter().map(|arg| arg.value).collect();
        // `(|| load(name))()` runs right here.
        if let Kind::Closure { .. } = self.tree.kind(callee) {
            return self.closure(callee, None, |_, number| values.get(number).copied());
        }
        let Value::In(var, ..) = function else {
            return self.add_call(node, args, None, false);
        };
        let closures = self.closures.get(&var).cloned().unwrap_or_default();
        let mut results = self.run_closures(&[var], &closures, None, |_, number| {
            values.get(number).copied()
        });
        let is_all = !closures.is_empty() && !self.functions.contains_key(&var);
        if !is_all {
            // What a variable or a field holds can end up in the result.
            let args = args.iter().map(|arg| Arg::ready(arg.code, arg.value));
            results.push(self.add_call(node, args.collect(), Some(function), false));
        }
        match results[..] {
            [result] => result,
            _ => self.made_of(node, results),
        }
    }

    /// `Ok(x)`, `Some(x)` or `Err(x)`. `None` for `Some(|x| x + 1)` in another call, which then runs
    /// the closure.
    pub(super) fn make_result(
        &mut self,
        reading: &Reading,
        node: NodeId,
        inside: steps::Var,
    ) -> Option<Value> {
        let value = reading.value(inside);
        let (callee, arg) = match *self.tree.kind(node) {
            Kind::Call { callee, ref args } => (callee, args[0]),
            _ => return Some(value),
        };
        if self.is_err(callee) {
            let result = self.add_call(node, vec![Arg::ready(arg, value)], None, false);
            return Some(self.with_error(node, result, value));
        }
        if self.is_for_a_call(reading, node) {
            return None;
        }
        let function = match self.constants.contains(&callee) {
            true => self.constant(callee),
            false => FIXED,
        };
        let function = self.if_picked(callee, function);
        Some(self.call(node, callee, function, vec![Arg::new(arg, value)]))
    }

    /// For us, `*request.uri_mut() = a` is `request.uri_mut(a)`.
    pub(super) fn write_through(
        &mut self,
        reading: &Reading,
        call: NodeId,
        receiver: NodeId,
        from: Value,
    ) -> Value {
        let value = reading.value_of(receiver).unwrap_or(FIXED);
        self.add_call(call, vec![Arg::new(receiver, value)], Some(from), true)
    }

    fn method_call(
        &mut self,
        node: NodeId,
        receiver: NodeId,
        value: Value,
        args: Vec<Arg>,
    ) -> Value {
        let name = self.name_of(node);
        if let (Some("limit"), []) = (name, &args[..])
            && let Some(limit) = self.limit_of(receiver)
        {
            let limit = self.on_its_own(limit);
            return self.made_of(node, vec![limit]);
        }
        let effect = name.map(|name| self.project.effect_of(name));
        let is = |fact| effect.as_ref().is_some_and(|effect| effect.is(fact));
        // A method that the type does not have is one of the type inside.
        let value = match name.is_some_and(|name| self.has_method(receiver, name)) {
            true => value,
            false => match self.field_with_method(node, receiver) {
                Some(field) => value.part(field).part(Path::VAGUE),
                None => self.unless_changing(receiver, value),
            },
        };
        // For `(StatusCode::OK, page)`, that is the one of `page`.
        let value = match is(CallFact::Answer) {
            true => self.last_of_tuple(receiver, value),
            false => value,
        };
        let value = match (name, &args[..]) {
            // A `to_string` of the type itself goes before the one of `Display`.
            (Some("to_string"), []) if !self.defines(receiver, "to_string") => {
                self.as_text(receiver, value, "Display").unwrap_or(value)
            }
            _ => value,
        };
        // `list.lock()` can change `list` even if that is not `mut`.
        let opened = match value {
            Value::In(var, code, part) if is(CallFact::Opened) => vec![Link {
                part: self.typed(code, part),
                ..Link::whole(var)
            }],
            _ => Vec::new(),
        };
        let codes: Vec<NodeId> = args.iter().map(|arg| arg.code).collect();
        let way = self.of_result(node, receiver, &codes);
        let part = self.before_method(node, receiver, way, value);
        let all = std::iter::once(Arg::ready(receiver, part)).chain(args);
        let result = self.add_call(node, all.collect(), None, true);
        if let Value::In(var, ..) = result {
            self.point_to(var, opened);
        }
        if let Some(way) = way {
            return self.after_method(node, receiver, way, value, result);
        }
        let is_error = matches!(name, Some("err" | "expect_err" | "unwrap_err"));
        match is_error && self.has_harmless_error(receiver, 0) {
            true => FIXED,
            false => result,
        }
    }

    fn macro_call(&mut self, node: NodeId, path: NodeId, mut args: Vec<Arg>) -> Value {
        // Your own `write!` can do anything.
        let name = macro_name(self.project, self.file, path);
        if name == Some("try_join") && self.follows_errors() {
            return self.try_join(node, args);
        }
        let codes: Vec<NodeId> = args.iter().map(|arg| arg.code).collect();
        let shown = match name {
            Some(_) => self.tree.shown_in_macro(&codes),
            None => Vec::new(),
        };
        // `None` for what is there in several ways, as in `format!("{0} {0:?}", x)`.
        let mut ways = HashMap::new();
        for (number, interface) in shown {
            let way = ways.entry(number);
            way.and_modify(|way| *way = None).or_insert(Some(interface));
        }
        for (number, arg) in args.iter_mut().enumerate() {
            if let Some(&Some(interface)) = ways.get(&number)
                && let Some(text) = self.as_text(arg.code, arg.value, interface)
            {
                *arg = Arg::ready(arg.code, text);
            }
        }
        // `write!(out, ..)` changes `out`, like a method.
        let is_write = matches!(name, Some("write" | "writeln"));
        self.add_call(node, args, None, is_write)
    }

    /// The value of `try_join!(a, b)`, which has the data of all, or one of the errors.
    fn try_join(&mut self, node: NodeId, args: Vec<Arg>) -> Value {
        let data = args.iter().map(|arg| {
            let data = self.data_in(arg.code, 0, arg.value);
            Arg::ready(arg.code, data)
        });
        let data = data.collect();
        let result = self.add_call(node, data, None, false);
        args.iter().fold(result, |result, arg| {
            self.with_error(node, result, arg.value.part(Path::ERROR))
        })
    }

    /// Runs a function. For `run(x)` where `run` is a variable, `function` is what `run` is.
    fn add_call(
        &mut self,
        node: NodeId,
        args: Vec<Arg>,
        function: Option<Value>,
        has_receiver: bool,
    ) -> Value {
        let passed = self.passed_to(&args);
        let values = self.values_of(node, &args, &passed);
        let itself = self.picked_closures(&passed);
        let args: Vec<NodeId> = args.into_iter().map(|arg| arg.code).collect();
        self.note_late_calls(node, &args);
        let keeps_fields = self.keeps_fields(node);
        if keeps_fields {
            self.same_fields.insert(node);
        }
        let mut open = OpenCall {
            node,
            args,
            has_receiver,
            function,
            values,
            passed,
            keeps_fields,
            part: match keeps_fields {
                true => Some(Path::WHOLE),
                false => self.value_in_a_map(node),
            },
        };
        // A closure can get any of the others as its input, so it comes last.
        let closures = self.run_passed(&mut open);
        let (mut changes, shared) = self.changes_by(&open);
        let (owner, targets) = match self.links_through(&open) {
            Some(targets) => (None, targets),
            None => self.links_of_result(&open, &changes),
        };
        self.shift(node, &open.args, &mut open.values, &mut changes);
        let (functions, is_unclear) = self.functions_in(&open);
        let to = self.new_value();
        if !self.gives_new.contains(&node) {
            self.point_to(to, targets);
            self.note(to).owner = owner;
        }
        let mut args = open.values;
        args.extend(function);
        let call = Action::Call(Call {
            about: About::Run,
            to,
            args,
            closures,
            itself,
            is_unclear,
            changes,
            shared,
            functions,
        });
        let step = self.step(node, call);
        self.vars[to.0 as usize].call = Some(step);
        Value::In(to, node, Path::WHOLE)
    }

    /// In `f(#[cfg(unix)] a, b)`, the `b` can also be the first argument.
    fn shift(
        &mut self,
        node: NodeId,
        args: &[NodeId],
        values: &mut [Value],
        changes: &mut Vec<Change>,
    ) {
        let is_conditional = |&arg: &NodeId| self.tree.is_conditional(arg);
        let Some(first) = args.iter().position(is_conditional) else {
            return;
        };
        if let Value::In(var, ..) = self.made_of(node, values[first..].to_vec()) {
            // The mix has no type. The name of the function has none either, so it
            // stands for the mix.
            let name = self.tree.name_node(node);
            values[first..].fill(Value::In(var, name, Path::WHOLE));
        }
        let changed = changes.iter().map(|change| (change.var, change.part));
        let changed: BTreeSet<(Var, Path)> = changed.collect();
        let numbers = first..args.len();
        changes.extend(numbers.flat_map(|argument| {
            let changed = changed.iter();
            changed.map(move |&(var, part)| Change {
                argument,
                at: Path::WHOLE,
                var,
                part,
                is_everything: false,
            })
        }));
    }

    /// What a call can change, for [`Call::changes`] and [`Call::shared`].
    fn changes_by(&mut self, open: &OpenCall) -> (Vec<Change>, Vec<Change>) {
        // Your own `set!(name)` can have `name = 1` in it.
        let is_open = matches!(self.tree.kind(open.node), Kind::Macro { path, .. }
            if macro_name(self.project, self.file, *path).is_none());
        let calls = self.project.calls();
        let is_own = open.function.is_some()
            || !calls
                .named_targets(self.project, self.place(open.node))
                .is_empty();
        let mut changes: Vec<Change> = Vec::new();
        let mut shared = Vec::new();
        for (number, (&arg, &value)) in open.args.iter().zip(&open.values).enumerate() {
            let is_receiver = open.has_receiver && number == 0;
            let writes = is_receiver && self.writes_into_a_shared_one(open.node);
            let is_borrowed = self.is_borrowed(arg) || writes;
            let can_change = is_receiver || is_borrowed || is_open || self.is_reference(value);
            let known = changes.len();
            if can_change {
                changes.extend(self.changes(number, value, is_borrowed, writes));
            }
            if is_receiver && !is_own && changes.len() > known && self.only_sends(open) {
                changes.truncate(known);
                continue;
            }
            let more = self.changes(number, value, true, writes || is_own);
            // Nobody knows if `lib::Client::new(&app)` has anything of the `app`. We also give up if
            // the way to it was too long to keep.
            let more = more.into_iter().filter(|change| !change.part.is_vague());
            shared.extend(more.filter(|change| !changes[known..].contains(change)));
        }
        (changes, shared)
    }

    /// What the result of a call can still be a part of, and everything it can point to.
    fn links_of_result(&self, open: &OpenCall, changes: &[Change]) -> (Option<Link>, Vec<Link>) {
        // `names.first_mut()` and `names.iter_mut()` are only about some of them.
        let name = self.name_of(open.node).filter(|_| open.has_receiver);
        let place = self.place(open.node);
        let shared_types = self.about.shared_types;
        if name.is_some_and(|name| shared_types.gives_a_copy(self.project, place, name)) {
            return (None, Vec::new());
        }
        let gives_a_part =
            name.is_some_and(|name| library::gives_a_part(self.project.libraries(), name));
        let is_a_part = gives_a_part
            && !name.is_some_and(|name| library::gives_all(self.project.libraries(), name));
        // `list.get_mut(0)` can give something that is still a part of `list`.
        let owner = changes
            .iter()
            .find(|change| open.has_receiver && change.argument == 0);
        let owner = owner.map(|change| Link {
            part: change.part,
            is_an_item: is_a_part || !change.is_everything,
            ..Link::whole(change.var)
        });
        // `Some(&mut name)` still points to `name`. After `let x = writer.by_ref()`,
        // `x` points to whatever `writer` does.
        // What `id.strip_prefix(&run.token)` looks for is not in the result.
        let values = match open.has_receiver && self.only_gives_the_first(open.node) {
            true => &open.values[..1],
            false => &open.values[..],
        };
        if let Some(names) = self.names_of_new(open.node) {
            let count = values.len();
            let links = values.iter().enumerate().flat_map(|(number, &value)| {
                let place = self.about.fields.place_in_new(&names, number, count);
                self.targets(value)
                    .into_iter()
                    .map(move |link| link.inside(place))
            });
            return (None, links.collect());
        }
        // Many values have an `Arc` somewhere. That says nothing about what `app.run()` gives, but
        // `Worker::new(app.names.clone())` has that one.
        let keeps_all = open.keeps_fields || self.takes_in(open.node);
        let of = |&value: &Value| {
            let is_one = matches!(value, Value::In(_, node, _) if self.is_shared_itself(node));
            let targets = self.targets(value).into_iter();
            targets.filter(move |link| !link.is_shared || keeps_all || is_one)
        };
        let mut targets: Vec<Link> = values.iter().flat_map(of).collect();
        // `BufWriter::new(out)` writes to an `out` that is `&mut Vec<u8>`.
        let given = values.iter().skip(usize::from(open.has_receiver));
        targets.extend(given.flat_map(|&value| self.owner_of(value)));
        // A statement is not a part of its connection. What it gets goes to the database.
        let is_answer = open.has_receiver
            && !targets.is_empty()
            && !gives_a_part
            && !open.keeps_fields
            && self.only_sends(open);
        if is_answer {
            targets.clear();
        }
        for link in &mut targets {
            link.is_an_item |= is_a_part;
            // Who has what is in the `Mutex` can write into it.
            link.is_shared &= !gives_a_part;
            *link = open.link(*link);
        }
        (owner.map(|owner| open.link(owner)), targets)
    }

    /// The functions that a call can run, for [`Call::functions`] and [`Call::is_unclear`].
    fn functions_in(&self, open: &OpenCall) -> (Vec<(usize, NodeId)>, bool) {
        let called = match open.function {
            Some(Value::In(var, ..)) => Some(var),
            _ => None,
        };
        // Most arguments are no functions at all, such as the first one of `map_or`.
        let is_function = |passed: &Passed| {
            let has_none = passed.closures.is_empty() && passed.functions.is_empty();
            !has_none || self.name_of(open.node) == Some("map_or_else")
        };
        let mut arguments = open.passed.iter().skip(usize::from(open.has_receiver));
        let is_unclear = arguments.any(|passed| passed.is_unclear && is_function(passed))
            || called.is_some_and(|var| self.unclear.contains(&var));
        let called = called.and_then(|var| self.functions.get(&var));
        let all = open.passed.iter().map(|passed| &passed.functions);
        let all = all.chain(called).enumerate();
        let functions = all.flat_map(|(number, all)| all.iter().map(move |&f| (number, f)));
        (functions.collect(), is_unclear)
    }

    /// The closures and functions in each argument.
    fn passed_to(&mut self, args: &[Arg]) -> Vec<Passed> {
        let passed = args.iter().map(|&Arg { code: arg, .. }| {
            let mut passed = self.passed(arg);
            // Everybody can see that one.
            passed.functions.retain(|&function| function != arg);
            passed
        });
        passed.collect()
    }

    /// What each argument is. That of a closure comes later, because it did not run yet.
    pub(super) fn values_of(&self, call: NodeId, args: &[Arg], passed: &[Passed]) -> Vec<Value> {
        // In `Arc::new(guard)`, it is still the guard.
        let is_wrapper = match *self.tree.kind(call) {
            Kind::Call { callee, .. } => self.is_wrapper(callee),
            _ => false,
        };
        let values = args.iter().zip(passed).map(|(arg, passed)| match arg {
            _ if arg.is_ready => arg.value,
            _ if passed.is_closure() => FIXED,
            _ if is_wrapper => arg.value,
            // `find(&guard)` can be about what is in the guard.
            _ => self.unless_changing(arg.code, arg.value),
        });
        values.collect()
    }

    /// Keeps the calls that run next to the code after them, as in `spawn(work(rx))`.
    fn note_late_calls(&mut self, node: NodeId, args: &[NodeId]) {
        let runs_at_once = |name| library::spawns(name) || matches!(name, "join" | "try_join");
        if self.late.is_none() || !self.name_of(node).is_some_and(runs_at_once) {
            return;
        }
        let is_call = |&arg: &NodeId| {
            let kind = self.tree.kind(arg);
            matches!(kind, Kind::Call { .. } | Kind::MethodCall { .. }) && self.uses_shared(arg)
        };
        let calls = args.iter().copied().filter(is_call).map(Late::Call);
        let calls: Vec<_> = calls.collect();
        if let Some(late) = &mut self.late {
            late.extend(calls);
        }
    }
}
