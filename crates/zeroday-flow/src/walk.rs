//! Finds out what can be true at each point of a function.
//!
//! This part only knows how to go through a graph. What to look for comes from
//! an [`Analysis`].

use std::collections::BTreeSet;

use crate::graph::{Graph, StepId, Test};

/// Rules for one kind of question about a function.
pub trait Analysis {
    /// What is known at one point.
    type Fact: Clone;

    /// What is known where the function starts.
    fn at_start(&mut self) -> Self::Fact;

    /// What a step changes.
    fn step(&mut self, fact: &mut Self::Fact, step: StepId);

    /// Two ways meet. Adds to `into` what is only known on the other one, and
    /// says whether that changed anything.
    ///
    /// To come to an end, this may only ever go in one direction. Something that
    /// was added can never be taken away again.
    fn join(&mut self, into: &mut Self::Fact, other: Self::Fact) -> bool;

    /// Goes past a test. Gives `false` if that can never happen.
    fn branch(&mut self, _fact: &mut Self::Fact, _test: &Test) -> bool {
        true
    }
}

/// Goes through a function until nothing new turns up. Gives what is known at
/// the start of each block, or `None` for a block that never runs.
///
/// The whole result is `None` if it takes far too long.
pub fn walk<A: Analysis>(graph: &Graph, analysis: &mut A) -> Option<Vec<Option<A::Fact>>> {
    /// Real functions need two or three rounds for each loop around a block.
    const MAX_ROUNDS: usize = 100;

    let mut known: Vec<Option<A::Fact>> = vec![None; graph.blocks.len()];
    known[0] = Some(analysis.at_start());
    // Blocks are numbered from top to bottom, so taking the lowest one first
    // finishes a loop before going on.
    let mut todo = BTreeSet::from([0]);
    let mut left = graph.blocks.len() * MAX_ROUNDS;
    while let Some(number) = todo.pop_first() {
        left = left.checked_sub(1)?;
        let Some(mut fact) = known[number].clone() else {
            continue;
        };
        let block = &graph.blocks[number];
        for &step in &block.steps {
            analysis.step(&mut fact, step);
        }
        for arrow in &block.next {
            let mut fact = fact.clone();
            if let Some(test) = &arrow.test
                && !analysis.branch(&mut fact, test)
            {
                continue;
            }
            let is_new = match &mut known[arrow.to] {
                Some(into) => analysis.join(into, fact),
                empty => {
                    *empty = Some(fact);
                    true
                }
            };
            if is_new {
                todo.insert(arrow.to);
            }
        }
    }
    Some(known)
}
