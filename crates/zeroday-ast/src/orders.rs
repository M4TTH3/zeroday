//! Remembers in which order the code of a function runs.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use crate::{Order, Place, Project};

/// About 40 MB. Most questions are about one function after another, so old ones are not needed.
const MAX_POINTS: usize = 1_000_000;

/// The orders that somebody needed not long ago.
#[derive(Debug, Default)]
pub(crate) struct Orders(Mutex<Halves<Order>>);

/// If `new` is full, it takes the place of `old`. So what somebody still uses is never thrown
/// away, also if it is larger than the limit. Each one has its number of points with it.
#[derive(Debug)]
struct Halves<T> {
    new: HashMap<Place, (Arc<T>, usize)>,
    old: HashMap<Place, (Arc<T>, usize)>,
    /// How many points all in `new` have.
    size: usize,
}

// With `derive`, `T` would need a default too.
impl<T> Default for Halves<T> {
    fn default() -> Self {
        Halves {
            new: HashMap::new(),
            old: HashMap::new(),
            size: 0,
        }
    }
}

impl Orders {
    pub(crate) fn get(&self, project: &Project, root: Place) -> Arc<Order> {
        let lock = || self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let known = lock().find(root);
        known.unwrap_or_else(|| {
            // Without the lock, so that others can go on. Two threads can read the same function
            // at once, but both get the same.
            let order = Arc::new(Order::of(project, root));
            lock().add(root, Arc::clone(&order), order.len());
            order
        })
    }
}

impl<T> Halves<T> {
    fn find(&mut self, root: Place) -> Option<Arc<T>> {
        if let Some((order, _)) = self.new.get(&root) {
            return Some(Arc::clone(order));
        }
        let (order, size) = self.old.remove(&root)?;
        self.add(root, Arc::clone(&order), size);
        Some(order)
    }

    fn add(&mut self, root: Place, order: Arc<T>, size: usize) {
        self.size += size;
        self.new.insert(root, (order, size));
        if self.size > MAX_POINTS / 2 {
            self.old = std::mem::take(&mut self.new);
            self.size = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FileId, Kind, Span, TreeBuilder};

    #[test]
    fn what_somebody_still_uses_stays() {
        let mut tree = TreeBuilder::default();
        let node = tree.add(Kind::File { items: Vec::new() }, Span::default());
        let place = |number| Place {
            file: FileId::new(number),
            node,
        };
        let mut all = Halves::default();
        let small = MAX_POINTS / 10;
        for number in 0..100 {
            all.add(place(number), Arc::new(number), small);
            assert_eq!(all.find(place(0)).as_deref(), Some(&0), "{number}");
            assert_eq!(all.find(place(number)).as_deref(), Some(&number));
            let kept = all.new.values().chain(all.old.values());
            let kept: usize = kept.map(|&(_, size)| size).sum();
            assert!(kept <= MAX_POINTS + 2 * small, "{kept}");
        }
        assert_eq!(all.find(place(1)), None);
        // One that is larger than the limit is not read again for each question.
        all.add(place(1), Arc::new(1), 3 * MAX_POINTS);
        for _ in 0..3 {
            assert_eq!(all.find(place(1)).as_deref(), Some(&1));
        }
    }
}
