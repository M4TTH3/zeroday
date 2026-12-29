//! Answers of a program that knows every type, for calls where nobody wrote it down.

use std::collections::{HashMap, HashSet};

/// Where a name is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NameAt {
    /// The number of the file in the list that [`Project::new`] gets.
    ///
    /// [`Project::new`]: crate::Project::new
    pub file: usize,
    /// Its first byte there.
    pub byte: u32,
}

/// Which function each method call runs. We find most of them ourselves, and only
/// look here if we cannot.
#[derive(Debug, Default)]
pub struct KnownMethods {
    calls: HashMap<NameAt, Vec<NameAt>>,
    seen: HashSet<NameAt>,
}

impl KnownMethods {
    /// Adds a use of a method, and where the project defines it. That is empty for a
    /// method of a library. If a use is added twice, it can be any of them.
    pub fn add(&mut self, used: NameAt, defined: &[NameAt]) {
        let all = self.calls.entry(used).or_default();
        all.extend_from_slice(defined);
        all.sort_unstable();
        all.dedup();
    }

    /// Adds the name in a definition that the other program has seen, such as `run` in
    /// `fn run() {}`. A `#[cfg]` can hide others from it, and those can give a value
    /// another type. Then we don't believe what it says about a method of that name.
    pub fn saw(&mut self, name: NameAt) {
        self.seen.insert(name);
    }

    /// How many uses there are.
    pub fn len(&self) -> usize {
        self.calls.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.calls.is_empty()
    }

    pub(crate) fn has_seen(&self, name: &NameAt) -> bool {
        self.seen.contains(name)
    }

    pub(crate) fn into_iter(self) -> impl Iterator<Item = (NameAt, Vec<NameAt>)> {
        self.calls.into_iter()
    }
}
