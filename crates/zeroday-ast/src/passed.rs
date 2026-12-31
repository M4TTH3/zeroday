//! Which of some places was the last one that every way to other code goes through.
//!
//! Rules ask this for one line after another. So the places are sorted once, and then each answer
//! only takes a few steps.

use std::collections::HashSet;

use crate::order::{Arrows, START};
use crate::{NodeId, Order, Tree};

/// Some points of an [`Order`]. [`Order::passed`] sorts them.
#[derive(Debug, Default)]
pub struct Passed(Vec<Mark>);

#[derive(Debug)]
struct Mark {
    point: u32,
    /// Where the code is that no way gets to without this point, see `Dominators::behind`.
    behind: (u32, u32),
    /// The last one before this.
    before: Option<usize>,
}

/// Where a value can be another one than before. [`Order::values`] finds out.
#[derive(Debug)]
pub struct Values(Passed);

impl Order {
    /// Sorts some points, as [`Order::answers`] gives them.
    pub fn passed(&self, points: impl IntoIterator<Item = u32>) -> Passed {
        let points = points.into_iter();
        let behind = points.filter_map(|point| Some((self.dominators().behind(point)?, point)));
        let mut behind: Vec<((u32, u32), u32)> = behind.collect();
        behind.sort_unstable();
        behind.dedup();
        let mut marks: Vec<Mark> = Vec::with_capacity(behind.len());
        for (behind, point) in behind {
            let last = marks.len().checked_sub(1);
            let mut around = std::iter::successors(last, |&at| marks[at].before);
            let before = around.find(|&at| behind.0 < marks[at].behind.1);
            marks.push(Mark {
                point,
                behind,
                before,
            });
        }
        Passed(marks)
    }

    /// Whether every way to `later` goes through `first`, or nothing ever gets there. Both have to be
    /// in this function. This is [`Order::is_always_after`] for only one piece of code, and takes a few
    /// steps.
    pub fn is_always_behind(&self, tree: &Tree, later: NodeId, first: NodeId) -> bool {
        let dominators = self.dominators();
        let behind = self.points_of(first).iter();
        let behind = behind.filter_map(|&(_, point)| dominators.behind(point));
        let behind: Vec<(u32, u32)> = behind.collect();
        let is_behind = |&(_, point): &(NodeId, u32)| match dominators.behind(point) {
            Some((number, _)) => behind.iter().any(|one| one.0 < number && number < one.1),
            None => true,
        };
        let later = self.piece(tree, later);
        !behind.is_empty() && later.is_some_and(|(_, points)| points.iter().all(is_behind))
    }

    /// Finds out where a value can be another one than before, if these pieces of code change it.
    /// That is after each of them, and where such a way meets others.
    pub fn values(&self, tree: &Tree, changes: impl IntoIterator<Item = NodeId>) -> Values {
        let mut new = HashSet::from([START]);
        let points = changes
            .into_iter()
            .filter_map(|node| self.piece(tree, node));
        let points = points.flat_map(|(_, points)| points);
        let mut todo: Vec<u32> = points.map(|&(_, point)| point).collect();
        while let Some(point) = todo.pop() {
            if new.insert(point) {
                todo.extend(self.meets().from(point));
            }
        }
        Values(self.passed(new))
    }

    /// For each point, where the ways that went through it first meet others that did not.
    fn meets(&self) -> &Arrows {
        self.meets.get_or_init(|| {
            let dominators = self.dominators();
            let mut arrows = Vec::new();
            // The last place that each point got.
            let mut last = vec![START; self.nodes.len()];
            for point in 1..self.nodes.len() as u32 {
                let end = dominators.last_before(point);
                for &from in self.before.from(point).iter().filter(|_| end.is_some()) {
                    let mut at = Some(from).filter(|&from| dominators.behind(from).is_some());
                    while let Some(now) = at.filter(|_| at != end) {
                        // All that are before this one have it too.
                        if std::mem::replace(&mut last[now as usize], point) == point {
                            break;
                        }
                        arrows.push((now, point));
                        at = dominators.last_before(now);
                    }
                }
            }
            Arrows::new(self.nodes.len(), arrows.iter().copied())
        })
    }
}

impl Passed {
    /// Those that no way to some code can avoid, from the last to the first. It can be the point of
    /// the code itself. Empty for code that never runs, or that is not in this function.
    pub fn before(&self, order: &Order, tree: &Tree, to: NodeId) -> impl Iterator<Item = u32> {
        let points = order.piece(tree, to).map_or(&[][..], |(_, points)| points);
        let point = order
            .dominators()
            .last_of(points.iter().map(|&(_, point)| point));
        let last = point.and_then(|point| self.last_at(order, point));
        let all = std::iter::successors(last, |&at| self.0[at].before);
        all.map(|at| self.0[at].point)
    }

    fn last_at(&self, order: &Order, point: u32) -> Option<usize> {
        let (first, _) = order.dominators().behind(point)?;
        let count = self.0.partition_point(|mark| mark.behind.0 <= first);
        let mut around = std::iter::successors(count.checked_sub(1), |&at| self.0[at].before);
        around.find(|&at| first < self.0[at].behind.1)
    }
}

impl Values {
    /// Whether the value is surely still the same at `later` as it was at `first`. Every way to
    /// `later` has to go through `first`.
    pub fn is_same(&self, order: &Order, tree: &Tree, first: NodeId, later: NodeId) -> bool {
        let [first, later] = [first, later].map(|node| self.version(order, tree, node));
        first.is_some() && first == later
    }

    /// Which value it is in some code. Two places with the same answer have the same value.
    /// `None` if it can be another one in a part of the code.
    pub fn version(&self, order: &Order, tree: &Tree, node: NodeId) -> Option<usize> {
        let (_, points) = order.piece(tree, node)?;
        // A condition has a point for each answer. Some of them are never reached.
        let points = points.iter();
        let mut from = points.filter_map(|&(_, point)| self.0.last_at(order, point));
        let first = from.next()?;
        from.all(|other| other == first).then_some(first)
    }
}
