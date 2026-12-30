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

    /// Two ways meet. Changes `into` to what can be true after either of them,
    /// and says whether that changed anything.
    ///
    /// To come to an end, each part may only ever go in one direction. Marks are
    /// only added, and passed checks are only removed.
    fn join(&mut self, into: &mut Self::Fact, other: Self::Fact) -> bool;

    /// A block starts here. Can forget what nobody needs from now on.
    fn enter(&mut self, _fact: &mut Self::Fact, _block: usize) {}

    /// How much is known. Decides when to give up.
    fn size(&self, fact: &Self::Fact) -> usize;

    /// Whether to give up for another reason.
    fn is_too_much(&self) -> bool {
        false
    }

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
    /// How much can be known in all blocks together. This is about 100 MB.
    const MAX_KNOWN: usize = 4_000_000;
    /// How much can be copied. This takes a second or two.
    const MAX_COPIED: usize = 100_000_000;

    let mut known: Vec<Option<A::Fact>> = vec![None; graph.blocks.len()];
    known[0] = Some(analysis.at_start());
    // Blocks are numbered from top to bottom, so taking the lowest one first
    // finishes a loop before going on.
    let mut todo = BTreeSet::from([0]);
    let mut rounds_left = graph.blocks.len() * MAX_ROUNDS;
    let mut copies_left = MAX_COPIED;
    let mut size = 0;
    while let Some(number) = todo.pop_first() {
        let Some(mut fact) = known[number].clone() else {
            continue;
        };
        let block = &graph.blocks[number];
        for &step in &block.steps {
            analysis.step(&mut fact, step);
        }
        rounds_left = rounds_left.checked_sub(1)?;
        copies_left = copies_left.checked_sub(analysis.size(&fact) * (1 + block.next.len()))?;
        // The last one is not a copy.
        let facts = std::iter::repeat_n(fact, block.next.len());
        for (mut fact, arrow) in facts.zip(&block.next) {
            if let Some(test) = &arrow.test
                && !analysis.branch(&mut fact, test)
            {
                continue;
            }
            analysis.enter(&mut fact, arrow.to);
            let is_new = match &mut known[arrow.to] {
                Some(into) => {
                    size -= analysis.size(into);
                    analysis.join(into, fact)
                }
                empty => {
                    *empty = Some(fact);
                    true
                }
            };
            size += known[arrow.to]
                .as_ref()
                .map_or(0, |fact| analysis.size(fact));
            if size > MAX_KNOWN || analysis.is_too_much() {
                return None;
            }
            if is_new {
                todo.insert(arrow.to);
            }
        }
    }
    Some(known)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{Action, Arrow, Block, Step, Value, Var, Variable};

    /// Which steps ran on every way to a point.
    struct Always;

    impl Analysis for Always {
        type Fact = BTreeSet<StepId>;

        fn at_start(&mut self) -> Self::Fact {
            BTreeSet::new()
        }

        fn step(&mut self, fact: &mut Self::Fact, step: StepId) {
            fact.insert(step);
        }

        fn join(&mut self, into: &mut Self::Fact, other: Self::Fact) -> bool {
            let before = into.len();
            into.retain(|step| other.contains(step));
            into.len() != before
        }

        fn size(&self, fact: &Self::Fact) -> usize {
            fact.len()
        }

        fn branch(&mut self, _fact: &mut Self::Fact, test: &Test) -> bool {
            test.yes
                .is_none_or(|yes| test.value != Value::Fixed(Some(!yes)))
        }
    }

    /// Block `n` has the step `n`. An arrow is where it starts and ends, and what
    /// has to be true.
    fn graph(blocks: usize, arrows: &[(usize, usize, Option<Test>)]) -> Graph {
        let root = zeroday_rust::read(String::new()).root();
        let block = |number: usize| Block {
            steps: vec![StepId(number as u32)],
            next: arrows
                .iter()
                .filter(|arrow| arrow.0 == number)
                .map(|&(_, to, test)| Arrow { to, test })
                .collect(),
        };
        let step = Step {
            node: root,
            action: Action::Set(Var(0), Vec::new()),
        };
        Graph {
            blocks: (0..blocks).map(block).collect(),
            result: Var(0),
            end: Some(blocks - 1),
            is_cut: false,
            keeps_fields: Default::default(),
            inputs_of_closures: Default::default(),
            answers: Default::default(),
            steps: vec![step; blocks],
            vars: vec![Variable {
                is_named: false,
                call: None,
                is_seen_by_caller: false,
                is_own_copy: false,
            }],
        }
    }

    /// The steps that always ran before each block.
    fn before(graph: &Graph) -> Vec<Option<Vec<u32>>> {
        let known = walk(graph, &mut Always).unwrap().into_iter();
        known
            .map(|fact| Some(fact?.into_iter().map(|step| step.0).collect()))
            .collect()
    }

    #[test]
    fn ways_that_meet_are_joined() {
        let graph = graph(4, &[(0, 1, None), (0, 2, None), (1, 3, None), (2, 3, None)]);
        let expected = [vec![], vec![0], vec![0], vec![0]];
        assert_eq!(before(&graph), expected.map(Some));
    }

    #[test]
    fn a_loop_is_repeated_until_nothing_changes() {
        // Block 1 is the start of a loop that can also be entered from block 2.
        let graph = graph(
            4,
            &[
                (0, 1, None),
                (0, 2, None),
                (1, 2, None),
                (2, 1, None),
                (1, 3, None),
            ],
        );
        let expected = [vec![], vec![0], vec![0], vec![0, 1]];
        assert_eq!(before(&graph), expected.map(Some));
    }

    #[test]
    fn a_way_that_is_never_taken_is_left_out() {
        let test = |yes| Some(Test::is(Value::Fixed(Some(true)), yes));
        let graph = graph(3, &[(0, 1, test(false)), (0, 2, test(true))]);
        assert_eq!(before(&graph), [Some(vec![]), None, Some(vec![0])]);
    }
}
