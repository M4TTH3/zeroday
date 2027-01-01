//! Finds mistakes in core steps.
//!
//! A missing arrow or a value from nowhere only means that a bug is not reported, so nobody would
//! notice. The tests check every function that they read.

use super::{Body, EndKind, Reader, StepKind, Var};
use crate::dominators::Dominators;
use crate::order::Arrows;
use crate::{File, NodeId, Tree};

impl Body {
    /// Everything that is wrong with these steps, as text. Empty if all is fine. `file` is where the
    /// code is.
    pub fn mistakes(&self, file: &File) -> Vec<String> {
        let mut found = self.wrong_ways();
        // The others need blocks that are where they should be.
        if found.is_empty() {
            found.extend(self.wrong_places(&file.tree));
            found.extend(self.read_too_early(file));
        }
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

    /// Steps about code that is not in this function.
    fn wrong_places(&self, tree: &Tree) -> Vec<String> {
        let mut found = Vec::new();
        for (number, block) in self.blocks.iter().enumerate() {
            let nodes = block.steps.iter().map(|step| step.node);
            let wrong = nodes
                .chain([block.end.node])
                .filter(|&node| !self.is_inside(tree, node));
            found.extend(wrong.map(|node| {
                let line = tree.line(tree.node(node).span.start);
                format!("b{number} has a step about line {line}, which is somewhere else")
            }));
        }
        found
    }

    /// Variables that are read where some way did not set them before.
    fn read_too_early(&self, file: &File) -> Vec<String> {
        let mut found = Vec::new();
        for reader in [Reader::Order, Reader::Data] {
            let before = self.set_before(reader, file);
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
        }
        found
    }

    /// For each block, the variables that every way to it sets. `None` if nobody gets there.
    fn set_before(&self, reader: Reader, file: &File) -> Vec<Option<Set>> {
        let mut start = Set(vec![0; self.names.len().div_ceil(64)]);
        for (var, name) in (0..).map(Var).zip(&self.names) {
            // A closure can use the variables around it. They have a value already.
            if let Some(name) = name
                && !self.is_inside(&file.tree, file.names.created_at(*name))
            {
                start.insert(var);
            }
        }
        let mut before: Vec<Option<Set>> = vec![None; self.blocks.len()];
        before[0] = Some(start);
        // What a loop sets does not count at its start, so once is not always enough.
        let mut has_changed = true;
        while has_changed {
            has_changed = false;
            for (number, block) in self.blocks.iter().enumerate() {
                let Some(mut set) = before[number].clone() else {
                    continue;
                };
                block.steps.iter().for_each(|step| set.add(&step.kind));
                for to in self.next(block, reader) {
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
