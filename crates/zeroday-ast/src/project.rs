//! All files of a project together.
//!
//! Some names can only be understood with the whole project in view, such as
//! `crate::db::query` when `db` has the line `pub use sqlx::query`.

use std::collections::{HashMap, HashSet};

use rayon::prelude::*;

use crate::calls::Calls;
use crate::names::{Meaning, Module, Names};
use crate::{Kind, NodeId, Span, Tree};

/// The number of a file in its [`Project`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileId(u32);

impl FileId {
    pub(crate) fn new(index: usize) -> Self {
        FileId(index as u32)
    }

    pub(crate) fn index(self) -> usize {
        self.0 as usize
    }
}

/// A Rust package in the project.
#[derive(Clone, Debug, PartialEq)]
pub struct Package {
    /// The folder with its `Cargo.toml`. Empty for the top folder.
    pub folder: String,
    /// The name code uses for it, such as `my_app`.
    pub name: String,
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
    packages: Vec<Package>,
    definitions: HashMap<String, Vec<Place>>,
    calls: Calls,
}

impl Project {
    /// Connects the files of a project.
    pub fn new(sources: Vec<(String, Tree)>, packages: Vec<Package>) -> Self {
        let mut files: Vec<File> = sources
            .into_par_iter()
            .map(|(path, tree)| {
                let home = Home::of(&path, &packages);
                File {
                    names: Names::of(&tree, &home.module, &home.root),
                    is_test: home.is_test,
                    path,
                    tree,
                }
            })
            .collect();
        mark_test_files(&mut files, &packages);
        follow_exports(&mut files);

        let mut definitions: HashMap<String, Vec<Place>> = HashMap::new();
        for (index, file) in files.iter().enumerate() {
            for definition in file.names.definitions() {
                let place = Place {
                    file: FileId::new(index),
                    node: definition.node,
                };
                let places = definitions.entry(definition.name.clone()).or_default();
                places.push(place);
            }
        }
        let calls = Calls::of(&files, &definitions);
        Project {
            files,
            packages,
            definitions,
            calls,
        }
    }

    /// The file with this path.
    pub fn find(&self, path: &str) -> Option<&File> {
        self.files.iter().find(|file| file.path == path)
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

    /// For a `wanted` such as `crate::db`, removes the package from both names.
    fn own_name<'a>(&self, full_name: &'a str, wanted: &'a str) -> Option<(&'a str, &'a str)> {
        let wanted = wanted.strip_prefix("crate::")?;
        let (package, rest) = full_name.split_once("::").unwrap_or((full_name, ""));
        let is_own = package == NO_PACKAGE || self.packages.iter().any(|p| p.name == package);
        Some((if is_own { rest } else { "" }, wanted))
    }
}

/// The name of code that is in no package, such as a single file.
const NO_PACKAGE: &str = "crate";

/// Where a file belongs, going by its path.
#[derive(Debug, PartialEq)]
struct Home {
    /// The module it is, such as `my_app::handlers::user`.
    module: String,
    /// What `crate` means in it.
    root: String,
    is_test: bool,
}

impl Home {
    fn of(path: &str, packages: &[Package]) -> Self {
        let inside = |package: &&Package| {
            package.folder.is_empty() || starts_with_folder(path, &package.folder)
        };
        let package = packages
            .iter()
            .filter(inside)
            .max_by_key(|package| package.folder.len());
        let name = package.map_or(NO_PACKAGE, |package| &package.name);
        let folder = package.map_or("", |package| &package.folder);
        let path = path[folder.len()..].trim_start_matches('/');

        let mut parts: Vec<&str> = path.trim_end_matches(".rs").split('/').collect();
        let is_test = matches!(parts[0], "tests" | "benches" | "examples") && parts.len() > 1;
        // Each file in these folders is a program of its own.
        let own_programs = match parts[..] {
            _ if is_test => 2,
            ["src", "bin", _, ..] => 3,
            _ => 0,
        };
        let is_root = parts.len() == 2 && parts[0] == "src" && matches!(parts[1], "lib" | "main");
        if is_root
            || matches!(parts.last(), Some(&"mod"))
            || own_programs > 0 && parts.ends_with(&["main"])
        {
            parts.pop();
        }
        let root = parts[..parts.len().min(own_programs)].to_vec();
        let join = |parts: &[&str]| {
            let parts = parts.iter().filter(|part| **part != "src");
            let all: Vec<&str> = std::iter::once(name).chain(parts.copied()).collect();
            all.join("::")
        };
        Home {
            module: join(&parts),
            root: join(&root),
            is_test,
        }
    }
}

fn starts_with_folder(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// `#[cfg(test)] mod helpers;` makes all of `helpers.rs` test code.
fn mark_test_files(files: &mut [File], packages: &[Package]) {
    let mut test_modules = Vec::new();
    for file in files.iter() {
        let home = Home::of(&file.path, packages);
        for id in file.tree.nodes() {
            if let Kind::Module { name, items: None } = file.tree.kind(id)
                && file.tree.is_test(id)
            {
                test_modules.push(format!("{}::{}", home.module, file.tree.text(*name)));
            }
        }
    }
    for file in files {
        let module = Home::of(&file.path, packages).module;
        file.is_test |= test_modules
            .iter()
            .any(|test| module == *test || module.starts_with(&format!("{test}::")));
    }
}

/// Replaces names of things that a module only passes on.
fn follow_exports(files: &mut [File]) {
    let mut modules: HashMap<String, Module> = HashMap::new();
    for file in files.iter_mut() {
        for (path, module) in std::mem::take(&mut file.names.modules) {
            let all = modules.entry(path).or_default();
            all.items.extend(module.items);
            all.imports.extend(module.imports);
            all.stars.extend(module.stars);
        }
    }
    files.par_iter_mut().for_each(|file| {
        for meaning in file.names.meanings.values_mut() {
            if let Meaning::Global(names) = meaning
                && !(names.len() == 1 && split_at_module(&names[0], &modules).is_none())
            {
                *names = real_names(names, &modules);
            }
        }
    });
}

fn real_names(names: &[String], modules: &HashMap<String, Module>) -> Vec<String> {
    // Enough for real code, and it stops modules that import each other.
    const MAX_NAMES: usize = 32;
    let mut todo: Vec<String> = names.iter().rev().cloned().collect();
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    while let Some(name) = todo.pop() {
        if seen.len() == MAX_NAMES || !seen.insert(name.clone()) {
            continue;
        }
        let Some((module, item, rest)) = split_at_module(&name, modules) else {
            found.push(name);
            continue;
        };
        if module.items.contains(item) {
            found.push(name);
        } else if let Some(target) = module.imports.get(item) {
            todo.push(format!("{target}{rest}"));
        } else if !module.stars.is_empty() {
            let stars = module.stars.iter().rev();
            todo.extend(stars.map(|star| format!("{star}::{item}{rest}")));
        }
        // Otherwise the module does not have it.
    }
    match found.is_empty() {
        true => names.first().cloned().into_iter().collect(),
        false => found,
    }
}

/// Splits `app::db::query::x` into the module `app::db`, `query` and `::x`.
fn split_at_module<'a>(
    name: &'a str,
    modules: &'a HashMap<String, Module>,
) -> Option<(&'a Module, &'a str, &'a str)> {
    let ends = name.match_indices("::").map(|(at, _)| at);
    for end in ends.collect::<Vec<_>>().into_iter().rev() {
        if let Some(module) = modules.get(&name[..end]) {
            let rest = &name[end + 2..];
            let item_end = rest.find("::").unwrap_or(rest.len());
            return Some((module, &rest[..item_end], &rest[item_end..]));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_says_which_module_a_file_is() {
        let packages = [
            Package {
                folder: String::new(),
                name: "app".into(),
            },
            Package {
                folder: "crates/db".into(),
                name: "db".into(),
            },
        ];
        for (path, module, root, is_test) in [
            ("src/lib.rs", "app", "app", false),
            ("src/main.rs", "app", "app", false),
            ("src/a/b.rs", "app::a::b", "app", false),
            ("src/a/mod.rs", "app::a", "app", false),
            ("src/tests/a.rs", "app::tests::a", "app", false),
            ("src/bin/tool.rs", "app::bin::tool", "app::bin::tool", false),
            ("tests/web.rs", "app::tests::web", "app::tests::web", true),
            (
                "tests/web/main.rs",
                "app::tests::web",
                "app::tests::web",
                true,
            ),
            ("build.rs", "app::build", "app", false),
            ("crates/db/src/pool.rs", "db::pool", "db", false),
            (
                "crates/dbx/src/lib.rs",
                "app::crates::dbx::lib",
                "app",
                false,
            ),
        ] {
            let expected = Home {
                module: module.into(),
                root: root.into(),
                is_test,
            };
            assert_eq!(Home::of(path, &packages), expected, "{path}");
        }
        assert_eq!(Home::of("src/a.rs", &[]).module, "crate::a");
    }
}
