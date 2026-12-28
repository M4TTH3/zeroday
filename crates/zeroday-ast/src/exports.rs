//! Follows names from file to file.
//!
//! With `pub use sqlx::query` in `db.rs`, the name `my_app::db::query` becomes
//! `sqlx::query`.

use std::collections::{HashMap, HashSet};

use rayon::prelude::*;

use crate::modules::Home;
use crate::names::{
    Access, Has, MAX_LENGTH, MAX_NAMES, Meaning, Module, Modules, Names, Space, UNSURE, join,
};
use crate::{Kind, NodeId, Tree};

/// A file as one of the modules it can be.
pub struct Part<'a> {
    pub tree: &'a Tree,
    pub home: &'a Home,
    pub names: Names,
}

/// Replaces names of things that a module only passes on. `found` has the
/// modules of each file.
pub fn follow(parts: &mut [Part], found: Vec<Modules>) {
    let mut modules = Modules::new();
    for (path, module) in found.into_iter().flatten() {
        modules.entry(path).or_default().add(module);
    }
    parts.par_iter_mut().for_each(|part| {
        let crates = modules.get(&part.home.root).map(|module| &module.crates);
        let mut meanings = std::mem::take(&mut part.names.meanings);
        // The same names come up again and again in a file.
        let mut done: HashMap<(Vec<String>, Space, Option<usize>), Vec<String>> = HashMap::new();
        let mut search = Search {
            modules: &modules,
            crates,
            open: HashSet::new(),
            steps: 0,
            left: MAX_IN_FILE,
            too_many: false,
        };
        for (&id, meaning) in &mut meanings {
            let Meaning::Global(full) = meaning else {
                continue;
            };
            let can_change =
                full.len() > 1 || full.iter().any(|name| needs_work(name, &modules, crates));
            if !can_change || is_named_by_its_place(part.tree, id) {
                continue;
            }
            let module = part.names.module_at(part.tree.node(id).span);
            let key = (std::mem::take(full), space_of(part.tree, id), module);
            if let Some(known) = done.get(&key) {
                full.clone_from(known);
                continue;
            }
            let from = module.map_or(&*part.home.module, |index| part.names.module_name(index));
            *full = search.all(&key.0, key.1, from);
            done.insert(key, full.clone());
        }
        part.names.meanings = meanings;
        part.names.too_many |= search.too_many;
    });
}

/// How many steps are made for all names in one file. A normal file needs a few
/// thousand.
const MAX_IN_FILE: usize = 1_000_000;

/// Other packages that were given a new name, with what they are really called.
type Crates = HashMap<String, Vec<String>>;

/// Whether a name can change. Most cannot, and this is quick.
fn needs_work(name: &str, modules: &Modules, crates: Option<&Crates>) -> bool {
    let first = name.split("::").next().unwrap_or(name);
    name.starts_with(UNSURE)
        || name.contains(STAR)
        || crates.is_some_and(|crates| crates.contains_key(first))
        || split_at_module(name, modules).is_some()
}

/// Whether this is a definition. Only the methods of a type can be in another
/// module than the type.
fn is_named_by_its_place(tree: &Tree, id: NodeId) -> bool {
    match tree.kind(id) {
        Kind::Function { .. } | Kind::Global { .. } => {
            let parent = tree.node(id).parent.map(|parent| tree.kind(parent));
            !matches!(parent, Some(Kind::Impl { .. }))
        }
        Kind::TypeDef { .. } | Kind::TypeAlias { .. } | Kind::Interface { .. } => true,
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
    /// These may be right. They come from a `use a::*` of another package, or
    /// are not always compiled.
    maybe: Vec<String>,
}

impl Found {
    fn sure(name: String) -> Self {
        Found {
            sure: vec![name],
            maybe: Vec::new(),
        }
    }

    fn add(&mut self, other: Found) {
        self.sure.extend(other.sure);
        self.maybe.extend(other.maybe);
    }

    /// The same, but not more sure than `has`.
    fn at_most(mut self, has: Has) -> Self {
        if has != Has::Yes {
            self.maybe.append(&mut self.sure);
        }
        self
    }

    fn is_empty(&self) -> bool {
        self.sure.is_empty() && self.maybe.is_empty()
    }

    /// Everything that was found, the sure ones first.
    fn all(self) -> Vec<String> {
        let mut all = self.sure;
        all.extend(self.maybe);
        let mut seen = HashSet::new();
        all.retain(|name| seen.insert(name.clone()));
        all
    }
}

/// The search for names.
struct Search<'a> {
    modules: &'a Modules,
    crates: Option<&'a Crates>,
    /// The names we are in the middle of. Modules can import each other.
    open: HashSet<(String, Space)>,
    /// How many steps were made for the current name.
    steps: usize,
    /// How many more there can be in this file.
    left: usize,
    too_many: bool,
}

impl Search<'_> {
    /// Follows all names something can have. `from` is the module they are used
    /// in.
    fn all(&mut self, names: &[String], space: Space, from: &str) -> Vec<String> {
        self.steps = 0;
        let mut all = self.names(names, space, from).all();
        if all.is_empty() {
            // It is in code that we do not have.
            let first = names.iter().find(|name| !name.contains(STAR));
            all.extend(first.or(names.first()).map(|name| {
                let name = name.trim_start_matches(UNSURE);
                name.replace(STAR, "::")
            }));
        }
        let count = all.len();
        all.retain(|name| name.len() < MAX_LENGTH);
        self.too_many |= all.len() < count || count > MAX_NAMES;
        all.truncate(MAX_NAMES);
        all
    }

    /// Follows one name after the other, until one is sure.
    fn names(&mut self, names: &[String], space: Space, from: &str) -> Found {
        let mut found = Found::default();
        for name in names {
            let has = match name.starts_with(UNSURE) {
                true => Has::Maybe,
                false => Has::Yes,
            };
            let name = name.trim_start_matches(UNSURE);
            let one = match name.split_once(STAR) {
                Some((star, rest)) => self.through_star(star, rest, space, from),
                None => self.name(name, space, from, false),
            };
            if one.is_empty() && !name.contains(STAR) && !self.is_something_else(name) {
                // A macro may have made it.
                found.maybe.push(name.to_owned());
            }
            found.add(one.at_most(has));
            if !found.sure.is_empty() {
                break;
            }
        }
        found
    }

    /// Whether a name has another meaning than the one we look for, such as a
    /// module and not a function.
    fn is_something_else(&self, name: &str) -> bool {
        split_at_module(name, self.modules).is_some_and(|place| {
            place.rest.is_empty() && place.module.has(place.item, Space::Any).inside != Has::No
        })
    }

    /// Follows one name. Gives nothing if its module does not have it.
    /// `is_guess` is for a name that may come from a `*`.
    fn name(&mut self, name: &str, space: Space, from: &str, is_guess: bool) -> Found {
        const MAX_DEPTH: usize = 64;
        const MAX_STEPS: usize = 2_000;

        self.steps += 1;
        self.left = self.left.saturating_sub(1);
        if self.open.len() == MAX_DEPTH || self.steps > MAX_STEPS || self.left == 0 {
            self.too_many = true;
            return Found::default();
        }
        let key = (name.to_owned(), space);
        if !self.open.insert(key.clone()) {
            return Found::default();
        }
        let found = self.name_in_module(name, space, from, is_guess);
        self.open.remove(&key);
        found
    }

    fn name_in_module(&mut self, name: &str, space: Space, from: &str, is_guess: bool) -> Found {
        let modules = self.modules;
        let Some(Split {
            path,
            module,
            item,
            rest,
        }) = split_at_module(name, modules)
        else {
            let (first, after) = name.split_once("::").unwrap_or((name, ""));
            let renamed = self.crates.and_then(|crates| crates.get(first));
            return match renamed {
                Some(names) if !after.is_empty() => {
                    let names = names.iter().map(|name| join(name, &[after]));
                    Found {
                        sure: names.collect(),
                        maybe: Vec::new(),
                    }
                }
                _ => Found::sure(name.to_owned()),
            };
        };
        // Private things do not come through a `*`. If somebody names one that
        // we think is private, we are wrong about that.
        let is_inside =
            from == path || from.strip_prefix(path).is_some_and(|f| f.starts_with("::"));
        let seen = |access: Access| match is_inside {
            true => access.inside,
            false if is_guess => access.outside,
            false => access.outside.max(access.inside.min(Has::Maybe)),
        };
        let space = if rest.is_empty() { space } else { Space::Type };

        let mut found = Found::default();
        let here = seen(module.has(item, space));
        if here != Has::No {
            let one = match module.aliases.get(item) {
                Some(targets) if !rest.is_empty() => {
                    let targets = targets.iter().map(|target| format!("{target}{rest}"));
                    self.names(&targets.collect::<Vec<_>>(), space, path)
                }
                _ => Found::sure(name.to_owned()),
            };
            found.add(one.at_most(here));
        }
        if !found.sure.is_empty() {
            return found;
        }
        for passed in module.imports.get(item).into_iter().flatten() {
            let has = seen(passed.access);
            if has != Has::No {
                let target = format!("{}{rest}", passed.name);
                found.add(self.names(&[target], space, path).at_most(has));
            }
        }
        if !found.sure.is_empty() {
            return found;
        }
        let mut guessed = Found::default();
        for star in &module.stars {
            let has = seen(star.access);
            if has != Has::No {
                let name = join(&star.name, &["*", &format!("{item}{rest}")]);
                guessed.add(self.starred(&name, space, path).at_most(has));
            }
        }
        if !guessed.sure.is_empty() {
            guessed.maybe.clear();
        }
        found.add(guessed);
        found
    }

    /// Follows a name with a `*` in it.
    fn starred(&mut self, name: &str, space: Space, from: &str) -> Found {
        let has = match name.starts_with(UNSURE) {
            true => Has::Maybe,
            false => Has::Yes,
        };
        let name = name.trim_start_matches(UNSURE);
        let found = match name.split_once(STAR) {
            Some((star, rest)) => self.through_star(star, rest, space, from),
            None => Found::default(),
        };
        found.at_most(has)
    }

    /// Follows `rest` if it comes from `use star::*`.
    fn through_star(&mut self, star: &str, rest: &str, space: Space, from: &str) -> Found {
        if let Some((start, rest)) = rest.split_once(STAR) {
            // After `use a::*; use b::*`, where `b` may be `a::b`.
            let stars = self.through_star(star, start, Space::Type, from).all();
            let mut found = Found::default();
            for star in stars {
                found.add(self.through_star(&star, rest, space, from));
            }
            return found;
        }
        if self.modules.contains_key(star) {
            return self.name(&join(star, &[rest]), space, from, true);
        }
        if let Some(place) = split_at_module(star, self.modules)
            && place.rest.is_empty()
        {
            let case = rest.split("::").next().unwrap_or(rest);
            if place.module.cases.contains(&join(place.item, &[case])) {
                return Found::sure(join(star, &[rest]));
            }
            // `use a::b::*`, where `a` only passes on `b`.
            let mut found = Found::default();
            let key = (star.to_owned(), Space::Any);
            if let Some(targets) = place.module.imports.get(place.item)
                && self.open.insert(key.clone())
            {
                for target in targets.iter().filter(|target| !target.name.contains(STAR)) {
                    let name = join(&target.name, &["*", rest]);
                    found.add(self.starred(&name, space, from));
                }
                self.open.remove(&key);
            }
            return found;
        }
        let first = star.split("::").next().unwrap_or(star);
        let renamed = self.crates.and_then(|crates| crates.get(first));
        let own = [first.to_owned()];
        let starts = renamed.map_or(&own[..], Vec::as_slice).iter();
        Found {
            sure: Vec::new(),
            maybe: starts
                .map(|start| join(&format!("{start}{}", &star[first.len()..]), &[rest]))
                .collect(),
        }
    }
}

/// The parts of `app::db::query::x`.
struct Split<'a> {
    /// `app::db`
    path: &'a str,
    module: &'a Module,
    /// `query`
    item: &'a str,
    /// `::x`
    rest: &'a str,
}

/// Splits a name after the longest module in it.
fn split_at_module<'a>(name: &'a str, modules: &'a Modules) -> Option<Split<'a>> {
    let mut end = name.len();
    while let Some(at) = name[..end].rfind("::") {
        end = at;
        if let Some(module) = modules.get(&name[..end]) {
            let rest = &name[end + 2..];
            let item_end = rest.find("::").unwrap_or(rest.len());
            return Some(Split {
                path: &name[..end],
                module,
                item: &rest[..item_end],
                rest: &rest[item_end..],
            });
        }
    }
    None
}
