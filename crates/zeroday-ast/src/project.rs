//! All files of a project together.
//!
//! Some names can only be understood with the whole project in view, such as
//! `crate::db::query` when `db` has the line `pub use sqlx::query`.

use std::collections::{HashMap, HashSet};

use rayon::prelude::*;

use crate::calls::Calls;
use crate::modules::{self, NO_PACKAGE, Package};
use crate::names::Names;
use crate::{NodeId, Span, Tree, Unread, Why, exports};

/// The number of a file in its [`Project`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileId(u32);

impl FileId {
    pub(crate) fn new(index: usize) -> Self {
        FileId(index as u32)
    }

    /// Its place in the list of files.
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// One file.
#[derive(Debug)]
pub struct File {
    /// Relative to the project, with `/` between folders.
    pub path: String,
    /// Its code.
    pub tree: Tree,
    /// What the names in it refer to.
    pub names: Names,
    /// What could not be found or looked up in it.
    pub unread: Vec<Unread>,
    /// What `crate` means in it.
    root: String,
    /// Whether the whole file is only compiled for tests.
    is_test: bool,
}

impl File {
    /// Whether some code is only compiled for tests.
    pub fn is_test(&self, id: NodeId) -> bool {
        self.is_test_at(self.tree.node(id).span)
    }

    /// The same for a piece of the text.
    pub fn is_test_at(&self, span: Span) -> bool {
        self.is_test || self.tree.is_test_at(span)
    }
}

/// A place in the project.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Place {
    /// The file.
    pub file: FileId,
    /// The node in that file.
    pub node: NodeId,
}

/// Every file, with names looked up across all of them.
#[derive(Debug)]
pub struct Project {
    files: Vec<File>,
    paths: HashMap<String, FileId>,
    /// What `crate` can mean.
    roots: HashSet<String>,
    definitions: HashMap<String, Vec<Place>>,
    calls: Calls,
}

impl Project {
    /// Connects the files of a project.
    pub fn new(sources: Vec<(String, Tree)>, packages: Vec<Package>) -> Self {
        let found = modules::find(&sources, &packages);
        let no_others = HashMap::new();
        let mut files: Vec<File> = sources
            .into_par_iter()
            .zip(found.homes)
            .map(|((path, tree), home)| {
                let others = home
                    .package
                    .map_or(&no_others, |package| &packages[package].others);
                File {
                    names: Names::of(&tree, &home.module, &home.root, others),
                    is_test: home.is_test,
                    root: home.root,
                    unread: Vec::new(),
                    path,
                    tree,
                }
            })
            .collect();
        for (file, span) in found.missing {
            let why = Why::NotFound;
            files[file].unread.push(Unread { span, why });
        }
        let mut names: Vec<_> = files
            .iter_mut()
            .map(|file| (&file.tree, file.root.as_str(), &mut file.names))
            .collect();
        exports::follow(&mut names);

        let mut definitions: HashMap<String, Vec<Place>> = HashMap::new();
        for (index, file) in files.iter_mut().enumerate() {
            if file.names.too_many {
                file.unread.push(Unread {
                    span: file.tree.node(file.tree.root()).span,
                    why: Why::TooManyNames,
                });
            }
            for &node in file.names.definitions() {
                let place = Place {
                    file: FileId::new(index),
                    node,
                };
                for name in file.names.globals(node) {
                    definitions.entry(name.clone()).or_default().push(place);
                }
            }
        }
        let paths = files.iter().map(|file| file.path.clone());
        let mut project = Project {
            paths: paths.zip((0..).map(FileId::new)).collect(),
            roots: files.iter().map(|file| file.root.clone()).collect(),
            files,
            definitions,
            calls: Calls::default(),
        };
        project.calls = Calls::of(&project);
        project
    }

    /// The file with this path.
    pub fn find(&self, path: &str) -> Option<FileId> {
        self.paths.get(path).copied()
    }

    /// Every file, sorted the way they were given.
    pub fn files(&self) -> impl Iterator<Item = (FileId, &File)> {
        (0..).map(FileId::new).zip(&self.files)
    }

    /// One file.
    pub fn file(&self, id: FileId) -> &File {
        &self.files[id.index()]
    }

    /// Which function calls which.
    pub fn calls(&self) -> &Calls {
        &self.calls
    }

    /// Everything defined with this full name. There can be several, for
    /// example one for each operating system.
    pub fn defined(&self, full_name: &str) -> &[Place] {
        self.definitions.get(full_name).map_or(&[], Vec::as_slice)
    }

    /// Whether a full name ends with `wanted`, so `sqlx::query` is found by
    /// `query` and `sqlx::query`. A `wanted` that starts with `crate` has to
    /// match a whole name in one of the project's own packages.
    pub fn name_ends_with(&self, full_name: &str, wanted: &str) -> bool {
        match self.own_name(full_name, wanted) {
            Some((name, wanted)) => name == wanted,
            None => match full_name.strip_suffix(wanted) {
                Some(before) => before.is_empty() || before.ends_with("::"),
                None => false,
            },
        }
    }

    /// Whether a full name is `wanted` or something in it, so `stripe` finds
    /// `stripe::Charge`.
    pub fn name_starts_with(&self, full_name: &str, wanted: &str) -> bool {
        let (name, wanted) = self
            .own_name(full_name, wanted)
            .unwrap_or((full_name, wanted));
        match name.strip_prefix(wanted) {
            Some(after) => after.is_empty() || after.starts_with("::"),
            None => false,
        }
    }

    /// For a `wanted` such as `crate::db`, removes what `crate` stands for from
    /// both names.
    fn own_name<'a>(&self, full_name: &'a str, wanted: &'a str) -> Option<(&'a str, &'a str)> {
        let wanted = wanted.strip_prefix("crate::")?;
        let ends = full_name.match_indices("::").map(|(end, _)| end);
        // `my_app::bin::tool` is the longest one there is.
        let ends: Vec<usize> = ends.take(3).collect();
        let root = ends
            .iter()
            .rev()
            .find(|&&end| self.roots.contains(&full_name[..end]));
        let is_loose = |end: &&usize| &full_name[..**end] == NO_PACKAGE;
        let root = root.or(ends.first().filter(is_loose));
        Some((root.map_or("", |end| &full_name[end + 2..]), wanted))
    }
}
