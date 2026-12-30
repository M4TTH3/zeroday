//! Which of some changes, such as those of one variable, was the last one before other code.

use std::collections::HashSet;
use std::rc::Rc;

use crate::dominators::in_order;
use crate::{NodeId, Order, Tree};

/// For one place, more than that are too many.
const MAX: usize = 64;

/// The changes that can be the last ones, sorted. `None` if there are too many.
type Last = Option<Rc<[NodeId]>>;

/// See [`Order::last_changes`].
#[derive(Debug)]
pub struct LastChanges<'o> {
    order: &'o Order,
    /// Those for the time right after each point.
    after: Vec<Last>,
}

impl Order {
    /// Finds out for all code in here at once which of these changes can be the last one before
    /// it. A change makes all others before it unimportant. `None` if we do not know when one
    /// of them runs.
    pub fn last_changes(&self, changes: &HashSet<NodeId>) -> Option<LastChanges<'_>> {
        let known: HashSet<NodeId> = self.nodes.iter().flatten().copied().collect();
        if !changes.is_subset(&known) {
            return None;
        }
        let points = in_order(&self.next);
        let mut found = LastChanges {
            order: self,
            after: vec![Some(Rc::new([])); self.nodes.len()],
        };
        // The end of a loop leads back to its start, so once is not always enough.
        let mut has_changed = true;
        while has_changed {
            has_changed = false;
            for &point in &points {
                let node = self.nodes[point as usize];
                let new = match node.filter(|node| changes.contains(node)) {
                    Some(change) => Some(Rc::new([change]) as Rc<[NodeId]>),
                    None => found.before_points(&[point]),
                };
                let old = &mut found.after[point as usize];
                if *old != new {
                    *old = new;
                    has_changed = true;
                }
            }
        }
        Some(found)
    }
}

impl LastChanges<'_> {
    /// The changes that can be the last ones before this code is done. `None` if there are too
    /// many, or if the code is not in this function. Empty if it never runs.
    pub fn before(&self, tree: &Tree, node: NodeId) -> Option<Rc<[NodeId]>> {
        let (_, points) = self.order.piece(tree, node)?;
        let points: Vec<u32> = points.iter().map(|&(_, point)| point).collect();
        self.before_points(&points)
    }

    fn before_points(&self, points: &[u32]) -> Last {
        let from = points
            .iter()
            .flat_map(|&point| self.order.before.from(point));
        let mut from = from.map(|&point| &self.after[point as usize]);
        let Some(first) = from.next() else {
            return Some(Rc::new([]));
        };
        let mut all = first.clone()?;
        for more in from {
            let more = more.as_ref()?;
            if more.iter().any(|change| all.binary_search(change).is_err()) {
                let mut both = [&all[..], &more[..]].concat();
                both.sort_unstable();
                both.dedup();
                all = both.into();
            }
        }
        (all.len() <= MAX).then_some(all)
    }
}
