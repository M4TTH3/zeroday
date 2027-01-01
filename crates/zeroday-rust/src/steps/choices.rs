//! Code that decides what runs next.
//!
//! Three functions ask a question, and go on where the answer is yes:
//!
//! - `test` is for any condition. It leads to the block `no` if the answer is no.
//! - `parts` is for one with parts such as `a && b`, and asks a `test` for each.
//! - `answers` is for the end of a question. It marks the yes, starts `no` and marks that too, and
//!   gives the block of the yes to go back to.
//!
//! ```text
//! if a && b { c() }        test(a && b, no)
//!                            parts(a && b, inner)
//!                              test(a, inner)
//!                              test(b, inner)
//!                            answers(a && b, inner)     inner then leads to no
//! ```

use zeroday_ast::steps::{
    BlockId, Callee, Const, Difference, EndKind, Is, Mark, Sign, StepKind, Test, Var,
};
use zeroday_ast::{CallFact, Kind, Literal, NodeId, Tree, macro_name};

use super::Cutter;

/// The end of a branch that still has to go on to the code after all branches, see [`Cutter::meet`].
pub(super) struct BranchEnd {
    /// The code of the branch.
    node: NodeId,
    from: BlockId,
    value: Option<Var>,
}

impl Cutter<'_> {
    // Where branches meet

    /// The current block is the end of a branch.
    pub(super) fn branch_end(&self, node: NodeId, value: Option<Var>) -> BranchEnd {
        BranchEnd {
            node,
            from: self.out.current(),
            value,
        }
    }

    /// Goes on after the only branch that does not leave, and gives its value.
    pub(super) fn only_end(&mut self, end: &BranchEnd) -> Option<Var> {
        self.out.resume(end.from);
        end.value
    }

    /// Goes on in `after`, where all branches meet. Gives the variable that has the value of the one
    /// that ran, if one of them has any. `result` is this variable if there is one already.
    pub(super) fn meet(
        &mut self,
        node: NodeId,
        after: BlockId,
        result: Option<Var>,
        ends: Vec<BranchEnd>,
    ) -> Option<Var> {
        let has_value = ends.iter().any(|end| end.value.is_some());
        let result = result.or_else(|| has_value.then(|| self.out.var()));
        for end in ends {
            self.out.resume(end.from);
            match (result, end.value) {
                (Some(to), Some(from)) => {
                    let from = from.into();
                    self.out.made(end.node, StepKind::Copy { to, from });
                }
                (Some(to), None) => self.set_nothing(end.node, to),
                (None, _) => {}
            }
            self.out.goto(node, after);
        }
        self.out.start(after);
        result
    }

    pub(super) fn if_else(
        &mut self,
        node: NodeId,
        condition: NodeId,
        then: NodeId,
        otherwise: Option<NodeId>,
    ) -> Option<Var> {
        let (no, after) = (self.out.block(), self.out.block());
        self.test(condition, no);
        let value = self.value(then);
        let mut ends = vec![self.branch_end(then, value)];
        self.out.start(no);
        let value = otherwise.and_then(|otherwise| self.value(otherwise));
        ends.push(self.branch_end(otherwise.unwrap_or(node), value));
        let value = self.meet(node, after, None, ends);
        self.done(node);
        value
    }

    // Questions

    /// Starts a block for when a test is true, and gives the one for when it is not. That one has to
    /// start later.
    pub(super) fn split(&mut self, node: NodeId, test: Test) -> BlockId {
        let (yes, no) = (self.out.block(), self.out.block());
        self.split_to(node, test, yes, no);
        no
    }

    pub(super) fn split_to(&mut self, node: NodeId, test: Test, yes: BlockId, no: BlockId) {
        let kind = EndKind::Branch {
            test: Some(test),
            ways: vec![yes, no],
        };
        self.out.end(node, kind);
        self.out.start(yes);
    }

    /// The current block is where a question was true, and `no` is where it was not. Marks both, and
    /// goes on in `no`. Gives the first one, to go back to it. `is_done` is for a question with
    /// parts, because all of it has run only now.
    pub(super) fn answers(&mut self, question: NodeId, is_done: bool, no: BlockId) -> BlockId {
        let yes = self.out.current();
        self.says(question, is_done, true);
        self.out.start(no);
        self.says(question, is_done, false);
        yes
    }

    /// Here we know the answer to a question.
    pub(super) fn says(&mut self, question: NodeId, is_done: bool, is: bool) {
        let mark = StepKind::Mark(Mark::Answer {
            is,
            only_no_error: false,
        });
        match is_done {
            true => self.out.done_by(question, mark),
            false => self.out.made(question, mark),
        }
    }

    /// Goes on if a condition is true, and to `no` if not. Gives its value if this is a simple
    /// question, and not one with parts such as `a && b`.
    pub(super) fn test(&mut self, node: NodeId, no: BlockId) -> Option<Var> {
        if let Kind::Literal(Literal::Bool) = self.tree.kind(node) {
            let value = self.value(node);
            if self.text_of(node) == "false" {
                self.out.goto(node, no);
                self.start_dead_code();
            }
            return value;
        }
        let (value, yes) = match self.has_parts(node) {
            true => {
                let inner = self.out.block();
                self.parts(node, inner);
                (None, self.answers(node, true, inner))
            }
            false => {
                let on = self.something(node);
                let inner = self.split(node, Test { on, is: Is::True });
                (Some(on), self.answers(node, false, inner))
            }
        };
        self.out.goto(node, no);
        self.out.resume(yes);
        value
    }

    /// Whether the parts of a question say more than all of it. If `b` was true in `a && b`, `a` was
    /// too.
    pub(super) fn has_parts(&self, node: NodeId) -> bool {
        match self.tree.kind(node) {
            Kind::Binary { op, .. } => matches!(self.text(*op), "&&" | "||"),
            Kind::Unary { op, .. } => self.text(*op) == "!",
            Kind::LetCondition { .. } => true,
            Kind::Macro { args, .. } => matches!(args[..], [one] if self.is_a_test(one)),
            Kind::Match { .. } => self.is_a_test(node),
            _ => false,
        }
    }

    /// The parts of such a question. Goes on if all of it is true, and to `no` if not. For `!x`, gives
    /// the value of the `x`.
    fn parts(&mut self, node: NodeId, no: BlockId) -> Option<Var> {
        let tree = self.tree;
        match *tree.kind(node) {
            Kind::Binary { op, left, right } if self.text(op) == "&&" => {
                self.test(left, no);
                self.test(right, no);
            }
            Kind::Binary { left, right, .. } => {
                let (second, yes) = (self.out.block(), self.out.block());
                self.test(left, second);
                self.out.goto(node, yes);
                self.out.start(second);
                self.test(right, no);
                self.out.goto(node, yes);
                self.out.start(yes);
            }
            Kind::Unary { value, .. } => {
                let yes = self.out.block();
                let value = self.test(value, yes);
                self.out.goto(node, no);
                self.out.start(yes);
                return value;
            }
            Kind::LetCondition { pattern, value } => {
                let waits = self.waits.take();
                let on = self.reference(value);
                if let Some(start) = waits {
                    self.or_else(node, start);
                }
                let is = Is::Like(pattern);
                let inner = self.split(node, Test { on, is });
                self.read(pattern);
                self.bind(node, pattern, &on.into());
                let yes = self.answers(node, false, inner);
                self.out.goto(node, no);
                self.out.resume(yes);
            }
            Kind::Macro { ref args, .. } => {
                self.test(args[0], no);
            }
            // `matches!(on, pattern if guard)`
            Kind::Match { on, ref arms } => {
                let on = self.reference(on);
                self.fit(arms[0], on, false, no);
            }
            _ => {}
        }
        None
    }

    /// A question with parts that is only a value here, as in `let ok = a && b`.
    pub(super) fn answer(&mut self, node: NodeId) -> Var {
        // We do not read `x = a(), if b` in a `select!` as `a && b` yet. So somebody can ask for the
        // `x` who did not ask if there is one.
        if let Kind::LetCondition { pattern, .. } = *self.tree.kind(node) {
            self.declare_names(node, pattern);
        }
        let (no, after) = (self.out.block(), self.out.block());
        let asked = self.parts(node, no);
        let yes = self.answers(node, false, no);
        if let (Some(asked), Kind::Unary { op, .. }) = (asked, self.tree.kind(node)) {
            self.out.goto(node, after);
            self.out.resume(yes);
            self.out.goto(node, after);
            self.out.start(after);
            return self.operator(node, Sign::Written(*op), Box::new([asked]));
        }
        let to = self.out.var();
        for (block, is) in [(no, false), (yes, true)] {
            self.out.resume(block);
            let value = Const::Bool(is);
            self.out.made(node, StepKind::Const { to, value });
            self.out.goto(node, after);
        }
        self.out.start(after);
        self.done(node);
        to
    }

    /// Whether this is the `match` that stands for `matches!(x, Some(y) if y > 1)`.
    pub(super) fn is_a_test(&self, node: NodeId) -> bool {
        let tree = self.tree;
        let Kind::Match { arms, .. } = tree.kind(node) else {
            return false;
        };
        let around = tree.node(node).parent.map(|parent| tree.kind(parent));
        let Some(Kind::Macro { path, .. }) = around else {
            return false;
        };
        let name = macro_name(self.project, self.file, *path).unwrap_or_default();
        // `assert_matches!` is one of those in `Difference::AssertEqual`.
        let is_it = match self.sees(Difference::AssertEqual) {
            true => name.ends_with("matches"),
            false => name == "matches",
        };
        arms.len() == 1 && is_it
    }

    /// Whether this is `check.then(|| value)` or `check.then_some(value)`.
    pub(super) fn is_like_if(&self, call: NodeId, check: NodeId, value: NodeId) -> bool {
        let ty = self.project.type_of(self.at(check));
        if ty.is_some_and(|ty| ty.name != "bool") {
            return false;
        }
        // The project can have a method with the same name.
        let is_from_rust = |name| self.project.named(name).is_empty();
        let method = |call| match *self.tree.kind(call) {
            Kind::MethodCall { method, .. } => self.text(method),
            _ => "",
        };
        let name = method(call);
        let is_it = match (name, self.tree.kind(value)) {
            ("then", Kind::Closure { params, .. }) => params.is_empty(),
            // Rust works the value out before it looks at the check, so nothing in there can
            // do harm.
            ("then_some", _) => self.tree.inside(value).all(|id| match self.tree.kind(id) {
                Kind::MethodCall { .. } => {
                    let effect = self.project.effect_of(method(id));
                    effect.is(CallFact::OnlyShows) && is_from_rust(method(id))
                }
                Kind::Path { .. } | Kind::Field { .. } | Kind::Borrow { .. } => true,
                kind => matches!(kind, Kind::Literal(_)),
            }),
            _ => false,
        };
        is_it && is_from_rust(name)
    }

    pub(super) fn if_then(&mut self, node: NodeId, check: NodeId, then: NodeId) -> Option<Var> {
        let (no, after) = (self.out.block(), self.out.block());
        self.test(check, no);
        let value = match self.tree.kind(then) {
            Kind::Closure { .. } => {
                let uses = self.uses(then);
                let function = self.made(then, |to| StepKind::Function { to, uses });
                Some(self.call(then, Callee::Value(function), Box::default()))
            }
            _ => self.value(then),
        };
        let yes = self.branch_end(then, value);
        self.out.start(no);
        let no = self.branch_end(node, None);
        let value = self.meet(node, after, None, vec![yes, no]);
        self.done(node);
        value
    }

    // `match`

    /// Only one of these runs. With a `#[cfg]`, an arm can be missing, but then it is another one.
    pub(super) fn choice(&mut self, node: NodeId, on: Var, arms: &[NodeId]) -> Option<Var> {
        let mut ends = Vec::new();
        for (number, &arm) in arms.iter().enumerate() {
            let next = self.out.block();
            let is_last = number + 1 == arms.len();
            let value = match *self.tree.kind(arm) {
                Kind::Arm { body, .. } => {
                    self.fit(arm, on, is_last, next);
                    let value = self.value(body);
                    self.done(arm);
                    value
                }
                _ => {
                    if !is_last {
                        self.or_else(arm, next);
                    }
                    self.value(arm)
                }
            };
            ends.push(self.branch_end(arm, value));
            self.out.start(next);
        }
        // Rust makes sure that one arm fits. But if the last one has a `#[cfg]` or an `if`, we do not
        // know that.
        match self.out.is_reached() {
            true => ends.push(self.branch_end(node, None)),
            false => self.out.end(node, EndKind::Never),
        }
        let after = self.out.block();
        self.meet(node, after, None, ends)
    }

    /// For [`Difference::AnyArm`](zeroday_ast::steps::Difference::AnyArm).
    pub(super) fn any_arm(&mut self, node: NodeId, on: Var, arms: &[NodeId]) -> Option<Var> {
        let arms = arms.iter().filter_map(|&arm| match *self.tree.kind(arm) {
            Kind::Arm {
                pattern,
                guard,
                body,
            } => Some((pattern, guard, body)),
            _ => None,
        });
        let arms: Vec<_> = arms.collect();
        if arms.is_empty() {
            self.out.end(node, EndKind::Never);
            self.start_dead_code();
            return None;
        }
        let tests: Vec<BlockId> = arms.iter().map(|_| self.out.block()).collect();
        let blocks: Vec<BlockId> = arms.iter().map(|_| self.out.block()).collect();
        let (none, after) = (self.out.block(), self.out.block());
        self.out.any_of(node, tests.clone());
        for ((&(pattern, ..), test), &block) in arms.iter().zip(tests).zip(&blocks) {
            self.out.start(test);
            let is = Is::Like(pattern);
            let kind = match fits_always(self.tree, pattern) {
                true => EndKind::Goto(block),
                false => EndKind::Branch {
                    test: Some(Test { on, is }),
                    ways: vec![block, none],
                },
            };
            self.out.end(pattern, kind);
        }
        let mut ends = Vec::new();
        for (number, (pattern, guard, body)) in arms.into_iter().enumerate() {
            self.out.start(blocks[number]);
            self.read(pattern);
            self.bind(pattern, pattern, &on.into());
            if let Some(guard) = guard {
                self.test(guard, blocks.get(number + 1).copied().unwrap_or(none));
            }
            let value = self.value(body);
            ends.push(self.branch_end(body, value));
        }
        self.out.start(none);
        self.out.end(node, EndKind::Never);
        self.meet(node, after, None, ends)
    }

    /// Goes on here, or somewhere else.
    fn or_else(&mut self, node: NodeId, other: BlockId) {
        let here = self.out.block();
        self.out.any_of(node, vec![other, here]);
        self.out.start(here);
    }

    /// The pattern and the guard of an arm. Goes on if both fit, and to `next` if not.
    fn fit(&mut self, arm: NodeId, on: Var, is_last: bool, next: BlockId) {
        let Kind::Arm { pattern, guard, .. } = *self.tree.kind(arm) else {
            return;
        };
        let is_open = !fits_always(self.tree, pattern);
        // After `x if guard`, the next one is only tried if the guard says no. But one with a
        // `#[cfg]` can be missing.
        let is_there = !self.tree.is_conditional(arm);
        let is_sure = is_there && (is_last || !is_open && guard.is_some());
        let is = Is::Like(pattern);
        // Without this arm, nobody knows if its pattern would fit.
        let no = match is_open && is_there {
            // The last one fits if no other one did, so nobody gets to this block.
            true if is_sure => Some(self.out.block()),
            true => Some(self.split(pattern, Test { on, is })),
            false => None,
        };
        if no.is_none() && !is_sure {
            self.or_else(pattern, next);
        }
        self.read(pattern);
        self.bind(pattern, pattern, &on.into());
        if let Some(no) = no {
            let yes = self.answers(pattern, false, no);
            self.out.goto(pattern, next);
            self.out.resume(yes);
        }
        if let Some(guard) = guard {
            self.test(guard, next);
        }
    }
}

/// Whether a pattern is only `x` or `_`.
fn fits_always(tree: &Tree, pattern: NodeId) -> bool {
    match tree.kind(pattern) {
        Kind::Binding { inner, .. } => inner.is_none(),
        // `[]` looks the same, but only fits an empty list.
        Kind::Pattern { path: None, parts } => {
            parts.is_empty() && !tree.text(tree.node(pattern).span).starts_with('[')
        }
        _ => false,
    }
}
