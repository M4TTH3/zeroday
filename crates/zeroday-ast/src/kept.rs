//! Answers that are found once and used many times.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{PoisonError, RwLock};

/// What somebody asked before, with the answer. Several threads can use it. An answer must not
/// depend on who asks, because the next one gets the same.
#[derive(Debug)]
pub(crate) struct Kept<K, V>(RwLock<HashMap<K, V>>);

impl<K, V> Default for Kept<K, V> {
    fn default() -> Self {
        Kept(RwLock::default())
    }
}

impl<K: Eq + Hash, V: Clone> Kept<K, V> {
    /// The answer from before, or what `find` gives. Two threads can both look for it at the same
    /// time, and then find the same.
    pub fn get(&self, key: K, find: impl FnOnce() -> V) -> V {
        let known = self.0.read().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = known.get(&key) {
            return known.clone();
        }
        // `find` can ask for others.
        drop(known);
        let found = find();
        let mut known = self.0.write().unwrap_or_else(PoisonError::into_inner);
        known.insert(key, found.clone());
        found
    }
}
