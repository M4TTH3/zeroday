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
    /// A number for each point, and the first one after those of all points behind it.
    behind: Vec<(u32, u32)>,
}

impl Dominators {
    pub(crate) fn of(next: &Arrows, before: &Arrows) -> Self {
        let order = in_order(next);
        let mut all = Dominators {
            last: vec![None; next.len()],
            rank: vec![u32::MAX; next.len()],
            behind: vec![(0, 0); next.len()],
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
        all.count_behind(&order);
        all
    }

    /// Gives a number to each point, so that those behind it have the next ones.
    fn count_behind(&mut self, order: &[u32]) {
        let mut sizes = vec![1; self.last.len()];
        for &point in order.iter().rev() {
            if let Some(last) = self.last_before(point) {
                sizes[last as usize] += sizes[point as usize];
            }
        }
        // The next free number behind each point.
        let mut free = vec![1; self.last.len()];
        for &point in order {
            let first = match self.last_before(point) {
                Some(last) => {
                    let free = &mut free[last as usize];
                    std::mem::replace(free, *free + sizes[point as usize])
                }
                None => 0,
            };
            free[point as usize] = first + 1;
            self.behind[point as usize] = (first, first + sizes[point as usize]);
        }
    }

    /// The numbers of all points that no way gets to without this one, which has the first of them.
    /// `None` if it is never reached.
    pub(crate) fn behind(&self, point: u32) -> Option<(u32, u32)> {
        let is_reached = point == START || self.last_before(point).is_some();
        is_reached.then(|| self.behind[point as usize])
    }

    /// All points that no way to one of these can avoid, from the last to the first. If there is
    /// only one, it is in there too. Empty for the start, and if none of them is ever reached.
    pub(crate) fn before_all(
        &self,
        points: impl Iterator<Item = u32>,
    ) -> impl Iterator<Item = u32> {
        let last = self.last_of(points).filter(|&point| point != START);
        std::iter::successors(last, |&point| self.last_before(point))
    }

    /// The last point that no way to one of these can avoid. If there is only one, that is it.
    pub(crate) fn last_of(&self, points: impl Iterator<Item = u32>) -> Option<u32> {
        let reached = points.filter(|&point| self.behind(point).is_some());
        reached.reduce(|a, b| self.last_common(a, b))
    }

    pub(crate) fn last_before(&self, point: u32) -> Option<u32> {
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
