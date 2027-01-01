//! Calls of macros. Each one can read its inputs as it likes.

use zeroday_ast::steps::{Callee, Difference, EndKind, Is, Sign, StepKind, Test, Var};
use zeroday_ast::{ExitKind, Kind, NodeId, ends, macro_name};

use super::Cutter;
use super::means::Use;

impl Cutter<'_> {
    pub(super) fn macro_call(
        &mut self,
        node: NodeId,
        path: NodeId,
        args: &[NodeId],
    ) -> Option<Var> {
        let call = self.at(node);
        if self.is_stream(node) {
            return Some(self.function(node));
        }
        // If one of the project's own only passes everything on to another one, this is the other one.
        let same = match self.sees(Difference::AnyExit) {
            true => None,
            false => self.project.same_macro(call),
        };
        let place = same.unwrap_or(call);
        let meaning = self.project.your_meaning(place);
        if let Some(used) = meaning.and_then(|meaning| Use::of(self.tree, node, args, meaning)) {
            return self.meaning(used);
        }
        let file = self.project.file(place.file);
        let name = macro_name(self.project, file, file.tree.name_node(place.node));
        let can_leave = name.is_none() && self.sees(Difference::AnyExit);
        let name = name.unwrap_or_default();
        if matches!(name, "select" | "select_biased") {
            return match self.sees(Difference::OneRound) {
                true => self.select_once(node, args),
                false => self.select(node, args),
            };
        }
        let is_check = matches!(name, "assert" | "ensure") && !args.is_empty();
        if let Some((how, false)) = ends(self.project, place)
            && (is_check || self.sees(Difference::AssertEqual))
        {
            // Only a debug build has it.
            match name.starts_with("debug_") {
                true => {
                    self.maybe(node, |cutter| {
                        cutter.check(node, name, how, args);
                        Box::default()
                    });
                }
                false => self.check(node, name, how, args),
            }
            self.done(node);
            return None;
        }
        if name != "ready" && self.has_parts(node) {
            let value = self.answer(node);
            return Some(value);
        }
        // `debug!` only reads its inputs if somebody wants to see them, and `defer!` later.
        let always_runs = !self.sees(Difference::MaybeSkipped);
        let args = match always_runs || name == "ready" || runs_its_inputs(name) {
            true if always_runs && self.is_own_matches(path, args) => args
                .iter()
                .flat_map(|&arg| self.maybe(arg, |cutter| cutter.macro_inputs(&[arg])))
                .collect(),
            true => self.macro_inputs(args),
            false => {
                // The code after it can use what a `let` in it makes.
                args.iter().for_each(|&arg| self.declare(arg));
                self.maybe(node, |cutter| cutter.macro_inputs(args))
            }
        };
        if name == "ready" && self.sees(Difference::Ready) {
            self.leave_if_not_ready(node);
        }
        let given = self.call(node, Callee::Macro(path), args);
        if can_leave {
            self.leave_any(node, given);
        }
        self.stop_after(node, given);
        Some(given)
    }

    /// Whether this is something like your own `matches!(a, "b")`. That looks like a `match` with
    /// one arm to us, and nobody knows if that arm fits.
    fn is_own_matches(&self, path: NodeId, args: &[NodeId]) -> bool {
        let is_match = |&arg: &NodeId| matches!(self.tree.kind(arg), Kind::Match { .. });
        self.text_of(path).ends_with("matches") && args.iter().any(is_match)
    }

    /// A macro gets code and not values. So it can also change what the code names.
    pub(super) fn macro_inputs(&mut self, args: &[NodeId]) -> Box<[Var]> {
        let given = self.one_after_another(args, |cutter, arg| Some(cutter.reference(arg)));
        let given = args.iter().zip(given);
        given
            .map(|(&arg, given)| given.unwrap_or_else(|| self.nothing(arg)))
            .collect()
    }

    /// Without an answer yet, `ready!` ends the function, and the caller asks again later.
    fn leave_if_not_ready(&mut self, node: NodeId) {
        let (go_on, leave) = (self.out.block(), self.out.block());
        self.out.any_of(node, vec![go_on, leave]);
        self.out.start(leave);
        self.done(node);
        let kind = EndKind::Leave {
            how: Some(ExitKind::Return),
            value: None,
        };
        self.out.end(node, kind);
        self.out.start(go_on);
    }

    /// The inputs of something like `assert!(a && b)`, which only goes on if both are true.
    fn check(&mut self, node: NodeId, name: &str, how: ExitKind, args: &[NodeId]) {
        // The first ones are always read, and the others are for the message.
        let is_equal = name.ends_with("_eq");
        let is_not_equal = name.ends_with("_ne");
        let count = 1 + usize::from(is_equal || is_not_equal);
        let (first, others) = args.split_at(args.len().min(count));
        let yes = match *first {
            [one] if count == 1 => {
                let no = self.out.block();
                self.test(one, no);
                let yes = self.out.current();
                self.out.start(no);
                yes
            }
            _ => {
                let args = self.macro_inputs(first);
                let sign = if is_equal {
                    Sign::Equal
                } else {
                    Sign::NotEqual
                };
                let on = self.made(node, |to| StepKind::Op { to, sign, args });
                let (yes, no) = (self.out.block(), self.out.block());
                self.split_to(node, Test { on, is: Is::True }, yes, no);
                self.answers(node, false, no)
            }
        };
        let others = self.macro_inputs(others);
        self.done(node);
        let value = (how == ExitKind::Error).then(|| {
            // Something is made of the message, and nobody knows what.
            let uses = others;
            let error = self.made(node, |to| StepKind::Unknown { to, uses });
            self.failed_with(node, error)
        });
        let how = Some(how);
        self.out.end(node, EndKind::Leave { how, value });
        self.out.resume(yes);
    }

    /// Whether this is a `stream! { yield x; }` with a body of its own.
    pub(super) fn is_stream(&self, node: NodeId) -> bool {
        let Kind::Macro { path, .. } = *self.tree.kind(node) else {
            return false;
        };
        let name = macro_name(self.project, self.file, path);
        matches!(name, Some("stream" | "try_stream")) && self.sees(Difference::StreamIsLater)
    }

    /// For [`Difference::OneRound`]. What the other branches wait for can have run too, as in
    /// `select! { _ = timer => a(), _ = read(&mut text) => b() }`.
    fn select_once(&mut self, node: NodeId, branches: &[NodeId]) -> Option<Var> {
        let (start, after) = (self.out.block(), self.out.block());
        self.out.goto(node, start);
        self.out.start(start);
        let blocks: Vec<_> = branches.iter().map(|_| self.out.block()).collect();
        let none = self.out.block();
        let ways = std::iter::once(none).chain(blocks.iter().rev().copied());
        let ways = ways.collect();
        self.out.any_of(node, ways);
        let mut ends = Vec::new();
        for (&branch, block) in branches.iter().zip(blocks) {
            self.out.start(block);
            let is_waiting = matches!(self.tree.kind(branch), Kind::If { .. });
            self.waits = is_waiting.then_some(start);
            let value = self.value(branch);
            ends.push(self.branch_end(branch, value));
        }
        self.out.start(none);
        ends.push(self.branch_end(node, None));
        let given = self.meet(node, after, None, ends);
        self.done(node);
        given
    }

    /// `select!` waits for all of them, again and again, until one is there. Only that one runs.
    fn select(&mut self, node: NodeId, branches: &[NodeId]) -> Option<Var> {
        let (start, after) = (self.out.block(), self.out.block());
        self.out.goto(node, start);
        self.out.start(start);
        let blocks: Vec<_> = branches.iter().map(|_| self.out.block()).collect();
        match blocks[..] {
            [] => self.out.end(node, EndKind::Never),
            _ => self.out.any_of(node, blocks.clone()),
        }
        let mut ends = Vec::new();
        for (&branch, block) in branches.iter().zip(blocks) {
            self.out.start(block);
            let wait = |cutter: &mut Self| {
                // The others can still be there first.
                let go_on = cutter.out.block();
                cutter.out.any_of(branch, vec![start, go_on]);
                cutter.out.start(go_on);
            };
            let value = match *self.tree.kind(branch) {
                Kind::If {
                    condition, then, ..
                } => {
                    let no = self.out.block();
                    self.test(condition, no);
                    wait(self);
                    let value = self.value(then);
                    self.done(branch);
                    ends.push(self.branch_end(branch, value));
                    // It has something else than it wants.
                    self.out.start(no);
                    self.out.goto(branch, start);
                    continue;
                }
                Kind::Match { on, ref arms } => {
                    let on = self.reference(on);
                    wait(self);
                    let value = self.choice(branch, on, arms);
                    self.done(branch);
                    value
                }
                _ => self.value(branch),
            };
            ends.push(self.branch_end(branch, value));
        }
        let given = self.meet(node, after, None, ends);
        self.done(node);
        given
    }
}

/// Whether a macro always runs what is in it, right where it is. For all others, nobody knows.
/// The ones that end a function are in [`ends`].
fn runs_its_inputs(name: &str) -> bool {
    matches!(
        name,
        "addr_of"
            | "addr_of_mut"
            | "anyhow"
            | "bail"
            | "btreemap"
            | "cfg_if"
            | "dbg"
            | "eprint"
            | "eprintln"
            | "eyre"
            | "format"
            | "format_args"
            | "formatdoc"
            | "hashmap"
            | "hashset"
            | "indexmap"
            | "join"
            | "json"
            | "matches"
            | "miette"
            | "panic"
            | "pin"
            | "pin_mut"
            | "print"
            | "println"
            | "query"
            | "query_as"
            | "query_scalar"
            | "smallvec"
            | "todo"
            | "try"
            | "try_join"
            | "unimplemented"
            | "unreachable"
            | "vec"
            | "write"
            | "writeln"
    )
}
