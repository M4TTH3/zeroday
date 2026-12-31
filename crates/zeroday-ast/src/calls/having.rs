//! Which types have which traits of the project, to know where a call can never go.
//!
//! In `fn f<S: Small>(at: S)`, the `at.size()` goes to the `size` of a type that is `Small`. A
//! `Big` that only has the trait with the `size` cannot be in there.
//!
//! A type is only left out if it surely does not have the trait. So all types stay if there can be
//! an `impl` that we do not see, see [`unseen`], or if we see no type with the trait at all.

mod unseen;

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, PoisonError, RwLock};

use super::{Calls, last_of};
use crate::project::{Place, Project};
use crate::{Kind, NodeId, Tree, std_names};

use unseen::Unseen;

/// How often to look at all `impl<T: Num> Small for T`. Each time, one of them can add a type
/// that another one needs.
const MAX_ROUNDS: usize = 8;

/// How many names one type can have, as with a `type A = B;` for each `#[cfg]`.
const MAX_ALIASES: usize = 50;

/// A type of the project by its place, because it can have several names. One of others by its
/// last name.
#[derive(Clone, Debug, Default)]
struct Type {
    own: Vec<Place>,
    others: Vec<String>,
    /// Whether it is something like `[u8]`.
    is_unnamed: bool,
    /// Whether it can be any type, as `<User as Table>::Row` can.
    is_unclear: bool,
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
    unseen: Unseen,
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
        if traits.is_empty() {
            return Traits::new();
        }
        let known = self.project.defined(known);
        let is_new = |group: &&Vec<Place>| !group.iter().any(|at| known.contains(at));
        traits.iter().filter(is_new).cloned().collect()
    }

    /// The types with the trait `known` that the call can be about.
    pub fn types(&self, known: &str) -> Vec<&'a String> {
        let all = self.calls.types.get(known).map_or(&[][..], Vec::as_slice);
        let asked = self.besides(known);
        if asked.is_empty() {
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
        fitting.iter().map(|&at| &all[at]).collect()
    }

    /// Whether the call can be about this type with the trait `known`.
    pub fn can_be(&self, known: &str, ty: &str) -> bool {
        let asked = self.besides(known);
        self.calls.having.can_have(self.project, ty, &asked)
    }

    /// Whether the call can be about something like `[u8]`, which has the trait `known`.
    pub fn can_be_unnamed(&self, known: &str) -> bool {
        let having = &self.calls.having;
        let is_it = |at: &Place| {
            having
                .owners
                .get(at)
                .is_none_or(|owners| owners.has_unnamed)
        };
        let asked = self.besides(known);
        having.unseen.has_unnamed || asked.iter().all(|group| group.iter().any(is_it))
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

/// The traits of the project by their last names.
type ByName<'a> = HashMap<&'a str, HashSet<Place>>;

fn traits_by_name(project: &Project) -> ByName<'_> {
    let mut traits = ByName::new();
    for (name, at) in project.definitions() {
        let kind = project.file(at.file).tree.kind(at.node);
        if let (Kind::Interface { .. }, Some((_, last))) = (kind, name.rsplit_once("::")) {
            traits.entry(last).or_default().insert(at);
        }
    }
    traits
}

/// The traits that an `impl` with one of these names can be for, and all that these need, because
/// a type has to have those too. If a name leads nowhere, it can be any trait that is called so.
fn traits_meant(project: &Project, names: &[String], traits: &ByName) -> Vec<Place> {
    let mut found = Vec::new();
    for name in names {
        if project.is_trait(name) {
            found.extend(project.defined(name));
        } else if !std_names::usual(name).starts_with("std::") {
            found.extend(traits.get(&*last_of(name)).into_iter().flatten());
        }
    }
    let mut seen: HashSet<Place> = found.iter().copied().collect();
    let mut next = 0;
    while let Some(&at) = found.get(next) {
        next += 1;
        let needs = project.supertraits(at).into_iter();
        let needs = needs.flat_map(|at| trait_at(project, at));
        found.extend(needs.filter(|&at| seen.insert(at)));
    }
    found
}

/// Whether a type can be several ones, as the `$ty` of a macro, `<User as Table>::Row` and
/// `dyn Num` can.
fn is_open(tree: &Tree, ty: NodeId) -> bool {
    let text = tree.text(tree.node(ty).span);
    text.starts_with('<') || text.starts_with("dyn ") || text.contains('$')
}

impl Type {
    /// The type with this full name, also through a `type A = B;`.
    fn named(project: &Project, name: &str) -> Self {
        let mut found = Type::default();
        let mut names = vec![name];
        let mut next = 0;
        while let Some(&name) = names.get(next) {
            next += 1;
            let places = project.defined(name);
            if places.is_empty() {
                found.others.push(last_of(name));
            }
            // The `<T>` of an `impl<T> Num for T` or a `type Id<T> = T` can be any type.
            found.is_unclear |= name.starts_with('<') || names.len() > MAX_ALIASES;
            for &at in places.iter().filter(|_| next <= MAX_ALIASES) {
                let file = project.file(at.file);
                match file.tree.kind(at.node) {
                    Kind::TypeDef { .. } => found.own.push(at),
                    &Kind::TypeAlias { ty, .. } => {
                        found.is_unclear |= is_open(&file.tree, ty);
                        let more = file.names.globals(ty);
                        found.is_unnamed |= more.is_empty();
                        let is_new = |name: &&str| !names.contains(name);
                        let more: Vec<&str> = more.iter().map(String::as_str).collect();
                        names.extend(more.into_iter().filter(is_new).collect::<Vec<_>>());
                    }
                    // In older code, `Num` alone can be a `dyn Num`.
                    _ => found.is_unclear = true,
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
        self.can_be_all |= ty.is_unclear;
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
        let traits = traits_by_name(project);
        for (id, file) in project.files() {
            for &node in file.names.impls() {
                let at = Place { file: id, node };
                blankets.extend(having.read(project, at, &traits));
            }
        }
        if having.owners.is_empty() {
            return having;
        }
        having.add_unseen(project);
        having.spread(project, &blankets);
        having
    }

    /// Reads one `impl Trait for Type`.
    fn read(&mut self, project: &Project, at: Place, traits: &ByName) -> Option<Blanket> {
        let file = project.file(at.file);
        let Kind::Impl {
            target,
            interface: Some(interface),
            ..
        } = *file.tree.kind(at.node)
        else {
            return None;
        };
        let traits = traits_meant(project, file.names.globals(interface), traits);
        let mut around = std::iter::once(at.node).chain(file.tree.around(at.node));
        let is_unclear = is_open(&file.tree, target)
            || around.any(|id| {
                let kind = file.tree.kind(id);
                matches!(kind, Kind::Impl { .. } | Kind::Module { .. })
                    && unseen::can_change(&file.tree, id)
            });
        // Now we know that somebody has it.
        for &of in &traits {
            self.owners.entry(of).or_default().can_be_all |= is_unclear;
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
        for of in traits {
            let owners = self.owners.entry(of).or_default();
            owners.has_unnamed |= names.is_empty();
            for name in names {
                owners.add(project, Type::named(project, name));
            }
        }
        None
    }

    /// Adds what a macro or code that we do not have can say about these traits and types.
    fn add_unseen(&mut self, project: &Project) {
        let types = self.owners.values().flat_map(|owners| &owners.names);
        let types: HashSet<&str> = types.map(String::as_str).collect();
        let traits = self.owners.keys().filter_map(|&of| project.name_of(of));
        self.unseen = Unseen::of(project, &types, &traits.collect());
        for (&of, owners) in &mut self.owners {
            let name = project.name_of(of).unwrap_or_default();
            owners.can_be_all |= self.unseen.traits.contains(name)
                || self.unseen.is_about(project, of)
                || unseen::can_change(&project.file(of.file).tree, of.node);
        }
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
        let ty = Type::named(project, name);
        let mut names = ty.last_names(project);
        ty.is_unclear
            || names.any(|name| self.unseen.types.contains(name))
            || ty.own.iter().any(|&at| self.unseen.is_about(project, at))
            || self.has_all(project, &ty, traits)
    }
}
