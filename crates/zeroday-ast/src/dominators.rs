//! Which points every way to another point goes through.

use crate::order::{Arrows, START};

/// For each point of an [`crate::Order`], the last one before it that no way to it can avoid. With
/// that one's own last one, and so on, these are all of them.
#[derive(Debug)]
pub(crate) struct Dominators {
    /// `None` for the start, and for code that never runs.
    last: Vec<Option<u32>>,
    /// Each comes after all that lead to it, but for the ways back in a loop.
    rank: Vec<u32>,
}

impl Dominators {
    pub(crate) fn of(next: &Arrows, before: &Arrows) -> Self {
        let order = in_order(next);
        let mut all = Dominators {
            last: vec![None; next.len()],
            rank: vec![u32::MAX; next.len()],
        };
        for (rank, &point) in (0..).zip(&order) {
            all.rank[point as usize] = rank;
        }
        // The end of a loop leads back to its start, so once is not always enough.
        let mut has_changed = true;
        while has_changed {
            has_changed = false;
            for &point in order.iter().skip(1) {
                // The last ones are close to each other. With the first one first, thousands of
                // `break` in a loop would each go back all the way.
                let known = before.from(point).iter().rev().copied();
                let known = known.filter(|&from| from == START || all.last_before(from).is_some());
                let last = known.reduce(|a, b| all.last_common(a, b));
                if all.last_before(point) != last {
                    all.last[point as usize] = last;
                    has_changed = true;
                }
            }
        }
        all
    }

    /// All points that no way to one of these can avoid, from the last to the first. If there is
    /// only one, it is in there too. Empty for the start, and if none of them is ever reached.
    pub(crate) fn before_all(
        &self,
        points: impl Iterator<Item = u32>,
    ) -> impl Iterator<Item = u32> {
        let reached = points.filter(|&point| self.last_before(point).is_some());
        let last = reached.reduce(|a, b| self.last_common(a, b));
        std::iter::successors(last, |&point| self.last_before(point))
    }

    fn last_before(&self, point: u32) -> Option<u32> {
        self.last[point as usize]
    }

    /// Goes back to where the ways to two points were still the same.
    fn last_common(&self, mut a: u32, mut b: u32) -> u32 {
        while a != b {
            let later = match self.rank[a as usize] > self.rank[b as usize] {
                true => &mut a,
                false => &mut b,
            };
            *later = self.last_before(*later).unwrap_or(START);
        }
        a
    }
}

/// Every point that can be reached. Each comes after all that lead to it, but for the ways back in
/// a loop.
pub(crate) fn in_order(next: &Arrows) -> Vec<u32> {
    let mut seen = vec![false; next.len()];
    seen[START as usize] = true;
    let mut done = Vec::new();
    // Each point with the number of the next way to take from it.
    let mut todo = vec![(START, 0)];
    while let Some((point, way)) = todo.last_mut() {
        match next.from(*point).get(*way) {
            Some(&to) => {
                *way += 1;
                if !std::mem::replace(&mut seen[to as usize], true) {
                    todo.push((to, 0));
                }
            }
            None => {
                done.push(*point);
                todo.pop();
            }
        }
    }
    done.reverse();
    done
}
