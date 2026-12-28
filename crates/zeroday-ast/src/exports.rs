//! Follows names from file to file.
//!
//! With `pub use sqlx::query` in `db.rs`, the name `my_app::db::query` becomes
//! `sqlx::query`.

use std::collections::{HashMap, HashSet};

use rayon::prelude::*;

use crate::names::{MAX_LENGTH, MAX_NAMES, Meaning, Module, Names, Space, join};
use crate::{Kind, NodeId, Tree};

/// Replaces names of things that a module only passes on. Each file comes with
/// the module that `crate` means in it.
pub fn follow(files: &mut [(&Tree, &str, &mut Names)]) {
    let mut modules: HashMap<String, Module> = HashMap::new();
    for (_, _, names) in files.iter_mut() {
        for (path, module) in std::mem::take(&mut names.modules) {
            modules.entry(path).or_default().add(module);
        }
    }
    files.par_iter_mut().for_each(|(tree, root, names)| {
        let crates = modules.get(*root).map(|module| &module.crates);
        let mut too_many = names.too_many;
        // The same names come up again and again in a file.
        let mut done: HashMap<(Vec<String>, Space), Vec<String>> = HashMap::new();
        for (&id, meaning) in &mut names.meanings {
            let Meaning::Global(full) = meaning else {
                continue;
            };
            let can_change = full.iter().any(|name| needs_work(name, &modules, crates));
            if !can_change || is_named_by_its_place(tree, id) {
                continue;
            }
            let key = (std::mem::take(full), space_of(tree, id));
            if let Some(known) = done.get(&key) {
                full.clone_from(known);
                continue;
            }
            let mut search = Search {
                modules: &modules,
                crates,
                open: HashSet::new(),
                steps: 0,
                too_many: false,
            };
            *full = search.all(&key.0, key.1);
            too_many |= search.too_many;
            done.insert(key, full.clone());
        }
        names.too_many = too_many;
    });
}

/// Whether a name can change. Most cannot, and this is quick.
fn needs_work(
    name: &str,
    modules: &HashMap<String, Module>,
    crates: Option<&HashMap<String, String>>,
) -> bool {
    let first = name.split("::").next().unwrap_or(name);
    name.contains(STAR)
        || crates.is_some_and(|crates| crates.contains_key(first))
        || split_at_module(name, modules).is_some()
}

/// Whether this is a definition. Only the methods of a type can be in another
/// module than the type.
fn is_named_by_its_place(tree: &Tree, id: NodeId) -> bool {
    match tree.kind(id) {
        Kind::Function { .. } => {
            let parent = tree.node(id).parent.map(|parent| tree.kind(parent));
            !matches!(parent, Some(Kind::Impl { .. }))
        }
        Kind::TypeDef { .. }
        | Kind::TypeAlias { .. }
        | Kind::Interface { .. }
        | Kind::Global { .. } => true,
        _ => false,
    }
}

/// What stands for the `*` in a name that may come from `use a::*`.
const STAR: &str = "::*::";

/// What kind of thing the name of a node is.
fn space_of(tree: &Tree, id: NodeId) -> Space {
    match tree.kind(id) {
        Kind::NamedType { .. } => Space::Type,
        Kind::Import { .. } => Space::Any,
        Kind::Path { .. } => {
            let parent = tree.node(id).parent.map(|parent| tree.kind(parent));
            match parent {
                Some(Kind::Macro { path, .. } | Kind::Attribute { path, .. }) if *path == id => {
                    Space::Macro
                }
                _ => Space::Value,
            }
        }
        _ => Space::Value,
    }
}

/// The names that were found.
#[derive(Default)]
struct Found {
    /// These are right.
    sure: Vec<String>,
    /// These may be right. They come from a `use a::*` of another package.
    maybe: Vec<String>,
}

impl Found {
    fn add(&mut self, other: Found) {
        self.sure.extend(other.sure);
        self.maybe.extend(other.maybe);
    }

    fn is_empty(&self) -> bool {
        self.sure.is_empty() && self.maybe.is_empty()
    }
}

/// The search for one name.
struct Search<'a> {
    modules: &'a HashMap<String, Module>,
    crates: Option<&'a HashMap<String, String>>,
    /// The names we are in the middle of. Modules can import each other.
    open: HashSet<(String, Space)>,
    steps: usize,
    too_many: bool,
}

impl Search<'_> {
    /// Follows all names something can have. What we are sure about wins.
    fn all(&mut self, names: &[String], space: Space) -> Vec<String> {
        let mut found = self.names(names, space);
        let mut all = found.sure;
        all.append(&mut found.maybe);
        let mut seen = HashSet::new();
        all.retain(|name| seen.insert(name.clone()));
        let count = all.len();
        all.retain(|name| name.len() < MAX_LENGTH);
        self.too_many |= all.len() < count || count > MAX_NAMES;
        all.truncate(MAX_NAMES);
        all
    }

    fn names(&mut self, names: &[String], space: Space) -> Found {
        let mut guessed = Found::default();
        for (star, rest) in names.iter().filter_map(|name| name.split_once(STAR)) {
            guessed.add(self.through_star(star, rest, space));
        }
        if !guessed.sure.is_empty() {
            return guessed;
        }
        let mut found = Found::default();
        for name in names.iter().filter(|name| !name.contains(STAR)) {
            let mut one = self.name(name, space);
            if one.is_empty() {
                // A macro may have made it, or it is in code that is not here.
                one.sure.push(name.clone());
            }
            found.add(one);
        }
        found.add(guessed);
        found
    }

    /// Follows one name. Gives nothing if its module does not have it.
    fn name(&mut self, name: &str, space: Space) -> Found {
        const MAX_DEPTH: usize = 64;
        const MAX_STEPS: usize = 2_000;

        self.steps += 1;
        if self.open.len() == MAX_DEPTH || self.steps > MAX_STEPS {
            self.too_many = true;
            return Found::default();
        }
        let key = (name.to_owned(), space);
        if !self.open.insert(key.clone()) {
            return Found::default();
        }
        let found = self.name_in_module(name, space);
        self.open.remove(&key);
        found
    }

    fn name_in_module(&mut self, name: &str, space: Space) -> Found {
        let modules = self.modules;
        let sure = |name: String| Found {
            sure: vec![name],
            maybe: Vec::new(),
        };
        let Some((module, item, rest)) = split_at_module(name, modules) else {
            let (first, after) = name.split_once("::").unwrap_or((name, ""));
            let renamed = self.crates.and_then(|crates| crates.get(first));
            return sure(match renamed {
                Some(own) if !after.is_empty() => join(own, &[after]),
                _ => name.to_owned(),
            });
        };
        let with_rest = |targets: &[String]| -> Vec<String> {
            targets
                .iter()
                .map(|target| format!("{target}{rest}"))
                .collect()
        };
        let space = if rest.is_empty() { space } else { Space::Type };
        if module.has(item, space) {
            return match module.aliases.get(item) {
                Some(targets) if !rest.is_empty() => self.names(&with_rest(targets), space),
                _ => sure(name.to_owned()),
            };
        }
        if let Some(targets) = module.imports.get(item) {
            return self.names(&with_rest(targets), space);
        }
        let mut found = Found::default();
        for star in &module.stars {
            found.add(self.through_star(star, &format!("{item}{rest}"), space));
        }
        if !found.sure.is_empty() {
            found.maybe.clear();
        }
        found
    }

    /// Follows `rest` if it comes from `use star::*`.
    fn through_star(&mut self, star: &str, rest: &str, space: Space) -> Found {
        if self.modules.contains_key(star) {
            return self.name(&join(star, &[rest]), space);
        }
        if let Some((module, item, "")) = split_at_module(star, self.modules) {
            let case = rest.split("::").next().unwrap_or(rest);
            if module.cases.contains(&join(item, &[case])) {
                return Found {
                    sure: vec![join(star, &[rest])],
                    maybe: Vec::new(),
                };
            }
            // `use a::b::*`, where `a` only passes on `b`.
            let mut found = Found::default();
            let key = (star.to_owned(), Space::Any);
            if let Some(targets) = module.imports.get(item)
                && self.open.insert(key.clone())
            {
                for target in targets.iter().filter(|target| !target.contains(STAR)) {
                    found.add(self.through_star(target, rest, space));
                }
                self.open.remove(&key);
            }
            return found;
        }
        let first = star.split("::").next().unwrap_or(star);
        let renamed = self.crates.and_then(|crates| crates.get(first));
        let start = match renamed {
            Some(own) => format!("{own}{}", &star[first.len()..]),
            None => star.to_owned(),
        };
        Found {
            sure: Vec::new(),
            maybe: vec![join(&start, &[rest])],
        }
    }
}

/// Splits `app::db::query::x` into the module `app::db`, `query` and `::x`.
fn split_at_module<'a>(
    name: &'a str,
    modules: &'a HashMap<String, Module>,
) -> Option<(&'a Module, &'a str, &'a str)> {
    let mut end = name.len();
    while let Some(at) = name[..end].rfind("::") {
        end = at;
        if let Some(module) = modules.get(&name[..end]) {
            let rest = &name[end + 2..];
            let item_end = rest.find("::").unwrap_or(rest.len());
            return Some((module, &rest[..item_end], &rest[item_end..]));
        }
    }
    None
}
