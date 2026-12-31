//! Where an `impl` can be that we do not see: in a macro, in what an attribute writes, or in code
//! that we do not have.
//!
//! A macro of others only knows the names that somebody gives to it. So for `other::make!(Small,
//! Big)`, [`Project::is_in_a_macro`] says that every type can be `Small`. That is also why
//! `#[other::page] struct Page;` changes nothing. A macro of the project can know the trait by
//! itself, so then a type can have all of them.
//!
//! [`Project::is_in_a_macro`]: crate::Project::is_in_a_macro

use std::collections::{HashMap, HashSet};

use rayon::prelude::*;

use super::MAX_ROUNDS;
use crate::project::{File, FileId, Place, Project};
use crate::tree::Why;
use crate::{Kind, NodeId, Span, Tree, std_names};

/// Macros of libraries that write no `impl` for what is in them.
const HARMLESS: &[&str] = &["lazy_static"];

/// Attributes on a trait, an `impl` or a module that write no other `impl`.
const NOTES: &[&str] = &[
    "allow",
    "async_trait",
    "automock",
    "cfg",
    "cfg_attr",
    "deny",
    "deprecated",
    "doc",
    "expect",
    "forbid",
    "macro_use",
    "must_use",
    "on_unimplemented",
    "path",
    "serde",
    "skip",
    "warn",
];

/// See the top of this file.
#[derive(Debug, Default)]
pub(super) struct Unseen {
    /// The last names of types that can have any trait.
    pub types: HashSet<String>,
    /// The last names of traits that any type can have.
    pub traits: HashSet<String>,
    /// The packages with code that we do not have. It can be about everything in there.
    packages: HashSet<Option<usize>>,
    /// Whether it can be about something like `[u8]`.
    pub has_unnamed: bool,
}

/// What a macro can write.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Writes {
    /// Nothing that we do not see.
    Nothing,
    /// An `impl` with only the names that somebody gives to it.
    WhatItGets,
    /// Any `impl`.
    Anything,
}

/// The macros of the project, with what each can write.
struct Macros<'a> {
    /// The names of those that are written in Rust, as with `#[proc_macro_derive(Little)]`.
    in_rust: HashSet<&'a str>,
    /// The `macro_rules`.
    by_rules: HashMap<Place, Writes>,
}

impl<'a> Macros<'a> {
    fn of(project: &'a Project) -> Self {
        let mut macros = Macros {
            in_rust: macros_in_rust(project),
            by_rules: HashMap::new(),
        };
        let all: HashSet<Place> = project
            .all_macros()
            .flat_map(|(_, all)| all)
            .copied()
            .collect();
        let all: Vec<Place> = all.into_iter().collect();
        let found = all.par_iter().map(|&at| (at, macros.in_rules(project, at)));
        let mut uses: Vec<(Place, Vec<Place>)> = Vec::new();
        for (at, (writes, used)) in found.collect::<Vec<_>>() {
            macros.by_rules.insert(at, writes);
            uses.push((at, used));
        }
        // One can use another one.
        for round in 0..=MAX_ROUNDS {
            let mut is_done = true;
            for (at, used) in &uses {
                let most = used.iter().map(|used| macros.by_rules[used]).max();
                let most = match round {
                    MAX_ROUNDS if !used.is_empty() => Writes::Anything,
                    _ => most.unwrap_or(Writes::Nothing),
                };
                if most > macros.by_rules[at] {
                    macros.by_rules.insert(*at, most);
                    is_done = false;
                }
            }
            if is_done {
                break;
            }
        }
        macros
    }

    /// What one `macro_rules` writes by itself, and the other ones of the project that it uses.
    fn in_rules(&self, project: &Project, at: Place) -> (Writes, Vec<Place>) {
        let file = project.file(at.file);
        let tree = &file.tree;
        let span = tree.node(at.node).span;
        // The tree does not have all of it, such as the attribute in `#[own::audited] $($item)*`.
        let mut words = tree.tokens(span).iter();
        let has_own = words.any(|&word| self.in_rust.contains(tree.text(word)));
        // An `impl $of for $ty` is too special to read.
        let is_unread = || file.unread.iter().any(|unread| span.contains(unread.span));
        let mut writes = match has_own || is_unread() {
            true => Writes::Anything,
            false => Writes::Nothing,
        };
        let mut used = Vec::new();
        for node in tree.inside(at.node) {
            if let Kind::Macro { path, .. } = *tree.kind(node) {
                let name = Place { node: path, ..at };
                let own = project.macro_definitions(name);
                match own.is_empty() {
                    true => writes = writes.max(self.writes(project, name)),
                    false => used.extend(own),
                }
            }
        }
        (writes, used)
    }

    /// What the macro with this name can write.
    fn writes(&self, project: &Project, name: Place) -> Writes {
        let file = project.file(name.file);
        let last = file.tree.kind(name.node).name();
        let last = last.map_or("", |last| file.tree.text(last));
        if HARMLESS.contains(&last) || std_names::is_always_there(&format!("{last}!")) {
            return Writes::Nothing;
        }
        let own = project.macro_definitions(name);
        match own.iter().filter_map(|at| self.by_rules.get(at)).max() {
            Some(&writes) => writes,
            None if self.is_in_rust(project, file, name.node) => Writes::Anything,
            None => Writes::WhatItGets,
        }
    }

    /// Whether some code names a macro of the project that is written in Rust.
    fn is_in_rust(&self, project: &Project, file: &File, name: NodeId) -> bool {
        let last = file.tree.kind(name).name();
        let mut names = file.names.globals(name).iter();
        last.is_some_and(|last| self.in_rust.contains(file.tree.text(last)))
            || names.any(|name| project.is_own(name))
    }

    /// Whether a macro of the project gets all of an item, as with `#[own::audited] impl Page`.
    fn changes(&self, project: &Project, file: &File, item: NodeId) -> bool {
        let tree = &file.tree;
        let is_item = matches!(
            tree.kind(item),
            Kind::Function { .. }
                | Kind::Impl { .. }
                | Kind::Interface { .. }
                | Kind::Module { .. }
                | Kind::TypeDef { .. }
        );
        if !is_item {
            return false;
        }
        let names = tree.attributes(item).into_iter();
        let names = names.map(|id| tree.name_node(id));
        let mut names = names.chain(tree.derived(item));
        names.any(|name| self.is_in_rust(project, file, name))
    }
}

/// What one file is searched with.
struct Search<'a> {
    project: &'a Project,
    macros: Macros<'a>,
    /// The last names of the types and traits that this is about.
    types: &'a HashSet<&'a str>,
    traits: &'a HashSet<&'a str>,
    others: &'a OtherNames<'a>,
}

impl Search<'_> {
    fn in_file(&self, id: FileId, file: &File) -> Unseen {
        let tree = &file.tree;
        let mut found = Unseen::default();
        for node in tree.nodes() {
            if self.macros.changes(self.project, file, node) {
                found.add_types(self.names_in(tree, tree.with_attributes(node)));
            }
            let Kind::Macro { path, .. } = *tree.kind(node) else {
                continue;
            };
            let writes = self.macros.writes(
                self.project,
                Place {
                    file: id,
                    node: path,
                },
            );
            let span = tree.node(node).span;
            let names = self.names_in(tree, span);
            // In a function, there are many such as `info!("{}", Page::new())`.
            let has_trait = || names.iter().any(|name| self.traits.contains(name));
            if writes == Writes::Anything
                || writes == Writes::WhatItGets && (!is_in_code(tree, node) || has_trait())
            {
                found.has_unnamed |= has_unnamed(tree, span);
                found.add_types(names);
            }
        }
        for unread in &file.unread {
            let node = tree.node_at(unread.span);
            match unread.why {
                Why::NotFound | Why::OtherFile => {
                    if !is_in_code(tree, node) {
                        found.packages.extend(&file.packages);
                    }
                }
                _ => {
                    // With `impl Small for ) Page {}`, only the `for )` is missing.
                    let is_impl = matches!(tree.kind(node), Kind::Impl { .. });
                    let code = if is_impl {
                        tree.node(node).span
                    } else {
                        unread.span
                    };
                    let names = self.names_in(tree, code);
                    found
                        .traits
                        .extend(names.iter().map(|&name| name.to_owned()));
                    found.add_types(names);
                }
            }
        }
        found
    }

    /// The names in some code that we know.
    fn names_in<'t>(&self, tree: &'t Tree, code: Span) -> Vec<&'t str> {
        let words = tree.tokens(code).iter().map(|&word| tree.text(word));
        let known = words.filter(|word| {
            self.types.contains(word)
                || self.traits.contains(word)
                || self.others.contains_key(word)
        });
        known.collect()
    }
}

impl Unseen {
    /// Finds them for these last names of types and traits.
    pub fn of(project: &Project, types: &HashSet<&str>, traits: &HashSet<&str>) -> Self {
        let others = &other_names(project);
        let search = Search {
            project,
            macros: Macros::of(project),
            types,
            traits,
            others,
        };
        let files: Vec<_> = project.files().collect();
        let found = files.par_iter().map(|&(id, file)| search.in_file(id, file));
        let mut all = Unseen::default();
        for found in found.collect::<Vec<_>>() {
            all.types.extend(found.types);
            all.traits.extend(found.traits);
            all.packages.extend(found.packages);
            all.has_unnamed |= found.has_unnamed;
        }
        all.traits.extend(project.names_in_macros().iter().cloned());
        add_others(&mut all.types, others);
        add_others(&mut all.traits, others);
        all
    }

    fn add_types(&mut self, words: Vec<&str>) {
        self.types.extend(words.into_iter().map(str::to_owned));
    }

    /// Whether somebody may write an `impl` for all that is in the package of this.
    pub fn is_about(&self, project: &Project, definition: Place) -> bool {
        let mut packages = project.file(definition.file).packages.iter();
        packages.any(|package| self.packages.contains(package))
    }
}

/// Whether something else can come out of a trait or an `impl` than what is written, as for the
/// `name` in `#[duplicate_item(name; [Page] [User])] impl Small for name {}`.
pub(super) fn can_change(tree: &Tree, item: NodeId) -> bool {
    let is_note = |id: NodeId| {
        let name = tree.kind(tree.name_node(id)).name();
        name.is_some_and(|name| NOTES.contains(&tree.text(name)))
    };
    !tree.attributes(item).into_iter().all(is_note)
}

/// The names of the macros of the project that are written in Rust.
fn macros_in_rust(project: &Project) -> HashSet<&str> {
    let mut found = HashSet::new();
    for (_, file) in project.files() {
        let tree = &file.tree;
        let text = |node| tree.kind(node).name().map(|name| tree.text(name));
        for &node in file.names.definitions() {
            for &attribute in tree.extra(node) {
                let Kind::Attribute { path, args } = tree.kind(attribute) else {
                    continue;
                };
                match text(*path) {
                    // The first one in `proc_macro_derive(Little, attributes(little))`.
                    Some("proc_macro_derive") => {
                        found.extend(args.first().and_then(|&id| text(id)))
                    }
                    Some("proc_macro" | "proc_macro_attribute") => found.extend(text(node)),
                    _ => {}
                }
            }
        }
    }
    found
}

/// Other names of types and traits, each with the names in what it stands for. That is for
/// `type Main = Page<User>` and `use a::Page as Main`.
type OtherNames<'a> = HashMap<&'a str, Vec<&'a str>>;

fn other_names(project: &Project) -> OtherNames<'_> {
    let mut others = OtherNames::new();
    for (_, file) in project.files() {
        let tree = &file.tree;
        for &node in file.names.imports().iter().chain(file.names.definitions()) {
            let (name, span) = match tree.kind(node) {
                Kind::Import {
                    path,
                    alias: Some(alias),
                    ..
                } => (*alias, path.last().copied()),
                Kind::TypeAlias { name, ty, .. } => (*name, Some(tree.node(*ty).span)),
                _ => continue,
            };
            let words = span.into_iter().flat_map(|span| tree.tokens(span));
            let words = words.map(|&word| tree.text(word));
            others.entry(tree.text(name)).or_default().extend(words);
        }
    }
    others
}

fn add_others(names: &mut HashSet<String>, others: &OtherNames) {
    let mut todo: Vec<&str> = Vec::new();
    for (name, stands_for) in others {
        if names.contains(*name) {
            todo.extend(stands_for);
        }
    }
    while let Some(name) = todo.pop() {
        if names.insert(name.to_owned()) {
            todo.extend(others.get(name).into_iter().flatten());
        }
    }
}

fn is_in_code(tree: &Tree, node: NodeId) -> bool {
    let is_code = |id: NodeId| matches!(tree.kind(id), Kind::Function { .. } | Kind::Global { .. });
    tree.around(node).any(is_code)
}

/// Whether a macro gets something that can be a type without a name, such as `[u8]`.
fn has_unnamed(tree: &Tree, call: Span) -> bool {
    let words = tree.tokens(call).iter().map(|&word| tree.text(word));
    let words = words.skip_while(|word| !matches!(*word, "(" | "[" | "{"));
    words.skip(1).any(|word| matches!(word, "(" | "[" | "&"))
}
