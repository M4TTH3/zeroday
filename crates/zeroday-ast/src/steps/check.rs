//! Finds mistakes in core steps.
//!
//! A missing arrow or a value from nowhere only means that a bug is not reported, so nobody would
//! notice. The tests check every function that they read.

use std::collections::HashSet;

use super::{Block, BlockId, Body, Callee, EndKind, Mark, Step, StepKind, Var};
use crate::dominators::Dominators;
use crate::order::Arrows;
use crate::{ExitKind, File, Kind, NodeId, Order, Tree};

impl Body {
    /// Everything that is wrong with these steps, as text. Empty if all is fine. `file` is where the
    /// code is.
    pub fn mistakes(&self, file: &File) -> Vec<String> {
        let mut found = self.wrong_ways();
        // The others need blocks that are where they should be.
        if found.is_empty() {
            found.extend(self.wrong_places(&file.tree));
            found.extend(self.wrong_inputs());
            found.extend(self.hidden_calls(&file.tree));
            found.extend(self.lines_for_names(&file.tree));
            found.extend(self.read_too_early(file));
            found.extend(self.silent_ends(&file.tree));
            found.extend(self.wrong_answers(&file.tree));
            found.extend(self.never_done(&file.tree));
            found.extend(self.done_twice(&file.tree));
        }
        let unfinished = self.unfinished.iter();
        found.extend(unfinished.map(|&node| {
            let line = line_of(&file.tree, node);
            format!("nobody said what comes after line {line}")
        }));
        found
    }

    /// Ways that lead nowhere, and those that go back without a loop.
    fn wrong_ways(&self) -> Vec<String> {
        let count = self.blocks.len();
        let ways = (0..).zip(&self.blocks).flat_map(|(number, block)| {
            let ways = block.end.kind.ways().iter();
            ways.map(move |to| (number, to.index() as u32))
        });
        let known = ways.filter(|&(_, to)| (to as usize) < count);
        let next = Arrows::new(count, known.clone());
        let before = Arrows::new(count, known.map(|(from, to)| (to, from)));
        let dominators = Dominators::of(&next, &before);
        // Nobody gets to the end of a loop without its start. Code that never runs is fine too.
        let is_loop = |start: usize, end: usize| {
            let (start, end) = (start as u32, end as u32);
            let mut way = dominators.before_all(std::iter::once(end)).peekable();
            start == 0 || way.peek().is_none() || way.any(|block| block == start)
        };
        let mut found = Vec::new();
        for (number, block) in self.blocks.iter().enumerate() {
            for to in block.end.kind.ways().iter().map(|to| to.index()) {
                if to >= count {
                    found.push(format!("b{number} leads to b{to}, which is missing"));
                } else if to <= number && !is_loop(to, number) {
                    found.push(format!("b{number} goes back to b{to}"));
                }
            }
            if let EndKind::Branch { test, ways } = &block.end.kind {
                let is_fine = match test {
                    Some(_) => ways.len() == 2,
                    None => !ways.is_empty(),
                };
                if !is_fine {
                    found.push(format!("b{number} has {} ways", ways.len()));
                }
            }
        }
        found
    }

    fn is_inside(&self, tree: &Tree, node: NodeId) -> bool {
        node == self.root || tree.around(node).any(|around| around == self.root)
    }

    /// Whether some code is in a closure inside this function. That has steps of its own.
    fn is_in_another_body(&self, tree: &Tree, node: NodeId) -> bool {
        let mut between = tree.around(node).take_while(|&around| around != self.root);
        node != self.root && between.any(|around| Order::is_root(tree.kind(around)))
    }

    /// Steps about code that is not in this function.
    fn wrong_places(&self, tree: &Tree) -> Vec<String> {
        let mut found = Vec::new();
        for (number, block) in self.blocks.iter().enumerate() {
            let nodes = block.steps.iter().map(|step| step.node);
            let wrong = nodes
                .chain([block.end.node])
                .filter(|&node| !self.is_inside(tree, node) || self.is_in_another_body(tree, node));
            found.extend(wrong.map(|node| {
                let line = line_of(tree, node);
                format!("b{number} has a step about line {line}, which is somewhere else")
            }));
        }
        found
    }

    /// Inputs with the number of another one.
    fn wrong_inputs(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        let steps = self.blocks.iter().flat_map(|block| &block.steps);
        let wrong = steps.filter_map(|step| match step.kind {
            StepKind::Input { first, last, .. } if first > last || !seen.insert(last) => {
                Some(format!("there is another input {last}"))
            }
            _ => None,
        });
        wrong.collect()
    }

    /// Calls that [`Tree::call`] does not see. Rules ask there what runs, so they would miss them.
    fn hidden_calls(&self, tree: &Tree) -> Vec<String> {
        let steps = self.blocks.iter().flat_map(|block| &block.steps);
        let hidden = steps.filter_map(|step| {
            let StepKind::Call { callee, .. } = step.kind else {
                return None;
            };
            let has_name = !matches!(callee, Callee::Value(_) | Callee::BuiltIn(_));
            let line = tree.line(tree.node(step.node).span.start);
            (has_name && tree.call(step.node).is_none())
                .then(|| format!("the call in line {line} does not look like one"))
        });
        hidden.collect()
    }

    /// New variables that get their value in a step about all of `let a = b`. Whoever follows data
    /// looks for it at the `a`.
    fn lines_for_names(&self, tree: &Tree) -> Vec<String> {
        let steps = self.blocks.iter().flat_map(|block| &block.steps);
        let wrong = steps.filter(|step| {
            // A `let a;` has no value to look for.
            let has_name = matches!(step.kind, StepKind::Copy { to, .. }
                if self.names[to.index()].is_some());
            has_name && matches!(tree.kind(step.node), Kind::Let { .. })
        });
        let message = |step: &Step| {
            let line = tree.line(tree.node(step.node).span.start);
            format!("the step for the new variable in line {line} is not about its name")
        };
        wrong.map(message).collect()
    }

    /// Ends that do not say how the function is left, or what it gives back.
    fn silent_ends(&self, tree: &Tree) -> Vec<String> {
        let reached = self.reached();
        // Whether a [`Mark::Last`] on some way said how. Not every way does, because without the
        // last arm of a `match` in some builds, no arm may fit.
        let mut has_said = vec![false; self.blocks.len()];
        let mut found = Vec::new();
        // A block comes after those that lead to it.
        for (number, block) in self.blocks.iter().enumerate() {
            if !reached[number] {
                continue;
            }
            let mut marks = block.steps.iter().map(|step| &step.kind);
            has_said[number] |= marks.any(|kind| matches!(kind, StepKind::Mark(Mark::Last(_))));
            for to in block.end.kind.ways() {
                has_said[to.index()] |= has_said[number];
            }
            let line = || line_of(tree, block.end.node);
            let EndKind::Leave { how, value } = block.end.kind else {
                continue;
            };
            if how.is_none() && !has_said[number] {
                found.push(format!(
                    "nobody said how the function ends in line {}",
                    line()
                ));
            }
            let is_last = matches!(how, None | Some(ExitKind::End));
            if is_last && value.is_none() && self.values_of(block.end.node).next().is_some() {
                found.push(format!("the value of line {} is lost", line()));
            }
        }
        found
    }

    /// Answers on the wrong side of a branch, and questions with only one answer.
    fn wrong_answers(&self, tree: &Tree) -> Vec<String> {
        let answers = |block: &Block| {
            let answers = block.steps.iter().filter_map(|step| match step.kind {
                StepKind::Mark(Mark::Answer {
                    is,
                    only_no_error: false,
                }) => Some((step.node, is)),
                _ => None,
            });
            answers.collect::<Vec<_>>()
        };
        let mut found = Vec::new();
        for (number, block) in self.blocks.iter().enumerate() {
            let EndKind::Branch {
                test: Some(_),
                ways,
            } = &block.end.kind
            else {
                continue;
            };
            // Only the first one in a block is about this test.
            let is_wrong = |(to, expected): (&BlockId, bool)| {
                let first = answers(&self.blocks[to.index()]).first().copied();
                first.is_some_and(|(_, is)| is != expected)
            };
            if ways.iter().zip([true, false]).any(is_wrong) {
                found.push(format!("b{number} has the two answers the wrong way round"));
            }
        }
        let all: HashSet<(NodeId, bool)> = self.blocks.iter().flat_map(answers).collect();
        let mut alone: Vec<&(NodeId, bool)> = all
            .iter()
            .filter(|&&(node, is)| !all.contains(&(node, !is)))
            .collect();
        alone.sort();
        found.extend(alone.iter().map(|&&(node, is)| {
            let line = line_of(tree, node);
            format!("the question in line {line} can only be {is}")
        }));
        found
    }

    /// Code with steps, where none of them says that all of it has run.
    fn never_done(&self, tree: &Tree) -> Vec<String> {
        let steps = || self.blocks.iter().flat_map(|block| &block.steps);
        let done = steps().filter(|step| step.is_done).map(|step| step.node);
        let done: HashSet<NodeId> = done.collect();
        let open = steps()
            .map(|step| step.node)
            .filter(|node| !done.contains(node));
        let mut open: Vec<NodeId> = open.collect();
        open.sort();
        open.dedup();
        let open = open.iter().map(|&node| {
            let line = line_of(tree, node);
            format!("nobody said that the code in line {line} is done")
        });
        open.collect()
    }

    /// Code that is done twice in a row. It can be there twice only on different ways.
    fn done_twice(&self, tree: &Tree) -> Vec<String> {
        let mut found = Vec::new();
        for block in &self.blocks {
            let mut seen = HashSet::new();
            let done = block.steps.iter().filter(|step| step.is_done);
            let again = done.filter(|step| !seen.insert(step.node));
            found.extend(again.map(|step| {
                let line = line_of(tree, step.node);
                format!("the code in line {line} is done twice")
            }));
        }
        found
    }

    /// Variables that are read where some way did not set them before.
    fn read_too_early(&self, file: &File) -> Vec<String> {
        let mut found = Vec::new();
        let before = self.set_before(file);
        for (number, set) in before.into_iter().enumerate() {
            let Some(mut set) = set else { continue };
            let block = &self.blocks[number];
            let mut read = |var: Var, set: &Set| {
                if !set.has(var) {
                    let text = format!(
                        "b{number} reads {}, which has no value",
                        self.name_of(var, file)
                    );
                    if !found.contains(&text) {
                        found.push(text);
                    }
                }
            };
            for step in &block.steps {
                step.kind.each_read(&mut |var| read(var, &set));
                set.add(&step.kind);
            }
            block
                .end
                .kind
                .reads()
                .into_iter()
                .for_each(|var| read(var, &set));
        }
        let outside = self.set_outside(file);
        let mut is_set = Set(vec![0; self.names.len().div_ceil(64)]);
        let steps = self.blocks.iter().flat_map(|block| &block.steps);
        steps.for_each(|step| is_set.add(&step.kind));
        for &(_, var) in &self.values {
            if !is_set.has(var) && !outside.has(var) {
                let name = self.name_of(var, file);
                found.push(format!(
                    "{name} is the value of some code, but nobody sets it"
                ));
            }
        }
        found
    }

    /// A closure can use the variables around it. They have a value already.
    fn set_outside(&self, file: &File) -> Set {
        let mut outside = Set(vec![0; self.names.len().div_ceil(64)]);
        for (var, name) in (0..).map(Var).zip(&self.names) {
            if let Some(name) = name
                && !self.is_inside(&file.tree, file.names.created_at(*name))
            {
                outside.insert(var);
            }
        }
        outside
    }

    /// For each block, the variables that every way to it sets. `None` if nobody gets there.
    fn set_before(&self, file: &File) -> Vec<Option<Set>> {
        let mut before: Vec<Option<Set>> = vec![None; self.blocks.len()];
        before[0] = Some(self.set_outside(file));
        // What a loop sets does not count at its start, so once is not always enough.
        let mut has_changed = true;
        while has_changed {
            has_changed = false;
            for (number, block) in self.blocks.iter().enumerate() {
                let Some(mut set) = before[number].clone() else {
                    continue;
                };
                block.steps.iter().for_each(|step| set.add(&step.kind));
                for to in block.end.kind.ways() {
                    let known = &mut before[to.index()];
                    let new = known
                        .as_ref()
                        .map_or_else(|| set.clone(), |known| known.both(&set));
                    if known.as_ref() != Some(&new) {
                        *known = Some(new);
                        has_changed = true;
                    }
                }
            }
        }
        before
    }
}

fn line_of(tree: &Tree, node: NodeId) -> usize {
    tree.line(tree.node(node).span.start)
}

/// Some variables, with a bit for each.
#[derive(Clone, Debug, PartialEq)]
struct Set(Vec<u64>);

impl Set {
    fn has(&self, var: Var) -> bool {
        self.0[var.index() / 64] >> (var.index() % 64) & 1 == 1
    }

    fn insert(&mut self, var: Var) {
        self.0[var.index() / 64] |= 1 << (var.index() % 64);
    }

    fn add(&mut self, step: &StepKind) {
        if let Some(var) = step.sets() {
            self.insert(var);
        }
    }

    fn both(&self, other: &Set) -> Set {
        let pairs = self.0.iter().zip(&other.0);
        Set(pairs.map(|(one, other)| one & other).collect())
    }
}
