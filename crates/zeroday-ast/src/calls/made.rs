//! The functions that the project's own macros make.
//!
//! With `macro_rules! make { ($name:ident) => { fn $name() {} } }`, a `make!(save);` gives its
//! module a function `save`. The names in a file do not know that, because the macro can be in
//! another one. So this is for the calls that go nowhere else.

use std::collections::HashMap;

use rayon::prelude::*;

use super::MAX_TARGETS;
use super::macros::has_one_rule;
use crate::for_others::modules_of;
use crate::names::join;
use crate::project::{File, FileId, Place, Project};
use crate::{Kind, NodeId, Tree};

/// How many functions we look at in one file, for all macros that it uses. Real files have a
/// few, and somebody can use a very large macro thousands of times.
const MAX_IN_FILE: usize = 10_000;

/// How many `use checks::*` of one module we look into.
const MAX_STARS: usize = 100;

/// Every function that a macro makes, where the macro is used.
#[derive(Debug, Default)]
pub(super) struct Made {
    /// By where they are and their own name.
    functions: HashMap<(Home, String), Functions>,
    /// The names that a function only gets where the macro is used, as with `fn $name()`.
    given: HashMap<String, Vec<Place>>,
    /// For each module, those that it gets everything from, as with `use checks::*`.
    stars: HashMap<String, Vec<String>>,
}

/// Where a function belongs to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Home {
    /// A module or a type, by its full name.
    Named(String),
    /// A function, if the `make!()` is in there. Only the code in it can use what that makes.
    Function(Place),
}

/// The functions with one name in one home. There can be several, for example one for each
/// system.
#[derive(Debug, Default)]
pub(super) struct Functions {
    /// Where they are, in the `macro_rules`.
    pub places: Vec<Place>,
    /// Whether one of them could be missing, or have another name.
    pub is_unsure: bool,
}

/// One function that a file gets from a macro.
struct One {
    home: Home,
    name: String,
    function: Place,
    is_given: bool,
    is_sure: bool,
}

/// A function in the code of a `macro_rules`.
struct InMacro {
    node: NodeId,
    /// For a method, the type in `impl $ty { .. }`.
    ty: Option<NodeId>,
}

/// What we know about a `macro_rules` that makes functions.
struct Maker {
    functions: Vec<InMacro>,
    /// Whether it always makes the same ones.
    has_one_rule: bool,
    /// Whether several are like `fn $name()`. Then any of them can have a name that it gets.
    has_several_names: bool,
}

impl Made {
    pub fn of(project: &Project) -> Self {
        let mut makers = HashMap::new();
        for &at in project.all_macros().flat_map(|(_, places)| places) {
            let tree = &project.file(at.file).tree;
            let functions = functions_in(tree, at.node);
            if functions.is_empty() {
                continue;
            }
            let is_given = |one: &&InMacro| name_of(tree, one.node).starts_with('$');
            let maker = Maker {
                has_one_rule: has_one_rule(tree, at.node),
                has_several_names: functions.iter().filter(is_given).count() > 1,
                functions,
            };
            makers.insert(at, maker);
        }
        let mut made = Made::default();
        if makers.is_empty() {
            return made;
        }
        let files: Vec<FileId> = project.files().map(|(id, _)| id).collect();
        let files = files.par_iter();
        let files = files.map(|&id| (made_in(project, id, &makers), stars_in(project.file(id))));
        for (functions, stars) in files.collect::<Vec<_>>() {
            for one in functions {
                if one.is_given {
                    add(
                        made.given.entry(one.name.clone()).or_default(),
                        one.function,
                    );
                }
                let same = made.functions.entry((one.home, one.name)).or_default();
                add(&mut same.places, one.function);
                same.is_unsure |= !one.is_sure;
            }
            for (module, others) in stars {
                let all = made.stars.entry(module).or_default();
                all.extend(others.iter().cloned());
                all.truncate(MAX_STARS);
            }
        }
        made
    }

    /// Every name that a function only gets where the macro is used, with these functions.
    pub fn given_names(&self) -> impl Iterator<Item = (&str, &[Place])> {
        let given = self.given.iter();
        given.map(|(name, places)| (name.as_str(), places.as_slice()))
    }

    /// The functions with one of these full names that some code can use.
    pub fn find(&self, project: &Project, at: Place, names: &[String]) -> Functions {
        let mut found = Functions::default();
        if self.functions.is_empty() {
            return found;
        }
        let file = project.file(at.file);
        for full in names {
            let mut homes = Vec::new();
            let name = match full.rsplit_once("::") {
                Some((owner, name)) => {
                    homes.push(Home::Named(owner.to_owned()));
                    name
                }
                None => {
                    let around = file
                        .tree
                        .around(at.node)
                        .filter(|&id| is_function(&file.tree, id));
                    homes.extend(around.map(|node| Home::Function(Place { node, ..at })));
                    for module in modules_of(file, at.node) {
                        homes.push(Home::Named(module.to_owned()));
                        let stars = self.stars.get(module).into_iter().flatten();
                        homes.extend(stars.cloned().map(Home::Named));
                    }
                    full
                }
            };
            let homes = homes.into_iter().map(|home| (home, name.to_owned()));
            for same in homes.filter_map(|key| self.functions.get(&key)) {
                same.places
                    .iter()
                    .for_each(|&at| add(&mut found.places, at));
                found.is_unsure |= same.is_unsure;
            }
        }
        found
    }
}

/// One more than the most that a call can go to is enough to see that there are too many.
fn add(places: &mut Vec<Place>, place: Place) {
    if places.len() <= MAX_TARGETS && !places.contains(&place) {
        places.push(place);
    }
}

fn is_function(tree: &Tree, id: NodeId) -> bool {
    matches!(tree.kind(id), Kind::Function { .. })
}

/// The functions and methods that a `macro_rules` makes. Has none inside of another function or
/// module, and none of a trait, because [`Calls`](super::Calls) finds those by the trait.
fn functions_in(tree: &Tree, definition: NodeId) -> Vec<InMacro> {
    let mut found = Vec::new();
    let mut todo = vec![(definition, None)];
    while let Some((node, ty)) = todo.pop() {
        let ty = match *tree.kind(node) {
            Kind::Function { body: Some(_), .. } => {
                found.push(InMacro { node, ty });
                continue;
            }
            Kind::Impl {
                target,
                interface: None,
                ..
            } => Some(target),
            Kind::Function { .. }
            | Kind::Impl { .. }
            | Kind::Interface { .. }
            | Kind::Module { .. } => continue,
            _ => ty,
        };
        tree.each_child(node, &mut |child| todo.push((child, ty)));
    }
    found
}

/// For each module in a file, the modules in its `use checks::*`.
fn stars_in(file: &File) -> Vec<(String, &[String])> {
    let is_star = |&id: &NodeId| matches!(file.tree.kind(id), Kind::Import { star: true, .. });
    let stars = file.tree.nodes().filter(is_star);
    let found = stars.flat_map(|id| {
        let others = file.names.globals(id);
        let modules = modules_of(file, id).into_iter();
        modules.map(move |module| (module.to_owned(), others))
    });
    found.collect()
}

/// The functions that a file gets from macros.
fn made_in(project: &Project, id: FileId, makers: &HashMap<Place, Maker>) -> Vec<One> {
    let file = project.file(id);
    let tree = &file.tree;
    let mut found = Vec::new();
    let mut left = MAX_IN_FILE;
    for node in tree.nodes() {
        let Kind::Macro { path, args } = tree.kind(node) else {
            continue;
        };
        let name = Place {
            file: id,
            node: *path,
        };
        let definitions = project.macro_definitions(name);
        if !definitions.iter().any(|at| makers.contains_key(at)) {
            continue;
        }
        // `make!(save, User)` gives names to what the macro makes.
        let is_name = |arg: &&NodeId| matches!(tree.kind(**arg), Kind::Path { .. });
        let given: Vec<NodeId> = args.iter().filter(is_name).copied().collect();
        let types = given.iter().flat_map(|&arg| file.names.globals(arg));
        let types: Vec<String> = types.cloned().collect();
        let named = |names: &[String]| names.iter().cloned().map(Home::Named).collect();
        let is_home = |&id: &NodeId| {
            let kind = tree.kind(id);
            is_function(tree, id) || matches!(kind, Kind::Impl { .. } | Kind::Interface { .. })
        };
        let around = tree.around(node).find(is_home);
        let here = match around {
            // `impl Store { make!(save); }` gives the `Store` a method.
            Some(node) if !is_function(tree, node) => {
                named(file.names.globals(match tree.kind(node) {
                    Kind::Impl { target, .. } => *target,
                    _ => node,
                }))
            }
            Some(node) => vec![Home::Function(Place { file: id, node })],
            None => {
                let modules = modules_of(file, node).into_iter();
                modules.map(|name| Home::Named(name.to_owned())).collect()
            }
        };
        let is_in_macro = tree.around(node).any(|id| is_macro_rules(tree, id));
        for at in &definitions {
            let Some(maker) = makers.get(at) else {
                continue;
            };
            let other = project.file(at.file);
            let is_sure = maker.has_one_rule && definitions.len() == 1 && !is_in_macro;
            for one in &maker.functions {
                let own = name_of(&other.tree, one.node);
                let is_given = own.starts_with('$');
                let names: Vec<&str> = match is_given {
                    true => given
                        .iter()
                        .map(|&arg| tree.text(tree.node(arg).span))
                        .collect(),
                    false => vec![own],
                };
                let homes = match one.ty {
                    None => here.clone(),
                    Some(ty) => {
                        let is_type_given =
                            other.tree.text(other.tree.node(ty).span).starts_with('$');
                        let types = match is_type_given {
                            true => &types[..],
                            false => other.names.globals(ty),
                        };
                        let mut homes: Vec<Home> = named(types);
                        homes.extend(made_here(types, &here));
                        homes
                    }
                };
                let Some(rest) = left.checked_sub(1 + names.len() * homes.len()) else {
                    return found;
                };
                left = rest;
                for home in &homes {
                    found.extend(names.iter().map(|&name| One {
                        home: home.clone(),
                        name: name.to_owned(),
                        function: Place {
                            file: at.file,
                            node: one.node,
                        },
                        is_given,
                        is_sure: is_sure && !(is_given && maker.has_several_names),
                    }));
                }
            }
        }
    }
    found
}

/// The full names of types that the macro makes too, where it is used. Before that, they only
/// have their own name.
fn made_here(types: &[String], here: &[Home]) -> Vec<Home> {
    let alone = types.iter().filter(|name| !name.contains("::"));
    let full = alone.flat_map(|name| {
        here.iter().filter_map(move |home| match home {
            Home::Named(module) => Some(Home::Named(join(module, &[name]))),
            Home::Function(_) => None,
        })
    });
    full.collect()
}

/// The name of a function, which is something like `$name` if the macro gets it.
fn name_of(tree: &Tree, function: NodeId) -> &str {
    let name = tree.kind(function).name();
    name.map_or("", |name| tree.text(name))
}

fn is_macro_rules(tree: &Tree, id: NodeId) -> bool {
    matches!(tree.kind(id), Kind::Other { name, .. } if *name == "macro_rules")
}
