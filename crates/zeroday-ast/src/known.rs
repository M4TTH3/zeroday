//! Answers of a program that knows every type, for calls where nobody wrote it down.

use std::collections::HashMap;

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

/// Which functions the methods in the code are. We find most of them ourselves, and only
/// look here if we cannot.
#[derive(Debug, Default)]
pub struct KnownMethods(HashMap<NameAt, Vec<NameAt>>);

impl KnownMethods {
    /// Adds a use of a method, and where the project defines it. That is empty for a
    /// method of a library. With `#[cfg]` there can be several.
    pub fn add(&mut self, used: NameAt, defined: Vec<NameAt>) {
        self.0.insert(used, defined);
    }

    /// How many uses there are.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn into_iter(self) -> impl Iterator<Item = (NameAt, Vec<NameAt>)> {
        self.0.into_iter()
    }
}
