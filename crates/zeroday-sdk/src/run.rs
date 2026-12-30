use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};

use zeroday_flow::Options;

/// How one rule is run, and what there is to say about it.
#[derive(Debug, Default)]
pub struct RuleRun {
    options: Options,
    notes: Mutex<Notes>,
}

/// What a scan has to say about one rule.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notes {
    /// Settings that can hide a bug.
    pub settings: BTreeSet<String>,
    /// Settings with a value that matches nothing in the project, and the value.
    pub unused: BTreeSet<(String, String)>,
    /// Settings that make data safe, with a name that one of the project's own functions
    /// has too. That one is not trusted without its full name.
    pub short_names: BTreeSet<(String, String)>,
    /// The path and line of each function with too much in it.
    pub too_long: BTreeSet<(String, usize)>,
    /// Names that too many functions have to follow data into each of them.
    pub common_names: BTreeSet<String>,
    /// Names that too many functions have to find every call of them.
    pub missed_calls: BTreeSet<String>,
    /// Whether there were too many routes to keep all of them.
    pub is_cut: bool,
    /// How many ways between two places it did not get, because there are thousands.
    pub ways_left_out: usize,
    /// Whether it follows data.
    pub follows_data: bool,
    /// Whether it does not, but somebody changed how.
    pub has_unused_taint: bool,
    /// Whether it looks for text, and so at more than the Rust files.
    pub reads_text: bool,
    /// How many files its settings leave out.
    pub files_left_out: usize,
    /// Whether its settings leave out every file it could look at.
    pub covers_nothing: bool,
}

impl RuleRun {
    /// Starts a run.
    pub fn new(options: Options) -> Self {
        RuleRun {
            options,
            ..RuleRun::default()
        }
    }

    /// How to follow data.
    pub fn options(&self) -> Options {
        self.options
    }

    /// Adds to the notes.
    pub fn note(&self, add: impl FnOnce(&mut Notes)) {
        // They are still fine after a crash.
        add(&mut self.notes.lock().unwrap_or_else(PoisonError::into_inner));
    }

    /// Takes the notes out.
    pub fn take(&self) -> Notes {
        let notes = self.notes.lock();
        std::mem::take(&mut notes.unwrap_or_else(PoisonError::into_inner))
    }
}
