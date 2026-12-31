use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::ops::Range;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use zeroday_ast::{FileId, Kind, Leads, NodeId, Place, Project};
use zeroday_flow::Endpoint;

use crate::allowed::{Helpers, Wanted};
use crate::comparison::ChangesIn;
use crate::maximums::FoundNumber;
use crate::{Texts, secrets};

/// Everything a scan reads.
pub struct Sources<'a> {
    project: &'a Project,
    texts: &'a dyn Texts,
    /// The secrets in each Rust file, found the first time somebody asks.
    secrets: Vec<OnceLock<Vec<Range<usize>>>>,
    /// What each Rust file defines, found the first time somebody asks.
    defined: Vec<OnceLock<Defined>>,
    /// Which functions lead to a name, and whether through test code too. Rules ask this
    /// for one function after another.
    leads: Mutex<HashMap<(String, bool), SharedLeads>>,
    /// The functions that always call something with a name.
    always: Mutex<HashMap<String, SharedPlaces>>,
    /// The functions that go by what a check with a name says, or by whether it had an error.
    helpers: Mutex<HashMap<(String, Wanted), SharedHelpers>>,
    /// What each function changes.
    changes: Mutex<HashMap<Place, SharedChanges>>,
    /// The endpoints of web servers, found the first time somebody asks.
    endpoints: OnceLock<Vec<Endpoint>>,
    /// The numbers that have a maximum or minimum, found the first time somebody asks.
    known_numbers: OnceLock<Vec<FoundNumber>>,
}

/// The functions and types in a file, from top to bottom.
#[derive(Default)]
pub(crate) struct Defined {
    pub functions: Vec<NodeId>,
    pub types: Vec<NodeId>,
}

/// Every thread that asks gets the same ones.
type SharedLeads = Arc<OnceLock<Leads>>;
type SharedPlaces = Arc<OnceLock<HashSet<Place>>>;
type SharedHelpers = Arc<OnceLock<Helpers>>;
type SharedChanges = Arc<OnceLock<ChangesIn>>;

/// What is known for a name or a function. Others can look up another one while `find` works.
fn find_once<K: Eq + Hash, T>(
    all: &Mutex<HashMap<K, Arc<OnceLock<T>>>>,
    key: K,
    find: impl FnOnce() -> T,
) -> Arc<OnceLock<T>> {
    let mut all = all.lock().unwrap_or_else(PoisonError::into_inner);
    let one = Arc::clone(all.entry(key).or_default());
    drop(all);
    one.get_or_init(find);
    one
}

/// A file and the secrets in it.
pub struct Opened<'a> {
    /// The whole file.
    pub text: Cow<'a, str>,
    /// Where its secrets are, from top to bottom.
    pub secrets: Cow<'a, [Range<usize>]>,
}

impl<'a> Sources<'a> {
    /// Prepares the files of a project.
    pub fn new(project: &'a Project, texts: &'a dyn Texts) -> Self {
        Sources {
            project,
            texts,
            secrets: project.files().map(|_| OnceLock::new()).collect(),
            defined: project.files().map(|_| OnceLock::new()).collect(),
            leads: Mutex::default(),
            always: Mutex::default(),
            helpers: Mutex::default(),
            changes: Mutex::default(),
            endpoints: OnceLock::new(),
            known_numbers: OnceLock::new(),
        }
    }

    /// Every endpoint of a web server.
    pub(crate) fn endpoints(&self) -> &[Endpoint] {
        let find = || zeroday_flow::find_endpoints(self.project);
        self.endpoints.get_or_init(find)
    }

    /// Every number with a maximum or minimum. `find` looks for them the first time.
    pub(crate) fn known_numbers(&self, find: impl FnOnce() -> Vec<FoundNumber>) -> &[FoundNumber] {
        self.known_numbers.get_or_init(find)
    }

    /// Which functions lead to something with this name. `find` works it out the
    /// first time.
    pub(crate) fn leads_to(
        &self,
        name: &str,
        with_tests: bool,
        find: impl FnOnce() -> Leads,
    ) -> SharedLeads {
        let mut all = self.leads.lock().unwrap_or_else(PoisonError::into_inner);
        let leads = Arc::clone(all.entry((name.to_owned(), with_tests)).or_default());
        drop(all);
        leads.get_or_init(find);
        leads
    }

    /// The functions that always call something with this name. `find` works it out the first
    /// time.
    pub(crate) fn always_calling(
        &self,
        name: &str,
        find: impl FnOnce() -> HashSet<Place>,
    ) -> SharedPlaces {
        find_once(&self.always, name.to_owned(), find)
    }

    /// The functions that go by what a check with this name says. `find` works it out the first
    /// time.
    pub(crate) fn helpers_for(
        &self,
        name: &str,
        wanted: Wanted,
        find: impl FnOnce() -> Helpers,
    ) -> SharedHelpers {
        find_once(&self.helpers, (name.to_owned(), wanted), find)
    }

    /// Everything that a function changes. `find` works it out the first time.
    pub(crate) fn changes_in(
        &self,
        function: Place,
        find: impl FnOnce() -> ChangesIn,
    ) -> SharedChanges {
        find_once(&self.changes, function, find)
    }

    /// The functions and types in a file. Rules can ask this for one function after another.
    pub(crate) fn defined_in(&self, file: FileId) -> &Defined {
        self.defined[file.index()].get_or_init(|| {
            let tree = &self.project.file(file).tree;
            let mut defined = Defined::default();
            for node in tree.nodes() {
                match tree.kind(node) {
                    Kind::Function { .. } => defined.functions.push(node),
                    Kind::TypeDef { .. } | Kind::Interface { .. } => defined.types.push(node),
                    _ => {}
                }
            }
            defined
        })
    }

    /// The Rust files.
    pub fn project(&self) -> &'a Project {
        self.project
    }

    /// Every file as plain text.
    pub fn texts(&self) -> &'a dyn Texts {
        self.texts
    }

    /// Where the secrets in a Rust file are.
    pub fn secrets(&self, file: FileId) -> &[Range<usize>] {
        let tree = &self.project.file(file).tree;
        self.secrets[file.index()].get_or_init(|| secrets::find_in_code(tree))
    }

    /// Opens any file. This is slow for files that are not Rust.
    pub fn open(&self, path: &str) -> Option<Opened<'_>> {
        if let Some(file) = self.project.find(path) {
            return Some(Opened {
                text: self.project.file(file).tree.source().into(),
                secrets: self.secrets(file).into(),
            });
        }
        let text = self.texts.read(path)?;
        let secrets = secrets::find(&text);
        Some(Opened {
            text: text.into(),
            secrets: secrets.into(),
        })
    }
}

impl Opened<'_> {
    /// Hides every secret of this file in a text about it.
    pub fn hide_in(&self, text: &str) -> String {
        let mut secrets: Vec<&str> = self.secrets.iter().map(|s| &self.text[s.clone()]).collect();
        // A long one first, because it can have a short one in it.
        secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
        secrets.dedup();
        let hide = |text: String, secret: &str| match text.contains(secret) {
            true => text.replace(secret, &secrets::describe(secret)),
            false => text,
        };
        secrets.into_iter().fold(text.to_owned(), hide)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_in_another_secret_is_hidden() {
        let text = "abcdef abc";
        let file = Opened {
            text: text.into(),
            secrets: vec![0..6, 7..10].into(),
        };
        assert_eq!(
            file.hide_in("abcdef and abc"),
            "<hidden, 6 letters> and <hidden, 3 letters>"
        );
    }
}
