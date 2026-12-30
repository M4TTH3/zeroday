//! Finds the types that can change without `mut`, such as a struct with a `Mutex`,
//! and the methods that lend out a part of a value.

use std::collections::{HashMap, HashSet};

use rayon::prelude::*;
use zeroday_ast::{File, Kind, NodeId, Place, Project, Span, Tree};

use crate::library;

/// What the project's own code can change without saying so.
#[derive(Debug, Default)]
pub struct SharedTypes {
    /// The types that have something like a `Mutex` in them, also inside another
    /// type.
    types: HashSet<String>,
    /// The types that can have a reference in them, or something else that we do not know.
    open: HashSet<String>,
    /// The names of methods such as `fn part(&mut self) -> &mut Part`.
    lenders: HashSet<String>,
}

/// A type of the project, with the names of all types in it.
struct Definition<'a> {
    names: &'a [String],
    fields: Vec<&'a String>,
    has_reference: bool,
}

impl SharedTypes {
    pub fn of(project: &Project) -> Self {
        let files: Vec<_> = project.files().collect();
        let types = files
            .par_iter()
            .flat_map_iter(|&(_, file)| definitions(file));
        let types: Vec<Definition> = types.collect();
        let mut users: HashMap<&str, Vec<&String>> = HashMap::new();
        let (mut shared, mut open) = (Vec::new(), Vec::new());
        for ty in &types {
            // What is in a `T` is written where the type is used.
            let is_parameter = |name: &str| name.starts_with('<') && name.ends_with('>');
            let is_plain = |field: &&String| is_parameter(field) || is_plain(project, field);
            if ty.has_reference || !ty.fields.iter().all(is_plain) {
                open.extend(ty.names);
            }
            for field in &ty.fields {
                let last = field.rsplit("::").next().unwrap_or(field);
                if library::is_shared(last) {
                    shared.extend(ty.names);
                }
                if project.is_own(field) {
                    users.entry(field).or_default().extend(ty.names);
                }
            }
        }
        SharedTypes {
            types: with_users(shared, &users),
            open: with_users(open, &users),
            lenders: files
                .par_iter()
                .flat_map_iter(|(_, file)| lenders(file))
                .collect(),
        }
    }

    /// Whether what a function of the project gives back surely is no part of its inputs. That
    /// is so for `-> Vec<Row>`, but not for `-> &mut Row`, `-> T` or an `Arc<Mutex<Row>>`.
    pub fn gives_a_new_one(&self, project: &Project, function: Place) -> bool {
        let file = project.file(function.file);
        let tree = &file.tree;
        let Kind::Function {
            name,
            result: Some(result),
            ..
        } = *tree.kind(function.node)
        else {
            return false;
        };
        let words = tree.tokens(Span {
            start: name.end,
            end: tree.node(result).span.start,
        });
        let arrow = words.iter().rfind(|&&word| tree.text(word) == "->");
        let start = arrow.map_or(name.end, |arrow| arrow.end);
        self.is_new(project, file, result, start)
            && (!has_word(tree, result, "Self") || self.is_own_type_new(project, function))
    }

    /// The same for the `Self` of a function. In `impl<T> Page<T>` it can have anything in it.
    fn is_own_type_new(&self, project: &Project, function: Place) -> bool {
        let file = project.file(function.file);
        let parent = file.tree.node(function.node).parent;
        match parent.map(|parent| file.tree.kind(parent)) {
            Some(&Kind::Impl {
                target, interface, ..
            }) => {
                let start = match interface {
                    Some(interface) => file.tree.node(interface).span.end,
                    None => file.tree.node(target).span.start,
                };
                self.is_new(project, file, target, start)
            }
            _ => false,
        }
    }

    /// Whether nothing in a type can be a part of something else. Its code begins at `start`,
    /// because a `&mut` is not a part of the type.
    fn is_new(&self, project: &Project, file: &File, ty: NodeId, start: u32) -> bool {
        let tree = &file.tree;
        let end = tree.node(ty).span.end;
        let mut names = tree.inside(ty).filter_map(|id| match tree.kind(id) {
            Kind::NamedType { .. } => Some(file.names.globals(id)),
            _ => None,
        });
        let is_new = |name: &String| is_plain(project, name) && !self.open.contains(name);
        !has_reference(tree, tree.tokens(Span { start, end }))
            && names.all(|names| !names.is_empty() && names.iter().all(is_new))
    }

    /// Whether a method gives something that is still a part of its value.
    pub fn lends(&self, method: &str) -> bool {
        self.lenders.contains(method)
    }

    /// Whether a value can be changed by a function that only gets `&value`.
    pub fn has(&self, project: &Project, value: Place) -> bool {
        let ty = project.type_of(value);
        ty.is_some_and(|ty| {
            ty.with_target().any(|ty| {
                let last = ty.name.rsplit("::").next().unwrap_or(&ty.name);
                self.types.contains(&ty.name) || library::is_shared(last)
            })
        })
    }
}

/// The functions that give back a `&mut Part` or something like `Part<'_>`.
fn lenders(file: &File) -> impl Iterator<Item = String> {
    file.names.definitions().iter().filter_map(|&node| {
        let Kind::Function { name, result, .. } = file.tree.kind(node) else {
            return None;
        };
        // The `&mut` is not a part of the type.
        let (start, end) = (
            name.end as usize,
            file.tree.node((*result)?).span.end as usize,
        );
        let head = file.tree.source().get(start..end)?;
        let result = head.rsplit("->").next()?;
        let is_it = result.contains("mut ") || result.contains("<'");
        is_it.then(|| file.tree.text(*name).to_owned())
    })
}

/// The types that a file defines.
fn definitions(file: &File) -> impl Iterator<Item = Definition<'_>> {
    let tree = &file.tree;
    file.names.definitions().iter().filter_map(move |&node| {
        if !matches!(
            tree.kind(node),
            Kind::TypeDef { .. } | Kind::TypeAlias { .. }
        ) {
            return None;
        }
        let types = tree
            .inside(node)
            .filter(|&id| matches!(tree.kind(id), Kind::NamedType { .. }));
        Some(Definition {
            names: file.names.globals(tree.name_node(node)),
            fields: types.flat_map(|id| file.names.globals(id)).collect(),
            has_reference: has_reference(tree, tree.tokens(tree.node(node).span)),
        })
    })
}

/// These types, and every type that has one of them in it.
fn with_users<'a>(
    mut types: Vec<&'a String>,
    users: &HashMap<&str, Vec<&'a String>>,
) -> HashSet<String> {
    let mut found = HashSet::new();
    while let Some(name) = types.pop() {
        if found.insert(name.clone()) {
            types.extend(users.get(name.as_str()).into_iter().flatten());
        }
    }
    found
}

/// Whether a word is in the code of a type.
fn has_word(tree: &Tree, ty: NodeId, word: &str) -> bool {
    let mut words = tree.tokens(tree.node(ty).span).iter();
    words.any(|&other| tree.text(other) == word)
}

/// Whether the code of a type can stand for a reference to something else. A macro such as
/// `part!(Row)` can.
fn has_reference(tree: &Tree, words: &[Span]) -> bool {
    let text = |at: usize| words.get(at).map(|&word| tree.text(word));
    (0..words.len()).any(|at| match text(at) {
        // Nobody can change a `&'static str`.
        Some("&") => text(at + 1) != Some("'static") || text(at + 2) == Some("mut"),
        Some("&&" | "*" | "!" | "dyn" | "fn" | "impl") => true,
        Some(word) => word.starts_with('\'') && word != "'static",
        None => false,
    })
}

/// Whether we know what is in a type. It is one of the project, or one that only has what is
/// written in its brackets.
fn is_plain(project: &Project, name: &str) -> bool {
    if project.is_own(name) {
        return !project.defined(name).is_empty();
    }
    let last = name.rsplit("::").next().unwrap_or(name);
    library::is_a_plain_container(last)
        || library::cannot_hold_text(name)
        || matches!(
            last,
            "Box" | "Bytes" | "Error" | "Option" | "Result" | "str"
        )
        || matches!(
            name,
            "serde_json::Map" | "serde_json::Value" | "serde_yaml::Value" | "toml::Value"
        )
}
