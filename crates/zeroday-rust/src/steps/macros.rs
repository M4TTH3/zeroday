//! Calls of macros. Each one can read its inputs as it likes.

use zeroday_ast::steps::{Callee, Difference, EndKind, StepKind, Var};
use zeroday_ast::{CallFact, ExitKind, Kind, NodeId, can_be_several, ends, is_select, macro_name};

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
        let meaning = self.project.macro_meaning(place);
        if let Some((meaning, seen)) = meaning
            && seen.is_none_or(|seen| self.sees(seen))
            && self.is_rarely_cut(node)
        {
            if let Some(used) = Use::of(self.tree, node, args, meaning) {
                return self.meaning(used);
            }
            if can_be_several(self.tree, args)
                && let Some((how, false)) = ends(self.project, place)
            {
                return Some(self.may_leave(node, how, args));
            }
        }
        if is_select(self.project, place) {
            return match self.sees(Difference::OneRound) {
                true => self.select_once(node, args),
                false => self.select(node, args),
            };
        }
        let file = self.project.file(place.file);
        let name = macro_name(self.project, file, file.tree.name_node(place.node));
        let can_leave = name.is_none() && self.sees(Difference::AnyExit);
        let effect = self.project.libraries().of_macro(name.unwrap_or_default());
        if self.has_parts(node) {
            let value = self.answer(node);
            return Some(value);
        }
        // `debug!` only reads its inputs if somebody wants to see them, and `defer!` later.
        let always_runs = !self.sees(Difference::MaybeSkipped);
        let args = match always_runs || effect.is(CallFact::RunsInputs) {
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
        let given = self.call(node, Callee::Macro(path), args);
        if can_leave {
            self.leave_any(node, given);
        }
        self.stop_after(node, given);
        Some(given)
    }

    /// An input of a macro can be in several of its branches, and each needs its steps. If that is
    /// such a macro too, and so on, there is no end to it.
    fn is_rarely_cut(&mut self, node: NodeId) -> bool {
        const MAX: usize = 50;

        let count = self.cut_macros.entry(node).or_default();
        *count += 1;
        *count <= MAX
    }

    /// Something like `assert_eq!($($x)*)` in a rule of your own macro. It can end the function, but
    /// nobody knows what it asks.
    fn may_leave(&mut self, node: NodeId, how: ExitKind, args: &[NodeId]) -> Var {
        let uses = self.macro_inputs(args);
        let given = self.made(node, |to| StepKind::Unknown { to, uses });
        self.done(node);
        let (go_on, leave) = (self.out.block(), self.out.block());
        self.out.any_of(node, vec![go_on, leave]);
        self.out.start(leave);
        self.leave_in_macro(node, how, Some(given));
        self.out.start(go_on);
        given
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
