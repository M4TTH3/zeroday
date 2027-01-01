//! Loops, and code that leaves them or the function.

use zeroday_ast::steps::{
    BlockId, BuiltIn, Callee, Difference, EndKind, Is, Mark, Part, Shape, Spot, StepKind, Test, Var,
};
use zeroday_ast::{ExitKind, Leaving, NodeId, Span, ends};

use super::Cutter;

/// Something that `break` can leave.
pub(super) struct Frame<'a> {
    pub label: Option<&'a str>,
    /// What runs after it.
    pub leave: BlockId,
    /// Where the next round starts. `None` for a block with a label.
    pub again: Option<BlockId>,
    /// The variable with its value.
    pub result: Option<Var>,
    /// Whether a `break x` can give it one, as in a `loop`.
    pub can_give: bool,
}

impl<'a> Cutter<'a> {
    // Loops

    /// Starts a loop, and gives its first block.
    fn open(
        &mut self,
        node: NodeId,
        label: Option<Span>,
        leave: BlockId,
        can_give: bool,
    ) -> BlockId {
        let again = self.out.block();
        self.out.goto(node, again);
        self.out.start(again);
        self.frames.push(Frame {
            label: label.map(|label| self.text(label)),
            leave,
            again: Some(again),
            result: None,
            can_give,
        });
        again
    }

    /// Ends a loop, and goes on after it. Gives the value of a `break x`.
    fn close(&mut self, node: NodeId, again: BlockId, after: BlockId) -> Option<Var> {
        self.out.goto(node, again);
        let result = self.frames.pop().and_then(|frame| frame.result);
        self.out.start(after);
        self.done(node);
        result
    }

    /// `loop { .. }`, which only a `break` ends. Gives the value of a `break x`.
    pub(super) fn endless(
        &mut self,
        node: NodeId,
        label: Option<Span>,
        body: NodeId,
    ) -> Option<Var> {
        let after = self.out.block();
        let again = self.open(node, label, after, true);
        self.value(body);
        if self.sees(Difference::EndlessHasEnd) {
            let (round, end) = (self.out.block(), self.out.block());
            self.out.made(node, StepKind::Mark(Mark::Endless));
            self.out.any_of(node, vec![round, end]);
            self.out.start(end);
            if let Some(result) = self.frames.last().and_then(|frame| frame.result) {
                self.set_nothing(node, result);
            }
            self.out.goto(node, after);
            self.out.start(round);
        }
        self.close(node, again, after)
    }

    pub(super) fn while_loop(
        &mut self,
        node: NodeId,
        label: Option<Span>,
        condition: NodeId,
        body: NodeId,
    ) {
        let after = self.out.block();
        let again = self.open(node, label, after, false);
        self.test(condition, after);
        self.value(body);
        self.close(node, again, after);
    }

    /// `for x in all` asks for the next one until there is none.
    pub(super) fn for_loop(&mut self, node: NodeId, label: Option<Span>, parts: [NodeId; 3]) {
        let [pattern, over, body] = parts;
        let over = self.something(over);
        let after = self.out.block();
        let again = self.open(node, label, after, false);
        let item = self.made(node, |to| StepKind::Call {
            to,
            callee: Callee::BuiltIn(BuiltIn::Next),
            args: Box::new([over]),
        });
        let inside = self.out.block();
        let test = Test {
            on: item,
            is: Is::Ok,
        };
        self.split_to(node, test, inside, after);
        self.read(pattern);
        self.bind(node, pattern, &Spot::from(item).part(Part::Some));
        self.value(body);
        self.close(node, again, after);
    }

    // Ways out

    /// What a `break` or `continue` leaves.
    fn frame(&mut self, label: Option<Span>) -> Option<&mut Frame<'a>> {
        let label = label.map(|label| self.text(label));
        let mut frames = self.frames.iter_mut().rev();
        frames.find(|frame| match label {
            Some(label) => frame.label == Some(label),
            None => frame.again.is_some(),
        })
    }

    /// `break`, also with a value. In a rule of a macro, the loop can be around the call of it.
    pub(super) fn leave_loop(&mut self, node: NodeId, label: Option<Span>, value: Option<NodeId>) {
        let value = value.and_then(|value| self.value(value));
        let new = value.map(|_| self.out.var());
        let frame = self.frame(label).map(|frame| {
            frame.result = frame.result.or(new);
            (frame.leave, frame.result)
        });
        match (frame.and_then(|(_, result)| result), value) {
            (Some(to), Some(from)) => {
                let from = from.into();
                self.out.made(node, StepKind::Copy { to, from });
            }
            (Some(to), None) => self.set_nothing(node, to),
            (None, _) => {}
        }
        self.done(node);
        let kind = match frame {
            Some((leave, _)) => EndKind::Goto(leave),
            None => EndKind::Leave {
                how: Some(ExitKind::Break),
                value,
            },
        };
        self.out.end(node, kind);
        self.start_dead_code();
    }

    /// `continue`
    pub(super) fn go_on(&mut self, node: NodeId, label: Option<Span>) {
        self.done(node);
        let again = self.frame(label).and_then(|frame| frame.again);
        let kind = match again {
            Some(again) => EndKind::Goto(again),
            None => EndKind::Leave {
                how: Some(ExitKind::Continue),
                value: None,
            },
        };
        self.out.end(node, kind);
        self.start_dead_code();
    }

    /// `return`, also with a value.
    pub(super) fn give_back(&mut self, node: NodeId, value: Option<NodeId>) {
        let last = value.map_or_else(Vec::new, |value| self.last_values(value));
        let how = match last[..] {
            [one] if self.is_error(one) => Some(ExitKind::Error),
            [] | [_] => Some(ExitKind::Return),
            // Each branch says so itself.
            _ => None,
        };
        if how.is_none() {
            self.returned.extend(last);
        }
        let value = value.and_then(|value| self.value(value));
        self.done(node);
        self.leave(node, how, value);
    }

    /// Ends the function here. The code after this never runs.
    fn leave(&mut self, node: NodeId, how: Option<ExitKind>, value: Option<Var>) {
        self.out.end(node, EndKind::Leave { how, value });
        self.start_dead_code();
    }

    /// The `Err(error)` that a function gives back.
    pub(super) fn failed_with(&mut self, node: NodeId, error: Var) -> Var {
        self.made(node, |to| StepKind::Make {
            to,
            what: Shape::Result,
            parts: Box::new([(Part::Error, error)]),
            base: None,
        })
    }

    /// `x?` goes on with what is in the `Ok`, and gives back any error.
    pub(super) fn or_return(&mut self, node: NodeId, value: NodeId) -> Var {
        let is_sure = self.is_error(value);
        let on = self.something(value);
        self.done(node);
        let (good, bad) = (self.out.block(), self.out.block());
        match is_sure {
            true => self.out.goto(node, bad),
            false => {
                let kind = EndKind::Branch {
                    test: Some(Test { on, is: Is::Ok }),
                    ways: vec![good, bad],
                };
                self.out.end(node, kind);
            }
        }
        self.out.start(bad);
        let from = Spot::from(on).part(Part::Error);
        let error = self.made(node, |to| StepKind::Copy { to, from });
        let error = self.made(node, |to| StepKind::Call {
            to,
            callee: Callee::BuiltIn(BuiltIn::Into),
            args: Box::new([error]),
        });
        let value = Some(self.failed_with(node, error));
        let how = Some(ExitKind::Error);
        self.out.end(node, EndKind::Leave { how, value });
        self.out.start(good);
        let mark = Mark::Answer {
            is: true,
            only_no_error: true,
        };
        self.out.made(node, StepKind::Mark(mark));
        let from = Spot::from(on).part(Part::Ok);
        self.made(node, |to| StepKind::Copy { to, from })
    }

    /// Stops here after something like `panic!()` or `exit(1)`. `given` is the value of that code,
    /// which is the error for `bail!(text)`.
    pub(super) fn stop_after(&mut self, node: NodeId, given: Var) {
        let call = self.at(node);
        // Somebody who sees any exit gets them from `leave_any`.
        let reads_macros = !self.sees(Difference::AnyExit);
        let same = reads_macros
            .then(|| self.project.same_macro(call))
            .flatten();
        match ends(self.project, same.unwrap_or(call)) {
            Some((how, true)) => {
                let is_error = how == ExitKind::Error;
                let value = is_error.then(|| self.failed_with(node, given));
                self.leave(node, Some(how), value);
            }
            // `check` did this already.
            Some((_, false)) => {}
            None if reads_macros => {
                if let Some(leaving) = self.macros.at(self.project, call) {
                    self.leave_macro(node, &leaving, given);
                }
            }
            None => {}
        }
    }

    /// For [`Difference::AnyExit`]. The code goes on, or leaves any loop or the function. `given` is
    /// the value of the macro.
    pub(super) fn leave_any(&mut self, node: NodeId, given: Var) {
        let leaving = self.macros.at(self.project, self.at(node));
        let gives = leaving.map(|leaving| leaving.gives).unwrap_or_default();
        let exits = match gives[..] {
            [] => vec![(ExitKind::Return, None)],
            _ => gives.into_iter().map(|how| (how, Some(given))).collect(),
        };
        let ends: Vec<BlockId> = exits.iter().map(|_| self.out.block()).collect();
        let broken: Vec<BlockId> = self.frames.iter().map(|_| self.out.block()).collect();
        let after = self.out.block();
        let ways = ends.iter().chain(&broken).chain([&after]);
        self.out.any_of(node, ways.copied().collect());
        for ((how, given), block) in exits.into_iter().zip(ends) {
            self.out.start(block);
            self.leave_in_macro(node, how, given);
        }
        for (number, block) in broken.into_iter().enumerate() {
            self.out.start(block);
            self.leave_without_value(node, number);
        }
        self.out.start(after);
    }

    /// Leaves one of the `frames` in the middle of a macro.
    fn leave_without_value(&mut self, node: NodeId, frame: usize) {
        let Frame {
            leave,
            result,
            can_give,
            ..
        } = self.frames[frame];
        // A `break x` after this one sets the same variable.
        let result = result.or_else(|| can_give.then(|| self.out.var()));
        self.frames[frame].result = result;
        if let Some(result) = result {
            self.set_nothing(node, result);
        }
        self.out.goto(node, leave);
    }

    /// Leaves the function in the middle of a macro. `given` has the inputs of the macro, if it gives
    /// back some of that. We do not know anything else about the value.
    fn leave_in_macro(&mut self, node: NodeId, how: ExitKind, given: Option<Var>) {
        let value = match (how, given) {
            (ExitKind::Panic, _) => None,
            (ExitKind::Error, Some(given)) => Some(self.failed_with(node, given)),
            (_, Some(given)) => Some(given),
            (_, None) => {
                let uses = Box::default();
                Some(self.made(node, |to| StepKind::Unknown { to, uses }))
            }
        };
        let how = Some(how);
        self.out.end(node, EndKind::Leave { how, value });
    }

    /// One of the project's own macros can leave the function, or the loop around it. `given` is the
    /// value of the macro.
    fn leave_macro(&mut self, node: NodeId, leaving: &Leaving, given: Var) {
        let frame = self.frames.iter().rposition(|frame| frame.again.is_some());
        let mut ways = Vec::new();
        let exits = leaving.exits.iter().map(|_| self.out.block());
        ways.extend(exits);
        let broken = (leaving.has_break && frame.is_some()).then(|| self.out.block());
        ways.extend(broken);
        let again = frame.and_then(|frame| self.frames[frame].again);
        ways.extend(again.filter(|_| leaving.has_continue));
        let after = self.out.block();
        ways.extend(leaving.goes_on.then_some(after));
        let blocks = ways.clone();
        match ways[..] {
            [] => self.out.end(node, EndKind::Never),
            _ => self.out.any_of(node, ways),
        }
        for (&how, block) in leaving.exits.iter().zip(blocks) {
            self.out.start(block);
            let given = leaving.gives.contains(&how).then_some(given);
            self.leave_in_macro(node, how, given);
        }
        if let (Some(block), Some(frame)) = (broken, frame) {
            self.out.start(block);
            self.leave_without_value(node, frame);
        }
        self.out.start(after);
    }
}
