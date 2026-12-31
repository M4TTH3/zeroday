//! Which types have which traits of the project, to know where a call can never go.
//!
//! In `fn f<S: Small>(at: S)`, the `at.size()` goes to the `size` of a type that is `Small`. A
//! `Big` that only has the trait with the `size` cannot be in there.
//!
//! If a macro could write an `impl` that nobody sees, or if we see no type with a trait at all,
//! every type can have it.

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, PoisonError, RwLock};

use rayon::prelude::*;

use super::{Calls, last_of};
use crate::project::{File, FileId, Place, Project};
use crate::{Kind, NodeId, Tree};

/// How often to look at all `impl<T: Num> Small for T`. Each time, one of them can add a type
/// that another one needs.
const MAX_ROUNDS: usize = 8;

/// How many names of types can lead from one to the other, as in `type A = B;`.
const MAX_ALIASES: usize = 5;

/// Macros of libraries that write no `impl` for what is in them.
const HARMLESS: &[&str] = &["lazy_static", "thread_local"];

/// A type of the project by its place, because it can have several names. One of others by its
/// last name.
#[derive(Clone, Debug, Default)]
struct Type {
    own: Vec<Place>,
    others: Vec<String>,
    /// Whether it is something like `[u8]`.
    is_unnamed: bool,
}

/// The types that have one trait.
#[derive(Debug, Default)]
struct Owners {
    types: Vec<Type>,
    own: HashSet<Place>,
    others: HashSet<String>,
    /// The last names of all of them.
    names: HashSet<String>,
    has_unnamed: bool,
    /// Whether nobody can tell which types have it.
    can_be_all: bool,
}

/// Traits that a type needs, each with all definitions that its name can mean.
type Traits = Vec<Vec<Place>>;

/// See the top of this file.
#[derive(Debug, Default)]
pub(super) struct Having {
    /// By where the trait is defined.
    owners: HashMap<Place, Owners>,
    /// The last names of types that a macro may give any trait.
    unclear: HashSet<String>,
    /// Which types with a trait have some others too, because many calls ask the same.
    checked: RwLock<Checked>,
}

/// By the full name of the one trait and by the others. The types are places in [`Calls::types`].
type Checked = HashMap<(String, Traits), Arc<[usize]>>;

/// An `impl<T: Num> Small for T`.
struct Blanket {
    /// The definitions of `Small`.
    of: Vec<Place>,
    needs: Traits,
}

/// What a call asks of the type that it is used on. Most calls never need it.
pub(super) struct Asked<'a> {
    calls: &'a Calls,
    project: &'a Project,
    call: Place,
    traits: OnceCell<Traits>,
}

impl<'a> Asked<'a> {
    pub fn new(calls: &'a Calls, project: &'a Project, call: Place) -> Self {
        Asked {
            calls,
            project,
            call,
            traits: OnceCell::new(),
        }
    }

    /// Those that say more than that the type has the trait `known`.
    fn besides(&self, known: &str) -> Traits {
        let traits = self.traits.get_or_init(|| {
            let names = self.project.asked_of_type(self.call);
            let traits = names.iter().map(|names| traits_named(self.project, names));
            self.calls.having.clear(self.project, traits.collect())
        });
        let known = self.project.defined(known);
        let is_new = |group: &&Vec<Place>| !group.iter().any(|at| known.contains(at));
        traits.iter().filter(is_new).cloned().collect()
    }

    /// The types with the trait `known` that the call can be about. If none fits, there has to be
    /// something that we do not see, so then it can be all of them. `has_others` is set if there
    /// is another method that can be meant.
    pub fn types(&self, known: &str, has_others: bool) -> Vec<&'a String> {
        let all = self.calls.types.get(known).map_or(&[][..], Vec::as_slice);
        let asked = self.besides(known);
        if all.is_empty() || asked.is_empty() {
            return all.iter().collect();
        }
        let key = (known.to_owned(), asked);
        let having = &self.calls.having;
        let checked = having
            .checked
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let fitting = checked.get(&key).map(Arc::clone);
        drop(checked);
        let fitting = fitting.unwrap_or_else(|| {
            let fits = |&at: &usize| having.can_have(self.project, &all[at], &key.1);
            let fitting: Arc<[usize]> = (0..all.len()).filter(fits).collect();
            let mut checked = having
                .checked
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            checked.insert(key, Arc::clone(&fitting));
            fitting
        });
        match fitting.is_empty() && !has_others {
            true => all.iter().collect(),
            false => fitting.iter().map(|&at| &all[at]).collect(),
        }
    }

    /// Whether the call can be about this type with the trait `known`.
    pub fn can_be(&self, known: &str, ty: &str) -> bool {
        let asked = self.besides(known);
        self.calls.having.can_have(self.project, ty, &asked)
    }

    /// Whether the call can be about something like `[u8]`, which has the trait `known`.
    pub fn can_be_unnamed(&self, known: &str) -> bool {
        let owners = &self.calls.having.owners;
        let is_it = |at: &Place| owners.get(at).is_none_or(|owners| owners.has_unnamed);
        let asked = self.besides(known);
        asked.iter().all(|group| group.iter().any(is_it))
    }
}

/// The definitions of a trait with one of these names. Empty if it can also be one of others.
fn traits_named(project: &Project, names: &[String]) -> Vec<Place> {
    match names.iter().all(|name| project.is_trait(name)) {
        true => names
            .iter()
            .flat_map(|name| project.defined(name))
            .copied()
            .collect(),
        false => Vec::new(),
    }
}

/// The definitions of the trait that some code names.
fn trait_at(project: &Project, name: Place) -> Vec<Place> {
    traits_named(project, project.file(name.file).names.globals(name.node))
}

impl Type {
    /// The type with this full name, also through a `type A = B;`.
    fn named(project: &Project, name: &str) -> Self {
        let mut found = Type::default();
        let mut todo = vec![name];
        let mut left = MAX_ALIASES;
        while let Some(name) = todo.pop() {
            let places = project.defined(name);
            if places.is_empty() {
                found.others.push(last_of(name));
            }
            for &at in places {
                let file = project.file(at.file);
                match file.tree.kind(at.node) {
                    Kind::TypeAlias { ty, .. } if left > 0 => {
                        left -= 1;
                        let names = file.names.globals(*ty);
                        found.is_unnamed |= names.is_empty();
                        todo.extend(names.iter().map(String::as_str));
                    }
                    _ => found.own.push(at),
                }
            }
        }
        found
    }

    fn last_names<'a>(&'a self, project: &'a Project) -> impl Iterator<Item = &'a str> {
        let own = self.own.iter().filter_map(|&at| project.name_of(at));
        own.chain(self.others.iter().map(String::as_str))
    }
}

impl Owners {
    fn add(&mut self, project: &Project, ty: Type) {
        self.own.extend(&ty.own);
        self.others.extend(ty.others.iter().cloned());
        self.names.extend(ty.last_names(project).map(str::to_owned));
        self.has_unnamed |= ty.is_unnamed;
        self.types.push(ty);
    }

    fn has(&self, project: &Project, ty: &Type) -> bool {
        // One file can know where a type is from, and another one only its last name.
        let is_other = |name: &str| self.others.contains(name);
        self.can_be_all
            || ty.is_unnamed && self.has_unnamed
            || ty.own.iter().any(|at| self.own.contains(at))
            || ty.others.iter().any(|name| self.names.contains(name))
            || ty.last_names(project).any(is_other)
    }
}

impl Having {
    pub fn of(project: &Project) -> Self {
        let mut having = Having::default();
        let mut blankets = Vec::new();
        // The last names of traits that a file does not say more about.
        let mut unknown = HashSet::new();
        for (id, file) in project.files() {
            for &node in file.names.impls() {
                let at = Place { file: id, node };
                blankets.extend(having.read(project, at, &mut unknown));
            }
        }
        if having.owners.is_empty() {
            return having;
        }
        having.read_unclear(project, &unknown);
        having.spread(project, &blankets);
        having
    }

    /// Reads one `impl Trait for Type`.
    fn read<'a>(
        &mut self,
        project: &'a Project,
        at: Place,
        unknown: &mut HashSet<&'a str>,
    ) -> Option<Blanket> {
        let file = project.file(at.file);
        let Kind::Impl {
            target,
            interface: Some(interface),
            ..
        } = *file.tree.kind(at.node)
        else {
            return None;
        };
        let interfaces = file.names.globals(interface);
        let is_short = |name: &&String| !name.contains("::");
        unknown.extend(interfaces.iter().filter(is_short).map(String::as_str));
        let traits = interfaces.iter().filter(|name| project.is_trait(name));
        let traits: Vec<Place> = traits
            .flat_map(|name| project.defined(name))
            .copied()
            .collect();
        // Now we know that somebody has it.
        for &of in &traits {
            self.owners.entry(of).or_default();
        }
        let names = file.names.globals(target);
        if let Some(parameter) = names.iter().find(|name| name.starts_with('<')) {
            let inside = Place { node: target, ..at };
            let needs = project.asked_traits(inside, parameter).into_iter();
            let needs = needs.map(|at| trait_at(project, at));
            return Some(Blanket {
                of: traits,
                needs: needs.collect(),
            });
        }
        // The `$ty` of a macro, or something like `<User as Table>::Row`.
        let text = file.tree.text(file.tree.node(target).span);
        let is_unclear = text.starts_with(['$', '<']) && !text.starts_with("$crate");
        for of in traits {
            let owners = self.owners.entry(of).or_default();
            owners.can_be_all |= is_unclear;
            if names.is_empty() {
                owners.has_unnamed = true;
            }
            for name in names {
                owners.add(project, Type::named(project, name));
            }
        }
        None
    }

    /// Finds the traits and types that a macro can have an `impl` for.
    fn read_unclear(&mut self, project: &Project, unknown: &HashSet<&str>) {
        let names = self.owners.values().flat_map(|owners| &owners.names);
        let mut names: HashSet<&str> = names.map(String::as_str).collect();
        names.extend(self.owners.keys().filter_map(|&of| project.name_of(of)));
        let files: Vec<FileId> = project.files().map(|(id, _)| id).collect();
        let unclear = files.par_iter().map(|&id| unclear_in(project, id, &names));
        let (types, unread): (Vec<_>, Vec<_>) = unclear.unzip();
        let types = types.into_iter().flatten().map(str::to_owned);
        let unread: HashSet<&str> = unread.into_iter().flatten().collect();
        let unclear = types
            .chain(unread.iter().map(|&name| name.to_owned()))
            .collect();
        for (&of, owners) in &mut self.owners {
            let name = project.name_of(of).unwrap_or_default();
            owners.can_be_all |=
                project.is_in_a_macro(name) || unread.contains(name) || unknown.contains(name);
        }
        self.unclear = unclear;
    }

    /// Without the traits that every type can have as far as we can tell. What such a trait
    /// needs itself still counts.
    fn clear(&self, project: &Project, traits: Traits) -> Traits {
        /// Real types need a few.
        const MAX_TRAITS: usize = 100;

        let is_clear = |at: &Place| self.owners.get(at).is_some_and(|owners| !owners.can_be_all);
        let mut seen: HashSet<Place> = HashSet::new();
        let mut todo = traits;
        let mut found = Vec::new();
        while let Some(group) = todo.pop().filter(|_| seen.len() < MAX_TRAITS) {
            match group[..] {
                [] => {}
                _ if group.iter().all(is_clear) => found.push(group),
                [only] if seen.insert(only) => {
                    let needs = project.supertraits(only).into_iter();
                    todo.extend(needs.map(|at| trait_at(project, at)));
                }
                _ => {}
            }
        }
        found
    }

    /// Gives each `impl<T: Num> Small for T` to all types that are `Num`.
    fn spread(&mut self, project: &Project, blankets: &[Blanket]) {
        for round in 0..=MAX_ROUNDS {
            let mut is_done = true;
            for Blanket { of, needs } in blankets {
                let needs = self.clear(project, needs.clone());
                // `None` stands for all.
                let types = needs.split_first().filter(|_| round < MAX_ROUNDS);
                let types = types.map(|(first, others)| {
                    let types = first.iter().flat_map(|at| &self.owners[at].types);
                    let types = types.filter(|ty| self.has_all(project, ty, others));
                    types.cloned().collect::<Vec<_>>()
                });
                let is_unnamed = |at: &Place| self.owners[at].has_unnamed;
                let has_unnamed = needs.iter().all(|group| group.iter().any(is_unnamed));
                for of in of {
                    let owners = self.owners.entry(*of).or_default();
                    if owners.can_be_all {
                        continue;
                    }
                    let Some(types) = &types else {
                        owners.can_be_all = true;
                        is_done = false;
                        continue;
                    };
                    is_done &= owners.has_unnamed || !has_unnamed;
                    owners.has_unnamed |= has_unnamed;
                    for ty in types {
                        if !owners.has(project, ty) {
                            owners.add(project, ty.clone());
                            is_done = false;
                        }
                    }
                }
            }
            if is_done {
                break;
            }
        }
    }

    fn has_all(&self, project: &Project, ty: &Type, traits: &[Vec<Place>]) -> bool {
        let has = |at: &Place| self.owners[at].has(project, ty);
        traits.iter().all(|group| group.iter().any(has))
    }

    /// Whether the type with this full name can have all of these traits.
    fn can_have(&self, project: &Project, name: &str, traits: &Traits) -> bool {
        // The `<T>` of an `impl<T> Num for T` can be any type.
        if name.starts_with('<') {
            return true;
        }
        let ty = Type::named(project, name);
        let mut names = ty.last_names(project);
        names.any(|name| self.unclear.contains(name)) || self.has_all(project, &ty, traits)
    }
}

/// The names among these in a file that a macro may write an `impl` for, and those in code that
/// we could not read.
fn unclear_in<'a>(
    project: &'a Project,
    id: FileId,
    names: &HashSet<&str>,
) -> (Vec<&'a str>, Vec<&'a str>) {
    let file = project.file(id);
    let tree = &file.tree;
    let words = |span| {
        let words = tree.tokens(span).iter().map(|&word| tree.text(word));
        words.filter(|&word| names.contains(word))
    };
    let mut found = Vec::new();
    for node in tree.nodes() {
        match tree.kind(node) {
            Kind::Macro { path, .. } if can_write_an_impl(project, id, file, *path) => {
                found.extend(words(tree.node(node).span));
            }
            Kind::TypeDef { name, .. } if has_own_attribute(project, file, node) => {
                found.push(tree.text(*name));
            }
            _ => {}
        }
    }
    let unread = file.unread.iter().flat_map(|unread| words(unread.span));
    (found, unread.collect())
}

/// Whether a macro outside of a function can have an `impl` that we do not see. We see those of
/// the project itself.
fn can_write_an_impl(project: &Project, id: FileId, file: &File, path: NodeId) -> bool {
    let tree = &file.tree;
    let is_function = |id: NodeId| matches!(tree.kind(id), Kind::Function { .. });
    let text = tree.text(tree.node(path).span);
    let last = text.rsplit("::").next().unwrap_or(text);
    !HARMLESS.contains(&last)
        && !tree.around(path).any(is_function)
        && project
            .macro_definitions(Place {
                file: id,
                node: path,
            })
            .is_empty()
}

/// Whether a type has something like `#[derive(Offset)]` from a macro of the project. That can
/// write an `impl` for a trait with any name.
fn has_own_attribute(project: &Project, file: &File, ty: NodeId) -> bool {
    let tree: &Tree = &file.tree;
    let attributes = tree
        .extra(ty)
        .iter()
        .filter_map(|&id| match *tree.kind(id) {
            Kind::Attribute { path, .. } => Some(path),
            _ => None,
        });
    let mut names = attributes.chain(tree.derived(ty));
    names.any(|id| {
        file.names
            .globals(id)
            .iter()
            .any(|name| project.is_own(name))
    })
}
