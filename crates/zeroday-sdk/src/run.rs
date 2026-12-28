use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};

/// How one rule is run, and what there is to say about it.
#[derive(Debug, Default)]
pub struct RuleRun {
    /// Ignore settings that can hide a bug.
    is_strict: bool,
    notes: Mutex<Notes>,
}

/// What a scan has to say about the dataflow of one rule.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notes {
    /// Settings that can hide a bug.
    pub settings: BTreeSet<String>,
    /// Settings for a function that nobody calls, and the function.
    pub unused: BTreeSet<(&'static str, &'static str)>,
    /// The path and line of each function that is too long to follow.
    pub too_long: BTreeSet<(String, usize)>,
}

impl RuleRun {
    /// Starts a run.
    pub fn new(is_strict: bool) -> Self {
        RuleRun {
            is_strict,
            ..RuleRun::default()
        }
    }

    /// Whether to ignore settings that can hide a bug.
    pub fn is_strict(&self) -> bool {
        self.is_strict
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
