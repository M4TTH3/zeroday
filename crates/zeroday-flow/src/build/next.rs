//! Where a function goes after the steps of a block. That can depend on an answer.

use zeroday_ast::steps::{self, BlockId, EndKind, Is, Mark, Part, StepKind};
use zeroday_ast::{ExitKind, Kind, NodeId};

use super::answers::given_by_macro;
use super::reading::{After, Reading};
use super::{Builder, FIXED};
use crate::graph::{Test, Value};

impl Builder<'_> {
    pub(super) fn read_end(&mut self, reading: &mut Reading, end: &steps::End, is_endless: bool) {
        if let Some(var) = end.kind.reads() {
            self.read_name(reading, var);
        }
        match &end.kind {
            EndKind::Never => {}
            EndKind::Goto(to) => self.go(reading.block(*to), None),
            // The only arm of a `match`.
            EndKind::Branch {
                test:
                    Some(steps::Test {
                        on,
                        is: Is::Like(pattern),
                    }),
                ways,
            } if reading.is_nowhere(ways[1]) => {
                let test = self.fits(*pattern, reading.value(*on));
                self.go(reading.block(ways[0]), test);
            }
            EndKind::Branch {
                test: Some(test),
                ways,
            } => {
                let [yes, no] = [0, 1].map(|way| reading.block(ways[way]));
                match self.only_way(reading, ways) {
                    Some(after) => self.go(reading.block(after), None),
                    None => self.branch(reading, *test, yes, no),
                }
            }
            EndKind::Branch { test: None, ways } if is_endless => {
                let ways: Vec<usize> = ways.iter().map(|&way| reading.block(way)).collect();
                self.go(ways[0], None);
                // What runs at the same time also gets what an endless loop sends.
                if self.late.as_ref().is_some_and(|late| !late.is_empty()) {
                    self.go(ways[1], None);
                }
            }
            EndKind::Branch { test: None, ways } => self.any_way(reading, end.node, ways),
            EndKind::Leave { how, value } => self.leave(reading, end.node, *how, *value),
        }
    }

    /// Whether a branch asks for a value, and something depends on that.
    pub(super) fn is_asked(&self, reading: &Reading, var: steps::Var) -> bool {
        let Some(block) = reading.code.asked_in[var.index()] else {
            return false;
        };
        match &reading.code.body.blocks[block].end.kind {
            // The `x` in `x?` is no answer.
            EndKind::Branch {
                test: Some(test), ..
            } if !matches!(test.is, Is::True) => false,
            EndKind::Branch { ways, .. } => self.only_way(reading, ways).is_none(),
            _ => false,
        }
    }

    /// Where a question leads to if nothing depends on the answer, as in `let bad = !ok;`.
    fn only_way(&self, reading: &Reading, ways: &[BlockId]) -> Option<BlockId> {
        let mut ways = ways.iter().map(|&way| self.skip_idle(reading, way));
        let first = ways.next()?;
        ways.all(|way| way == first).then_some(first)
    }

    /// The first block from here on where something happens.
    fn skip_idle(&self, reading: &Reading, block: BlockId) -> BlockId {
        /// Nobody writes `!` more often than that.
        const MAX: usize = 10;

        let is_idle = |step: &steps::Step| match step.kind {
            StepKind::Mark(Mark::Answer { .. }) => !self.to_answer.code.contains(&step.node),
            _ => false,
        };
        let next = |block: &BlockId| {
            let block = &reading.code.body.blocks[block.index()];
            match block.end.kind {
                EndKind::Goto(after) if block.steps.iter().all(is_idle) => Some(after),
                _ => None,
            }
        };
        let mut blocks = std::iter::successors(Some(block), next);
        blocks.by_ref().take(MAX).last().unwrap_or(block)
    }

    /// Nobody knows which way it goes. An arm of a `match` starts with a question of its own.
    fn any_way(&mut self, reading: &Reading, node: NodeId, ways: &[BlockId]) {
        for &way in ways {
            let block = &reading.code.body.blocks[way.index()];
            match &block.end.kind {
                EndKind::Branch {
                    test: Some(steps::Test { on, is }),
                    ways,
                } if block.steps.is_empty()
                    && reading.is_nowhere(ways[1])
                    && let Is::Like(pattern) = *is =>
                {
                    let test = self.fits(pattern, reading.value(*on));
                    self.go(reading.block(ways[0]), test);
                }
                _ => self.go(reading.block(way), None),
            }
        }
        // One of the project's own macros can leave the function. We do not know where it is then, so
        // what it gives counts from here on.
        let can_leave = ways.iter().any(|way| {
            let end = &reading.code.body.blocks[way.index()].end.kind;
            matches!(end, EndKind::Leave { how: Some(_), .. })
        });
        if can_leave
            && self.is_outside()
            && self.is_own_macro(node)
            && let Some(after) = self.blocks[self.current].next.pop()
        {
            self.split(None);
            let given = given_by_macro(self.project, self.name_of(node).unwrap_or_default());
            let given = given.iter().map(|&is_yes| (self.current, is_yes));
            self.answers.extend(given);
            self.go(after.to, None);
        }
    }

    fn branch(&mut self, reading: &Reading, test: steps::Test, yes: usize, no: usize) {
        let value = reading.value(test.on);
        match test.is {
            Is::True => self.ask(reading, test.on, yes, no),
            Is::Like(pattern) => {
                let [is_it, is_not] = self.tests(pattern, value);
                self.go(no, is_not);
                self.go(yes, is_it);
            }
            // Another item, or none.
            Is::Ok if reading.is_an_item(test.on) => {
                self.go(no, None);
                self.go(yes, None);
            }
            // An error is not data, so it does not count as a result.
            Is::Ok => {
                self.go(no, Some(Test::is(value, false)));
                self.go(yes, Some(Test::is(value, true)));
            }
        }
    }

    pub(super) fn leave(
        &mut self,
        reading: &mut Reading,
        node: NodeId,
        how: Option<ExitKind>,
        value: Option<steps::Var>,
    ) {
        if matches!(
            how,
            Some(ExitKind::Panic | ExitKind::Break | ExitKind::Continue)
        ) {
            return;
        }
        let maker = value.and_then(|value| reading.real_maker(value));
        // For `x?`, `bail!` and a `throw`, nobody wrote the result with the error in it.
        let fails = how == Some(ExitKind::Error) && maker.is_some_and(|step| step.node == node);
        let known = value.map(|value| reading.value(value));
        let is_last = !matches!(self.tree.kind(node), Kind::Return { .. });
        match (reading.after, maker.map(|step| (&step.kind, step.is_done))) {
            // `x?` and `bail!`.
            (_, Some((StepKind::Make { parts, .. }, _)))
                if fails && let [(Part::Error, error)] = parts[..] =>
            {
                let error = reading.values[error.index()];
                return self.fail(node, error.filter(|_| self.follows_errors()));
            }
            // We do not know what a macro gives back.
            (_, Some((StepKind::Unknown { .. }, false))) => {}
            (After::Asks(yes, no), Some((StepKind::Const { .. }, false))) => {
                let is_yes = known == Some(Value::Fixed(Some(true)));
                return self.go(if is_yes { yes } else { no }, None);
            }
            (After::GoesOn(after), _) if is_last => {
                reading.result = known.unwrap_or(FIXED);
                return self.go(after, None);
            }
            _ => {
                let Some(&exit) = self.exits.last() else {
                    return;
                };
                let value = known.unwrap_or(FIXED);
                match is_last && self.exits.len() == 1 {
                    true => self.set(self.function, exit.result, vec![value]),
                    false if is_last || known.is_some() => self.add(node, exit.result, value),
                    false => {}
                }
            }
        }
        if let Some(&exit) = self.exits.last() {
            self.go(exit.leave, None);
        }
    }

    /// Whether a `?` gives the answer of the whole function here, which it does not in a closure.
    pub(super) fn is_outside(&self) -> bool {
        self.has_answers && self.exits.len() == 1
    }

    /// The function ends with an error. That is a no.
    pub(super) fn fail(&mut self, node: NodeId, error: Option<Value>) {
        if let Some(error) = error {
            self.fail_with(node, error);
        }
        if self.is_outside() {
            self.decide(false);
        }
        if let Some(&exit) = self.exits.last() {
            self.go(exit.leave, None);
        }
    }
}
