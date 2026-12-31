use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::{Mutex, PoisonError, RwLock};

use zeroday_flow::Options;

use crate::Sources;

/// What one rule reads, how it is run, and what there is to say about it.
pub struct RuleRun<'a> {
    pub(crate) sources: &'a Sources<'a>,
    options: Options,
    notes: Mutex<Notes>,
    /// The names of the project that a question asked for, and which of them do not exist.
    names: RwLock<HashSet<String>>,
    unknown: Mutex<BTreeMap<String, &'static str>>,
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
    /// Settings with code that is no check, and where the first of it is.
    pub no_checks: BTreeSet<(String, String, String)>,
    /// Settings that make data safe with a `method`, and the path and line of the first call
    /// where that does not count, because it can be one of the project's own methods.
    pub not_trusted: BTreeMap<(String, String), (String, usize)>,
    /// The path and line of each function with too much in it.
    pub too_long: BTreeSet<(String, usize)>,
    /// Names that too many functions have to follow data into each of them.
    pub common_names: BTreeSet<String>,
    /// Names that too many functions have to find every call of them.
    pub missed_calls: BTreeSet<String>,
    /// Own macros that make functions or types, if the rule asked for those and a call of the
    /// macro does not say which name they get.
    pub unclear_macros: BTreeSet<String>,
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
    /// What [`Options::inner`] asks for, with the path and line of each function.
    pub inner: Vec<(String, usize, String)>,
}

impl<'a> RuleRun<'a> {
    /// Starts a run.
    pub fn new(sources: &'a Sources<'a>, options: Options) -> Self {
        RuleRun {
            sources,
            options,
            notes: Mutex::default(),
            names: RwLock::default(),
            unknown: Mutex::default(),
        }
    }

    /// Whether the rule also looks at tests.
    pub(crate) fn includes_tests(&self) -> bool {
        self.options.with_tests
    }

    /// How to follow data.
    pub fn options(&self) -> Options {
        self.options
    }

    /// Whether somebody asked for this name before. Rules ask for the same one very often.
    pub(crate) fn knows(&self, name: &str) -> bool {
        let names = self.names.read().unwrap_or_else(PoisonError::into_inner);
        if names.contains(name) {
            return true;
        }
        drop(names);
        let mut names = self.names.write().unwrap_or_else(PoisonError::into_inner);
        !names.insert(name.to_owned())
    }

    /// Notes that a question asked for a name that does not exist.
    pub(crate) fn note_unknown(&self, question: &'static str, name: &str) {
        let mut unknown = self.unknown.lock().unwrap_or_else(PoisonError::into_inner);
        unknown.insert(name.to_owned(), question);
    }

    /// Adds to the notes.
    pub fn note(&self, add: impl FnOnce(&mut Notes)) {
        // They are still fine after a crash.
        add(&mut self.notes.lock().unwrap_or_else(PoisonError::into_inner));
    }

    /// Notes that calls of functions with these names are missing.
    pub(crate) fn note_missed(&self, names: &[String]) {
        if !names.is_empty() {
            self.note(|notes| notes.missed_calls.extend(names.iter().cloned()));
        }
    }

    /// Notes that a rule asked for functions or types, and can miss some from macros.
    pub(crate) fn note_unclear_macros(&self) {
        let mut names = self.sources.project().unclear_macros().peekable();
        if names.peek().is_some() {
            let names = names.map(|name| format!("{name}!"));
            self.note(|notes| notes.unclear_macros.extend(names));
        }
    }

    /// Takes the notes out.
    pub fn take(&self) -> Notes {
        let notes = self.notes.lock();
        let mut notes = std::mem::take(&mut *notes.unwrap_or_else(PoisonError::into_inner));
        let unknown = self.unknown.lock();
        let unknown = std::mem::take(&mut *unknown.unwrap_or_else(PoisonError::into_inner));
        for (name, question) in unknown {
            // A rule can have a better name for it, such as one of its own settings.
            if !notes.unused.iter().any(|(_, value)| *value == name) {
                notes.unused.insert((question.to_owned(), name));
            }
        }
        notes
    }
}
