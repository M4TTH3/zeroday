//! Finds out in which order code runs from its core steps.

use std::sync::OnceLock;

use crate::order::{Answered, Arrows, START};
use crate::steps::{Block, Body, EndKind, Mark, Reader, Step, StepKind};
use crate::{Answer, ExitKind, NodeId, Order, Tree};

impl Order {
    /// Each step that somebody wrote is a point, and so is each answer.
    pub fn of_steps(tree: &Tree, body: &Body) -> Self {
        let mut builder = Builder {
            tree,
            nodes: vec![None],
            points: vec![(body.root, START)],
            arrows: Vec::new(),
            exits: Vec::new(),
            answers: Vec::new(),
            current: Vec::new(),
        };
        let mut before: Vec<Vec<usize>> = vec![Vec::new(); body.blocks.len()];
        for (number, block) in body.blocks.iter().enumerate() {
            if block.is_for(Reader::Order) {
                let next = body.next(block, Reader::Order);
                next.for_each(|to| before[to.index()].push(number));
            }
        }
        // Where the ways go on after each block, and the starts of loops with what leads back there.
        let mut after: Vec<Vec<u32>> = Vec::with_capacity(before.len());
        let mut loops = Vec::new();
        for (number, block) in body.blocks.iter().enumerate() {
            let (earlier, later): (Vec<usize>, Vec<usize>) =
                before[number].iter().partition(|&&from| from < number);
            builder.current = match number {
                0 => vec![START],
                _ => earlier
                    .iter()
                    .flat_map(|&from| &after[from])
                    .copied()
                    .collect(),
            };
            if !block.is_for(Reader::Order) {
                after.push(Vec::new());
                continue;
            }
            builder.meet();
            if !later.is_empty() {
                let start = builder.add_point(None);
                loops.extend(later.into_iter().map(|from| (from, start)));
            }
            builder.read(block);
            after.push(std::mem::take(&mut builder.current));
        }
        for (from, start) in loops {
            let back = after[from].iter().map(|&point| (point, start));
            builder.arrows.extend(back);
        }
        builder.finish()
    }
}

/// An [`Order`] that is not done yet.
struct Builder<'a> {
    tree: &'a Tree,
    nodes: Vec<Option<NodeId>>,
    points: Vec<(NodeId, u32)>,
    arrows: Vec<(u32, u32)>,
    exits: Vec<(u32, NodeId, ExitKind)>,
    answers: Vec<Answered>,
    /// The points that lead to the next one. Empty for code that never runs.
    current: Vec<u32>,
}

impl Builder<'_> {
    fn read(&mut self, block: &Block) {
        for step in &block.steps {
            self.step(step);
        }
        let node = block.end.node;
        match block.end.kind {
            EndKind::Goto(_) | EndKind::Branch { .. } => {}
            EndKind::Leave { how, .. } => {
                // A `break` in a macro ends no function.
                let how = how.filter(|how| !matches!(how, ExitKind::Break | ExitKind::Continue));
                if let Some(how) = how {
                    let point = self.last_point(node);
                    self.exits.push((point, node, how));
                }
                self.current.clear();
            }
            EndKind::Never => self.current.clear(),
        }
    }

    fn step(&mut self, step: &Step) {
        let node = step.node;
        match step.kind {
            StepKind::Mark(Mark::Answer { is, only_no_error }) => {
                let is_new = !self.is_after_part(node);
                let point = self.add_point(step.is_written.then_some(node));
                let answer = Answer {
                    question: node,
                    is,
                    only_no_error,
                };
                self.answers.push(Answered {
                    point,
                    answer,
                    is_new,
                });
            }
            // It is a point of its own, so that the end also comes after the last value.
            StepKind::Mark(Mark::Last(how)) => {
                let point = self.add_point(None);
                self.exits.push((point, node, how));
            }
            _ if step.is_written => {
                self.add_point(Some(node));
            }
            _ => {}
        }
    }

    /// Whether the only way here comes from the answer of a part of this question. For a true
    /// `a && b`, that is the one of `b`.
    fn is_after_part(&self, question: NodeId) -> bool {
        let [point] = self.current[..] else {
            return false;
        };
        let found = self.answers.binary_search_by_key(&point, |one| one.point);
        let Some(last) = found.ok().map(|at| self.answers[at].answer) else {
            return false;
        };
        // That an `x?` had no error says nothing about a question with the `x?` in it.
        !last.only_no_error
            && (last.question == question
                || self
                    .tree
                    .around(last.question)
                    .any(|around| around == question))
    }

    /// The point where some code ends the function.
    fn last_point(&mut self, node: NodeId) -> u32 {
        let own = |points: &[(NodeId, u32)]| {
            let last = points.iter().rev().find(|(other, _)| *other == node);
            last.map(|&(_, point)| point)
        };
        match self.current[..] {
            [point] => point,
            [] => own(&self.points).unwrap_or_else(|| self.add_point(None)),
            _ => self.add_point(None),
        }
    }

    /// Goes to a new point. If nothing leads there, it stays apart, and so does what comes next.
    fn add_point(&mut self, node: Option<NodeId>) -> u32 {
        let point = self.nodes.len() as u32;
        self.nodes.push(node);
        self.points.extend(node.map(|node| (node, point)));
        if !self.current.is_empty() {
            let from = self.current.iter().map(|&from| (from, point));
            self.arrows.extend(from);
            self.current = vec![point];
        }
        point
    }

    /// Ways from several blocks meet here.
    fn meet(&mut self) {
        /// With more, they first come to a point of their own. Without it, thousands of `#[cfg]` in
        /// a row would need millions of arrows.
        const MAX: usize = 8;

        self.current.sort_unstable();
        self.current.dedup();
        if self.current.len() > MAX {
            self.add_point(None);
        }
    }

    fn finish(mut self) -> Order {
        self.points.sort_unstable();
        let count = self.nodes.len();
        let questions = (0..).zip(&self.answers);
        let questions = questions.map(|(number, one)| (one.answer.question, number));
        let mut questions: Vec<(NodeId, u32)> = questions.collect();
        questions.sort_unstable();
        let back = self.arrows.iter().map(|&(from, to)| (to, from));
        Order {
            next: Arrows::new(count, self.arrows.iter().copied()),
            before: Arrows::new(count, back),
            nodes: self.nodes,
            points: self.points,
            exits: self.exits,
            answers: self.answers,
            questions,
            dominators: OnceLock::new(),
            meets: OnceLock::new(),
        }
    }
}
