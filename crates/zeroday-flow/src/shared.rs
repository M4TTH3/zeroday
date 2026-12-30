//! Finds the types that can change without `mut`, such as a struct with a `Mutex`,
//! and the methods that lend out a part of a value.

use std::collections::{HashMap, HashSet};

use rayon::prelude::*;
use zeroday_ast::{File, Kind, NodeId, Place, Project, Span, Tree, Type};

use crate::library;

/// What the project's own code can change without saying so.
#[derive(Debug, Default)]
pub struct SharedTypes {
    /// The types that have something like a `Mutex` in them, also inside another
    /// type.
    types: HashSet<String>,
    /// The types that can have a reference in them, or something else that we do not know.
    open: HashSet<String>,
    /// Those of them that surely have a reference.
    borrowing: HashSet<String>,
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
        let (mut shared, mut open, mut borrowing) = (Vec::new(), Vec::new(), Vec::new());
        for ty in &types {
            // What is in a `T` is written where the type is used.
            let is_parameter = |name: &str| name.starts_with('<') && name.ends_with('>');
            let is_plain = |field: &&String| is_parameter(field) || is_plain(project, field);
            if ty.has_reference || !ty.fields.iter().all(is_plain) {
                open.extend(ty.names);
            }
            if ty.has_reference {
                borrowing.extend(ty.names);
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
            borrowing: with_users(borrowing, &users),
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

    /// Whether only the project's own methods can change a value, because it is not `mut` and
    /// there is no `Mutex` or anything else from a library around it. That is so for the `api`
    /// in `run(api, name)`, if it is an `Arc<Api>`. If we cannot read `run`, it still cannot
    /// write the name into the `Api`.
    pub fn only_changes_itself(&self, project: &Project, value: Place) -> bool {
        /// How often a value can be another one, as in `let api = state.api.clone()`.
        const MAX_STEPS: usize = 50;

        let file = project.file(value.file);
        let tree = &file.tree;
        // Whether we still have to look at the type.
        let mut todo = vec![(value.node, true)];
        for _ in 0..MAX_STEPS {
            let Some((node, has_new_type)) = todo.pop() else {
                return true;
            };
            match tree.kind(node) {
                Kind::Literal(_) => continue,
                &Kind::Borrow { value, mutable } if !mutable => {
                    todo.push((value, has_new_type));
                    continue;
                }
                // `Actor::Guest(name)` of your own.
                Kind::Call { callee, args } if is_own_case(project, file, *callee) => {
                    todo.extend(args.iter().map(|&arg| (arg, true)));
                    continue;
                }
                _ => {}
            }
            if has_new_type
                && !project
                    .type_of(Place { node, ..value })
                    .is_some_and(|ty| is_closed(project, &ty))
            {
                return false;
            }
            let next = match tree.kind(node) {
                &Kind::Field { of, .. } => of,
                &Kind::OrReturn { value } | &Kind::Await { value } => value,
                Kind::MethodCall { receiver, .. } if is_another_way(file, node) => *receiver,
                Kind::Call { args, .. } if is_another_way(file, node) && args.len() == 1 => args[0],
                Kind::Call { .. } | Kind::MethodCall { .. } => {
                    let name = tree.kind(tree.name_node(node)).name();
                    let name = name.map_or("", |name| tree.text(name));
                    let ty = project.type_of(Place { node, ..value });
                    // `Worker::new(&mut list)` still changes the list.
                    let borrows = ty.is_none_or(|ty| {
                        let mut parts = ty.with_parts();
                        parts.any(|part| self.borrowing.contains(&part.name))
                    });
                    if borrows || library::gives_a_part(name) || self.lends(name) {
                        return false;
                    }
                    let place = Place { node, ..value };
                    let mut names = project.full_names(place).into_iter();
                    match tree.kind(node) {
                        _ if names.any(|name| project.is_own(&name))
                            || project
                                .known_method(place)
                                .is_some_and(|own| !own.is_empty()) =>
                        {
                            continue;
                        }
                        // `api.lock().unwrap()` is still a part of the `api`.
                        Kind::MethodCall { receiver, .. } if library::keeps_fields(name) => {
                            *receiver
                        }
                        _ => return false,
                    }
                }
                Kind::Path { .. } => match made_of(file, node) {
                    Some(Some(value)) => value,
                    Some(None) => continue,
                    None => return false,
                },
                _ => return false,
            };
            todo.push((next, false));
        }
        false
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

/// Whether nothing but its own methods can change a value of this type without `mut`.
fn is_closed(project: &Project, ty: &Type) -> bool {
    let is_shared = |name: &str| library::is_shared(name.rsplit("::").next().unwrap_or(name));
    let is_pointer = |ty: &Type| ty.with_target().nth(1).is_some();
    ty.with_parts().all(|ty| {
        let is_known = project.is_own(&ty.name) || library::is_well_known(&ty.name);
        (is_known || is_pointer(ty)) && !is_shared(&ty.name)
    })
}

/// Whether some code is the name of a type or case of the project, as in `Actor::Guest(name)`.
fn is_own_case(project: &Project, file: &File, callee: NodeId) -> bool {
    let mut names = file.names.globals(callee).iter().peekable();
    names.peek().is_some()
        && names.all(|name| {
            let last = name.rsplit("::").next().unwrap_or(name);
            project.is_own(name) && last.starts_with(char::is_uppercase)
        })
}

/// For a variable, the code that its value comes from, or `Some(None)` if that is a caller.
/// `None` if the variable can change, or if we do not know.
fn made_of(file: &File, path: NodeId) -> Option<Option<NodeId>> {
    let tree = &file.tree;
    let Some(variable) = file.names.variable(path) else {
        // A `static` cannot be `mut` without `unsafe`.
        return Some(None);
    };
    let binding = file.names.created_at(variable);
    if !matches!(tree.kind(binding), Kind::Binding { mutable: false, .. }) {
        return None;
    }
    match tree.around(binding).next().map(|id| tree.kind(id)) {
        Some(&Kind::Param {
            ty: Some(ty),
            mutable: false,
            ..
        }) => {
            let mut words = tree.tokens(tree.node(ty).span).iter();
            words.all(|&word| tree.text(word) != "mut").then_some(None)
        }
        Some(&Kind::Param {
            ty: None,
            mutable: false,
            pattern,
        }) if tree.text(tree.node(pattern).span) == "self" => Some(None),
        Some(&Kind::Let {
            value: Some(value), ..
        }) => Some(Some(value)),
        _ => None,
    }
}

/// Whether this is something like `api.clone()` or `Arc::clone(&api)`.
fn is_another_way(file: &File, call: NodeId) -> bool {
    let tree = &file.tree;
    let name = tree.kind(tree.name_node(call)).name();
    name.is_some_and(|name| library::is_same_place(tree.text(name)))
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
