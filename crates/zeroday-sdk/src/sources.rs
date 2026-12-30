use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use zeroday_ast::{FileId, Kind, Leads, NodeId, Order, Place, Project};
use zeroday_flow::Endpoint;

use crate::maximums::FoundMaximum;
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
    /// In which order the code of a function runs. Rules ask this for one call after another.
    orders: Mutex<Orders>,
    /// The endpoints of web servers, found the first time somebody asks.
    endpoints: OnceLock<Vec<Endpoint>>,
    /// The numbers that have a maximum, found the first time somebody asks.
    maximums: OnceLock<Vec<FoundMaximum>>,
}

/// The orders that somebody needed not long ago.
#[derive(Default)]
struct Orders {
    all: HashMap<Place, Arc<OnceLock<Arc<Order>>>>,
    /// How many points all of them have.
    size: usize,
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
            orders: Mutex::default(),
            endpoints: OnceLock::new(),
            maximums: OnceLock::new(),
        }
    }

    /// Every endpoint of a web server.
    pub(crate) fn endpoints(&self) -> &[Endpoint] {
        let find = || zeroday_flow::find_endpoints(self.project);
        self.endpoints.get_or_init(find)
    }

    /// Every number with a maximum. `find` looks for them the first time.
    pub(crate) fn maximums(&self, find: impl FnOnce() -> Vec<FoundMaximum>) -> &[FoundMaximum] {
        self.maximums.get_or_init(find)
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
        let mut all = self.always.lock().unwrap_or_else(PoisonError::into_inner);
        let places = Arc::clone(all.entry(name.to_owned()).or_default());
        drop(all);
        places.get_or_init(find);
        places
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

    /// In which order the code of a function, closure or `async` block runs.
    pub(crate) fn order_of(&self, root: Place) -> Arc<Order> {
        /// About 40 MB. A rule asks for one function after another, so old ones are not needed.
        const MAX_POINTS: usize = 1_000_000;

        let lock = || self.orders.lock().unwrap_or_else(PoisonError::into_inner);
        let place = Arc::clone(lock().all.entry(root).or_default());
        let mut size = 0;
        let order = place.get_or_init(|| {
            let order = Order::of(self.project, root);
            size = order.len();
            Arc::new(order)
        });
        if size > 0 {
            let mut orders = lock();
            orders.size += size;
            if orders.size > MAX_POINTS {
                *orders = Orders::default();
            }
        }
        Arc::clone(order)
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
