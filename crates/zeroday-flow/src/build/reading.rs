//! The steps of some code, and what is known about its variables while we go through them.

use std::collections::HashMap;
use std::rc::Rc;

use zeroday_ast::steps::{
    self, BlockId, Body, BuiltIn, Callee, Const, EndKind, Part, Spot, StepKind,
};
use zeroday_ast::{NodeId, VariableId};

use super::FIXED;
use super::closures::Giver;
use crate::graph::Value;

/// The steps of some code, and what we need to know about its variables.
pub(super) struct Code {
    pub(super) body: Body,
    pub(super) roles: Vec<Role>,
    /// The step that gives each variable its value, by block and place. `None` if there are several.
    makers: Vec<Option<(usize, usize)>>,
    /// The block where a branch asks for the variable.
    pub(super) asked_in: Vec<Option<usize>>,
    /// Whether a step uses the variable. The end of a block does not count.
    pub(super) is_read: Vec<bool>,
    /// Whether something is written to what the variable leads to.
    pub(super) is_written_to: Vec<bool>,
    /// Whether this is a copy of a variable that has another value when somebody reads the copy.
    pub(super) is_kept: Vec<bool>,
}

/// What a variable of a [`Body`] is for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Role {
    /// It has a name in the code.
    Named(VariableId),
    /// One step makes this value. With a `#[cfg]`, there is none of it in other builds.
    Value,
    /// The same, but nobody reads it.
    Unused,
    /// Several branches give it a value, as for the result of an `if`.
    Result,
    /// They only say yes, no or nothing, as for `a && b`.
    Answer,
}

/// What happens at the end of some code.
#[derive(Clone, Copy)]
pub(super) enum After {
    /// A function, a closure or an `async` block ends.
    Leaves,
    /// It is a question, and goes on in the first block for a yes and in the second one for a no.
    Asks(usize, usize),
    /// The function around it goes on in this block.
    GoesOn(usize),
}

/// Some code while we read it. That can happen several times, for each place where a closure runs.
pub(super) struct Reading {
    pub(super) code: Rc<Code>,
    pub(super) after: After,
    /// What the variables of the body are in the graph. `None` for one that has nothing yet.
    pub(super) values: Vec<Option<Value>>,
    /// The code that each of them is the value of.
    pub(super) sources: Vec<Option<NodeId>>,
    /// The block in the graph for each one of the body.
    pub(super) blocks: Vec<usize>,
    /// Who runs a closure, and with what. `None` if this is no closure.
    pub(super) giver: Option<Giver>,
    /// For the input of a closure that we read, its first step and its number.
    pub(super) input: (usize, usize),
    /// What the code gives, if it goes on after that.
    pub(super) result: Value,
}

impl Code {
    pub(super) fn new(body: Body) -> Self {
        let count = body.names.len();
        let mut makers: Vec<Vec<(usize, usize)>> = vec![Vec::new(); count];
        let mut has_data = vec![false; count];
        let [mut is_read, mut is_given, mut is_written_to] = [(); 3].map(|()| vec![false; count]);
        let mut asked_in = vec![None; count];
        for (number, block) in body.blocks.iter().enumerate() {
            for (place, step) in block.steps.iter().enumerate() {
                step.kind.each_read(&mut |var| is_read[var.index()] = true);
                let is_nothing = matches!(
                    step.kind,
                    StepKind::Const {
                        value: Const::Nothing,
                        ..
                    }
                );
                if let Some(to) = step.kind.sets().filter(|_| !is_nothing) {
                    makers[to.index()].push((number, place));
                    has_data[to.index()] |= !matches!(step.kind, StepKind::Const { .. });
                }
                if let StepKind::Replace { at, .. } | StepKind::Add { at, .. } = &step.kind {
                    is_written_to[at.var.index()] = true;
                }
            }
            if let Some(var) = block.end.kind.reads() {
                is_given[var.index()] = true;
                if let EndKind::Branch { .. } = block.end.kind {
                    asked_in[var.index()] = Some(number);
                }
            }
        }
        // The end of a branch gives its value to the variable of all of them.
        let is_end = |(block, place): (usize, usize)| {
            let step: &steps::Step = &body.blocks[block].steps[place];
            let is_whole =
                matches!(&step.kind, StepKind::Copy { from, .. } if from.parts.is_empty());
            is_whole && !step.is_done
        };
        let kept = kept(&body);
        let roles = body.names.iter().zip(&makers).enumerate();
        let roles = roles.map(|(var, (name, makers))| match (name, &makers[..]) {
            (Some(name), _) => Role::Named(*name),
            (None, [] | [_]) if !is_read[var] && !is_given[var] => Role::Unused,
            (None, []) => Role::Value,
            (None, &[only]) if !is_end(only) => Role::Value,
            _ if has_data[var] => Role::Result,
            _ => Role::Answer,
        });
        Code {
            roles: roles.collect(),
            makers: makers
                .iter()
                .map(|makers| match makers[..] {
                    [only] => Some(only),
                    _ => None,
                })
                .collect(),
            body,
            asked_in,
            is_read,
            is_written_to,
            is_kept: kept,
        }
    }
}

/// The copies that somebody reads after the variable got another value, as in
/// `#[cfg(unix)] let (a, b) = a`. That sets `a` first, and then reads the old one for `b`. Only
/// within one block, because nobody writes it in another way.
fn kept(body: &Body) -> Vec<bool> {
    let count = body.names.len();
    let mut kept = vec![false; count];
    // The step that gave each variable its value last, by number.
    let mut set_at = vec![0; count];
    let mut number = 0;
    for block in &body.blocks {
        // Each copy, with the variable and the step that made it.
        let mut copies: HashMap<steps::Var, (steps::Var, usize)> = HashMap::new();
        for step in &block.steps {
            number += 1;
            step.kind.each_read(&mut |var| {
                let copy = copies.get(&var);
                kept[var.index()] |=
                    copy.is_some_and(|&(of, made_at)| set_at[of.index()] > made_at);
            });
            let Some(to) = step.kind.sets() else {
                continue;
            };
            set_at[to.index()] = number;
            if let StepKind::Copy { from, .. } = &step.kind
                && from.parts.is_empty()
                && body.names[to.index()].is_none()
                && body.names[from.var.index()].is_some()
            {
                copies.insert(to, (from.var, number));
            }
        }
    }
    kept
}

impl Reading {
    pub(super) fn new(
        code: Rc<Code>,
        after: After,
        giver: Option<Giver>,
        blocks: Vec<usize>,
    ) -> Self {
        let count = code.roles.len();
        Reading {
            code,
            after,
            values: vec![None; count],
            sources: vec![None; count],
            blocks,
            giver,
            input: (0, 0),
            result: FIXED,
        }
    }

    /// The value of a variable without a name.
    pub(super) fn value(&self, var: steps::Var) -> Value {
        self.values[var.index()].unwrap_or(FIXED)
    }

    /// The code that a variable is the value of.
    pub(super) fn source(&self, var: steps::Var) -> Option<NodeId> {
        self.sources[var.index()]
    }

    /// The same, also for a closure or another value that we do not read where it is made.
    pub(super) fn code_of(&self, var: steps::Var) -> Option<NodeId> {
        let maker = || self.code.body.made_by(var).map(|step| step.node);
        self.source(var).or_else(maker)
    }

    /// The value of some code that was read before.
    pub(super) fn value_of(&self, code: NodeId) -> Option<Value> {
        let var = self.code.body.values_of(code).next()?;
        self.values[var.index()]
    }

    /// The step that made a value, if it is only one.
    pub(super) fn real_maker(&self, var: steps::Var) -> Option<&steps::Step> {
        let (block, place) = self.code.makers[var.index()]?;
        Some(&self.code.body.blocks[block].steps[place])
    }

    /// The name that a variable has in the code.
    pub(super) fn name_of(&self, var: steps::Var) -> Option<VariableId> {
        self.code.body.names[var.index()]
    }

    /// Whether this is what a `for` gives in each round.
    pub(super) fn is_an_item(&self, var: steps::Var) -> bool {
        let maker = self.real_maker(var).map(|step| &step.kind);
        matches!(
            maker,
            Some(StepKind::Call {
                callee: Callee::BuiltIn(BuiltIn::Next),
                ..
            })
        )
    }

    /// Whether this is a part of what a `for` gives in each round, or some item of a list.
    pub(super) fn is_one_of_several(&self, spot: &Spot) -> bool {
        let before = |spot: &&Spot| match &self.real_maker(spot.var)?.kind {
            StepKind::Copy { from, .. } | StepKind::Ref { of: from, .. }
                if self.name_of(spot.var).is_none() =>
            {
                Some(from)
            }
            _ => None,
        };
        std::iter::successors(Some(spot), before).any(|spot| {
            let mut parts = spot.parts.iter();
            self.is_an_item(spot.var) || parts.any(|part| matches!(part, Part::Any | Part::Slice))
        })
    }

    /// Whether a spot is a field such as `user.name`, or what a reference to one leads to.
    pub(super) fn is_a_field(&self, spot: &Spot) -> bool {
        let last = match &self.real_maker(spot.var).map(|step| &step.kind) {
            Some(StepKind::Ref { of, .. }) if spot.parts.is_empty() => of.parts.last(),
            _ => spot.parts.last(),
        };
        matches!(last, Some(Part::Field(_) | Part::Number(_)))
    }

    /// Whether a variable only says yes or no, so that each branch before it knows which one.
    pub(super) fn is_an_answer(&self, var: steps::Var) -> bool {
        self.code.roles[var.index()] == Role::Answer
    }

    pub(super) fn block(&self, block: BlockId) -> usize {
        self.blocks[block.index()]
    }

    /// Whether nobody ever gets to a block, as for when no arm of a `match` fits.
    pub(super) fn is_nowhere(&self, block: BlockId) -> bool {
        let block = &self.code.body.blocks[block.index()];
        block.steps.is_empty() && matches!(block.end.kind, EndKind::Never)
    }
}
