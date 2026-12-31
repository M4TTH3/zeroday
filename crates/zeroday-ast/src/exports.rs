//! Follows names from file to file.
//!
//! With `pub use sqlx::query` in `db.rs`, the name `my_app::db::query` becomes
//! `sqlx::query`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use rayon::prelude::*;

use crate::modules::Home;
use crate::names::{
    Access, Has, MAX_LENGTH, MAX_NAMES, Meaning, Module, Modules, Names, Origin, STAR, Space,
    UNSURE, join,
};
use crate::std_names::{self, AfterStar};
use crate::std_types;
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
        let mut done: HashMap<(Vec<String>, Space, Option<usize>), Followed> = HashMap::new();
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
            let is_star = matches!(part.tree.kind(id), Kind::Import { star: true, .. });
            let can_change = is_star
                || full.len() > 1
                || full.iter().any(|name| needs_work(name, &modules, crates));
            if !can_change || is_named_by_its_place(part.tree, id) {
                continue;
            }
            let module = part.names.module_at(part.tree, id);
            let from = module.map_or(&*part.home.module, |index| part.names.module_name(index));
            let key = (std::mem::take(full), space_of(part.tree, id), module);
            let followed = match done.get(&key) {
                Some(known) => known.clone(),
                None => {
                    let followed = search.all(&key.0, key.1, from);
                    done.insert(key, followed.clone());
                    followed
                }
            };
            if is_star {
                let brings = outside_stars(&followed.full, from, &modules);
                part.names.brings.insert(id, brings);
            }
            if let Some(origin) = followed.origin {
                part.names.origins.insert(id, origin);
            }
            *full = followed.full;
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

/// Other packages that everything comes from after `use a::*`, because `a` has a
/// `pub use b::*`.
fn outside_stars(names: &[String], from: &str, modules: &Modules) -> Vec<String> {
    const MAX_MODULES: usize = 200;

    let mut found = Vec::new();
    let mut seen: HashSet<&str> = names.iter().map(String::as_str).collect();
    let mut todo: Vec<&str> = seen.iter().copied().collect();
    while let Some(path) = todo.pop() {
        let Some(module) = modules.get(path) else {
            continue;
        };
        for star in &module.stars {
            let is_visible = match is_inside(from, path) {
                true => star.access.inside != Has::No,
                false => star.access.outside != Has::No,
            };
            let name = plain(&star.name);
            if !is_visible || seen.len() == MAX_MODULES || !seen.insert(name) {
                continue;
            }
            match modules.contains_key(name) || split_at_module(name, modules).is_some() {
                true => todo.push(name),
                false => found.push(name.replace(STAR, "::")),
            }
        }
    }
    found
}

/// Whether a module is `outer` or in it.
fn is_inside(module: &str, outer: &str) -> bool {
    let rest = module.strip_prefix(outer);
    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
}

/// What became of the names of one thing.
#[derive(Clone)]
struct Followed {
    /// The full names.
    full: Vec<String>,
    /// `None` if the full names are all there is to say.
    origin: Option<Arc<Origin>>,
}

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
                // The `User` in `query_as!(User, "..")` can be a type or a value.
                Some(Kind::Macro { .. }) => Space::Any,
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
    maybe: Vec<Maybe>,
}

struct Maybe {
    name: String,
    /// Whether it comes from a `use a::*` of another package. We do not know what
    /// is in there.
    is_guess: bool,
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
            let sure = self.sure.drain(..).map(|name| Maybe {
                name,
                is_guess: false,
            });
            self.maybe.extend(sure);
        }
        self
    }

    fn is_empty(&self) -> bool {
        self.sure.is_empty() && self.maybe.is_empty()
    }

    /// Everything that was found, the sure ones first.
    fn all(self) -> Vec<Maybe> {
        let sure = self.sure.into_iter().map(|name| Maybe {
            name,
            is_guess: false,
        });
        let mut all: Vec<Maybe> = sure.chain(self.maybe).collect();
        let mut seen = HashSet::new();
        all.retain(|maybe| seen.insert(maybe.name.clone()));
        all
    }
}

/// Whether an import names it, or it is defined right here. Then a `*` cannot give
/// another one, also if we are not sure that the import leads to something.
fn is_named(name: &str) -> bool {
    !name.starts_with(UNSURE) && !name.contains(STAR)
}

/// Whether this is a name such as `Item` that is written down nowhere in the file. Then it is one
/// of a `use a::*`, also if a macro makes it there. In `a::b`, the `a` could be another package.
///
/// A type of a `*` goes before one that every file has, such as `Send`. For a function such as
/// `drop`, we rather say that it can be both.
fn has_to_come_from_a_star(name: &str, all: &[String]) -> bool {
    let first = name.split("::").next().unwrap_or(name);
    let is_package = first.len() < name.len() && !first.starts_with(char::is_uppercase);
    let is_from_star = |other: &String| {
        let start = other.strip_suffix(name);
        start.is_some_and(|start| start.ends_with(STAR))
    };
    let is_type = first.starts_with(char::is_uppercase);
    !is_package
        && is_named(name)
        && (is_type || !std_names::is_always_there(first))
        && all.iter().any(is_from_star)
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
    fn all(&mut self, names: &[String], space: Space, from: &str) -> Followed {
        self.steps = 0;
        let mut found = Found::default();
        let mut origin = Origin::default();
        let mut is_from_own_star = false;
        for name in names {
            let is_known = found.maybe.iter().any(|maybe| !maybe.is_guess);
            if is_known && space != Space::Macro && has_to_come_from_a_star(name, names) {
                continue;
            }
            let one = self.names(std::slice::from_ref(name), space, from);
            if !one.sure.is_empty() || one.maybe.iter().any(|maybe| !maybe.is_guess) {
                origin.written.push(as_written(name));
            }
            is_from_own_star |=
                name.contains(STAR) && one.sure.iter().any(|name| self.is_own(name));
            let is_settled = !one.sure.is_empty() || is_named(name) && !one.is_empty();
            found.add(one);
            if is_settled {
                break;
            }
        }
        if found.sure.iter().any(|name| std_names::is_known(name)) {
            // After `use std::fs::*; use std::net::*;`, a `TcpStream` is not from `std::fs`.
            let is_std = |name: &str| std_names::without_core(name).starts_with("std::");
            found
                .maybe
                .retain(|maybe| !maybe.is_guess || !is_std(&maybe.name));
        }
        if is_from_own_star {
            // The compiler takes no name that two `*` of a module have.
            let others = self.guesses_of(names, space, from);
            found
                .maybe
                .retain(|maybe| !maybe.is_guess || !others.contains(&maybe.name));
        }
        let mut all = found.all();
        if all.is_empty() {
            // It is in code that we do not have.
            let first = names.iter().find(|name| !name.contains(STAR));
            let first = first.or(names.first()).map(|name| as_written(name));
            all.extend(first.clone().map(|(name, _)| Maybe {
                name,
                is_guess: false,
            }));
            origin.written.extend(first);
        }
        let count = all.len();
        all.retain(|maybe| maybe.name.len() < MAX_LENGTH);
        self.too_many |= all.len() < count || count > MAX_NAMES;
        all.truncate(MAX_NAMES);
        origin.written.truncate(MAX_NAMES);
        let certain = all.iter().filter(|maybe| !maybe.is_guess);
        origin.certain = certain.map(|maybe| maybe.name.clone()).collect();
        let full: Vec<String> = all.into_iter().map(|maybe| maybe.name).collect();
        let written = origin.written.iter();
        let is_plain = origin.certain == full
            && written
                .map(|(name, star)| star.is_none().then_some(name))
                .eq(full.iter().map(Some));
        Followed {
            full,
            origin: (!is_plain).then(|| origin.into()),
        }
    }

    /// Whether something is in a module of the project.
    fn is_own(&self, name: &str) -> bool {
        split_at_module(name, self.modules).is_some()
    }

    /// What a name could be because of a `use a::*` of another package. This is only about those of
    /// the module `from` itself, since one in a function goes before them.
    fn guesses_of(&mut self, names: &[String], space: Space, from: &str) -> HashSet<String> {
        let modules = self.modules;
        let stars = modules.get(from).into_iter().flat_map(|own| &own.stars);
        let stars: HashSet<&str> = stars.map(|star| plain(&star.name)).collect();
        let mut found = HashSet::new();
        for name in names {
            if let Some((star, rest)) = plain(name).split_once(STAR)
                && stars.contains(star)
            {
                let maybe = self.through_star(star, rest, space, from).maybe;
                let guesses = maybe.into_iter().filter(|maybe| maybe.is_guess);
                found.extend(guesses.map(|maybe| maybe.name));
            }
        }
        found
    }

    /// Follows one name after the other, until one is sure.
    fn names(&mut self, names: &[String], space: Space, from: &str) -> Found {
        let mut found = Found::default();
        for name in names {
            let has = match name.starts_with(UNSURE) {
                true => Has::Maybe,
                false => Has::Yes,
            };
            let name = plain(name);
            let one = match name.split_once(STAR) {
                Some((star, rest)) => self.through_star(star, rest, space, from),
                None => self.name(name, space, from, false),
            };
            if one.is_empty() && !name.contains(STAR) && !self.is_something_else(name) {
                // A macro may have made it.
                found.maybe.push(Maybe {
                    name: name.to_owned(),
                    is_guess: false,
                });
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
        let is_inside = is_inside(from, path);
        let seen = |access: Access| match is_inside {
            true => access.inside,
            false if is_guess => access.outside,
            false => access.outside.max(access.inside.min(Has::Maybe)),
        };
        // In `db::load`, the `db` is a module even if `load` is a function.
        let item_space = if rest.is_empty() { space } else { Space::Type };

        let mut found = Found::default();
        let here = seen(module.has(item, item_space));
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
        let name = plain(name);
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
                found.add(self.through_star(&star.name, rest, space, from));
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
        let modules = starts.map(|start| format!("{start}{}", &star[first.len()..]));
        let mut found = Found::default();
        for module in modules {
            let after = match space {
                // After `use std::fmt::*`, a `write!` is still the usual macro.
                Space::Macro => AfterStar::Unclear,
                // No library has a function `Some` that does something else.
                Space::Value if std_types::is_case(rest) => AfterStar::Other,
                _ => std_names::after_star(&module, rest),
            };
            match after {
                AfterStar::Ours(name) => found.sure.push(name),
                AfterStar::Other => {}
                AfterStar::Unclear => found.maybe.push(Maybe {
                    name: join(&module, &[rest]),
                    is_guess: true,
                }),
            }
        }
        found
    }
}

/// A name without its marks. It can still have a `*`.
fn plain(name: &str) -> &str {
    name.trim_start_matches(UNSURE)
}

/// A name without its marks and stars, and how long the part before the `*` is.
fn as_written(name: &str) -> (String, Option<usize>) {
    let name = plain(name);
    (name.replace(STAR, "::"), name.find(STAR))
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
