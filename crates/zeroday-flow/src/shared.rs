//! Finds the types that can change without `mut`, such as a struct with a `Mutex`,
//! and the methods that lend out a part of a value.

use std::collections::{HashMap, HashSet};

use rayon::prelude::*;
use zeroday_ast::{CallFact, File, Kind, NodeId, Place, Project, Span, Tree, Type, TypeFact};

use crate::library;

/// How many types can be in each other. Real code has a few.
const MAX_TYPES: usize = 20;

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
    /// Those of `types` that code of others can call, as after `impl Visitor for Page`.
    called_by_others: HashSet<String>,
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
                if library::is_shared(project.libraries(), last) {
                    shared.extend(ty.names);
                }
                if project.is_own(field) {
                    users.entry(field).or_default().extend(ty.names);
                }
            }
        }
        let types = with_users(shared, &users);
        let called = files
            .par_iter()
            .flat_map_iter(|&(_, file)| called_by_others(project, file));
        let called = called.filter(|name| types.contains(*name));
        SharedTypes {
            called_by_others: called.cloned().collect(),
            types,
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
            Kind::NamedType { .. } if !is_fixed_text(tree, id) => Some(file.names.globals(id)),
            _ => None,
        });
        let is_new = |name: &String| is_plain(project, name) && !self.open.contains(name);
        !has_reference(tree, tree.tokens(Span { start, end }))
            && names.all(|names| !names.is_empty() && names.iter().all(is_new))
    }

    /// Whether a method gives a copy, so that nobody can change the value through it. That is
    /// so for `user.clone()`, but not if the user has an `Arc` or a reference in it.
    pub fn gives_a_copy(&self, project: &Project, call: Place, method: &str) -> bool {
        let is_new = |ty: &Type| {
            let last = ty.name.rsplit("::").next().unwrap_or(&ty.name);
            project.type_is(last, TypeFact::Shares)
                || is_plain(project, &ty.name) && !self.open.contains(&ty.name)
        };
        project.effect_of(method).is(CallFact::Copy)
            && project
                .type_of(call)
                .is_some_and(|ty| ty.with_parts().all(is_new))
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
            if self.is_a_copied_number(project, Place { node, ..value }) {
                continue;
            }
            if has_new_type
                && !project
                    .type_of(Place { node, ..value })
                    .is_some_and(|ty| self.is_closed(project, &ty))
            {
                return false;
            }
            let next = match tree.kind(node) {
                &Kind::Field { of, .. } => of,
                &Kind::OrReturn { value } | &Kind::Await { value } => value,
                Kind::MethodCall { receiver, .. } if is_another_way(project, file, node) => {
                    *receiver
                }
                Kind::Call { args, .. }
                    if is_another_way(project, file, node) && args.len() == 1 =>
                {
                    args[0]
                }
                Kind::Call { .. } | Kind::MethodCall { .. } => {
                    let name = tree.kind(tree.name_node(node)).name();
                    let name = name.map_or("", |name| tree.text(name));
                    let ty = project.type_of(Place { node, ..value });
                    // `Worker::new(&mut list)` still changes the list. In a `Worker<T>`, the
                    // `T` can be the `&mut Vec<u8>`.
                    let borrows = ty.is_none_or(|ty| {
                        let mut parts = ty.with_parts();
                        parts.any(|part| {
                            self.borrowing.contains(&part.name) || is_generic(project, &part.name)
                        })
                    });
                    if borrows
                        || library::gives_a_part(project.libraries(), name)
                        || self.lends(name)
                    {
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
                        Kind::MethodCall { receiver, .. }
                            if project.effect_of(name).is(CallFact::SameFields) =>
                        {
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

    /// Whether some code is a number such as `file.size`. A function that gets it only has a
    /// copy, so it cannot change the file.
    fn is_a_copied_number(&self, project: &Project, value: Place) -> bool {
        let file = project.file(value.file);
        let type_of = |node| project.type_of(Place { node, ..value });
        let is_copied = match *file.tree.kind(value.node) {
            // The field of a `Reader<'a>` can be a `&'a mut u64`.
            Kind::Field { of, .. } => {
                type_of(of).is_some_and(|ty| !self.borrowing.contains(&ty.name))
            }
            Kind::Path { .. } => made_of(file, value.node).is_some(),
            _ => false,
        };
        is_copied && type_of(value.node).is_some_and(|ty| library::is_a_number(&ty.name))
    }

    /// Whether nothing but its own methods can change a value of this type without `mut`.
    fn is_closed(&self, project: &Project, ty: &Type) -> bool {
        let is_shared = |name: &str| {
            library::is_shared(
                project.libraries(),
                name.rsplit("::").next().unwrap_or(name),
            )
        };
        let is_pointer = |ty: &Type| ty.with_target().nth(1).is_some();
        ty.with_parts().all(|ty| {
            let is_known =
                project.is_own(&ty.name) || library::is_well_known(project.libraries(), &ty.name);
            let is_open = is_shared(&ty.name) || self.called_by_others.contains(&ty.name);
            (is_known || is_pointer(ty)) && !is_open
        })
    }

    /// Whether a value is something like a `Mutex` or a `DashMap`, and not only a struct with one
    /// in it. `None` if we do not know its type.
    pub fn is_one(&self, project: &Project, value: Place) -> Option<bool> {
        let last = |ty: &Type| {
            library::is_shared(
                project.libraries(),
                ty.name.rsplit("::").next().unwrap_or(&ty.name),
            )
        };
        let ty = project.type_of(value)?;
        Some(ty.with_parts().any(last))
    }

    /// Whether a value can be changed by a function that only gets `&value`.
    pub fn has(&self, project: &Project, value: Place) -> bool {
        let ty = project.type_of(value);
        ty.is_some_and(|ty| {
            ty.with_parts().any(|ty| {
                let last = ty.name.rsplit("::").next().unwrap_or(&ty.name);
                self.types.contains(&ty.name) || library::is_shared(project.libraries(), last)
            })
        })
    }
}

/// The types with an `impl` of a trait that is not from the project. Who has such a value can
/// call its methods, and those can write into it. Some traits only read.
fn called_by_others<'a>(project: &Project, file: &'a File) -> impl Iterator<Item = &'a String> {
    const ONLY_READ: &[&str] = &[
        "Clone",
        "Debug",
        "Default",
        "Display",
        "Drop",
        "Eq",
        "Error",
        "From",
        "FromRef",
        "Hash",
        "Ord",
        "PartialEq",
        "PartialOrd",
        "Send",
        "Serialize",
        "Sync",
    ];
    let targets = file.tree.nodes().filter_map(|node| {
        let Kind::Impl {
            target,
            interface: Some(interface),
            ..
        } = *file.tree.kind(node)
        else {
            return None;
        };
        let name = file.tree.kind(interface).name();
        let name = name.map_or("", |name| file.tree.text(name));
        let mut names = file.names.globals(interface).iter();
        let is_own = names.any(|name| project.is_own(name));
        (!is_own && !ONLY_READ.contains(&name)).then_some(target)
    });
    targets.flat_map(|target| file.names.globals(target))
}

/// Whether a type of the project has a parameter, as in `struct Page<T>`.
fn is_generic(project: &Project, ty: &str) -> bool {
    let mut all = project.defined(ty).iter();
    all.any(|at| !project.file(at.file).tree.generics(at.node).is_empty())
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
    let depends_on_the_build = file.names.otherwise(variable).is_some();
    if depends_on_the_build || !matches!(tree.kind(binding), Kind::Binding { mutable: false, .. }) {
        return None;
    }
    // `State(api): State<Arc<Api>>`
    let mut around = tree.around(binding).map(|id| tree.kind(id));
    let created_by = around.find(|kind| !matches!(kind, Kind::Pattern { .. } | Kind::Named { .. }));
    let has_mut = |id| has_word(tree, id, "mut");
    match created_by {
        Some(&Kind::Param {
            ty: Some(ty),
            mutable: false,
            pattern,
        }) => (!has_mut(ty) && !has_mut(pattern)).then_some(None),
        Some(&Kind::Param {
            ty: None,
            mutable: false,
            pattern,
        }) if tree.text(tree.node(pattern).span) == "self" => Some(None),
        Some(&Kind::Let {
            value: Some(value),
            pattern,
            ..
        }) if !has_mut(pattern) => Some(Some(value)),
        _ => None,
    }
}

/// Whether this is something like `api.clone()` or `Arc::clone(&api)`.
fn is_another_way(project: &Project, file: &File, call: NodeId) -> bool {
    let tree = &file.tree;
    let name = tree.kind(tree.name_node(call)).name();
    name.is_some_and(|name| project.effect_of(tree.text(name)).is(CallFact::SamePlace))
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
        let types = tree.inside(node).filter(|&id| {
            matches!(tree.kind(id), Kind::NamedType { .. }) && !is_fixed_text(tree, id)
        });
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

/// Whether a type is a text that nobody can change, such as `Arc<str>`.
fn is_fixed_text(tree: &Tree, ty: NodeId) -> bool {
    let words = tree.tokens(tree.node(ty).span).iter();
    let mut words = words
        .map(|&word| tree.text(word))
        .skip_while(|&word| word != "<");
    let name = tree.kind(ty).name().map(|name| tree.text(name));
    matches!(name, Some("Arc" | "Rc"))
        && words.all(|word| matches!(word, "<" | ">" | "[" | "]" | "String" | "str" | "u8"))
}

/// Whether a word is in some code, such as a type.
fn has_word(tree: &Tree, code: NodeId, word: &str) -> bool {
    let mut words = tree.tokens(tree.node(code).span).iter();
    words.any(|&other| tree.text(other) == word)
}

/// Whether the code of a type can stand for a reference to something else. A macro such as
/// `part!(Row)` can.
fn has_reference(tree: &Tree, words: &[Span]) -> bool {
    let text = |at: usize| words.get(at).map(|&word| tree.text(word));
    (0..words.len()).any(|at| match text(at) {
        // Nobody can change a `&'static str`.
        Some("&") => text(at + 1) != Some("'static") || text(at + 2) == Some("mut"),
        // Nor what caused an error.
        Some("dyn") => {
            let path = (at + 1..words.len()).map_while(text);
            let path = path.take_while(|word| !matches!(*word, "+" | ">" | "," | ")" | ";"));
            !path.last().is_some_and(|name| name.ends_with("Error"))
        }
        Some("&&" | "*" | "!" | "fn" | "impl") => true,
        Some(word) => word.starts_with('\'') && word != "'static",
        None => false,
    })
}

/// Whether only one value can have what is in a field, such as a `String`, or a `Row` that has one.
/// The others with it have a copy.
pub fn is_unshared(project: &Project, field: Place) -> bool {
    let mut seen = HashSet::new();
    let mut todo = vec![field];
    while let Some(at) = todo.pop() {
        let file = project.file(at.file);
        let tree = &file.tree;
        if !seen.insert(at) {
            continue;
        }
        if seen.len() > MAX_TYPES || has_reference(tree, tree.tokens(tree.node(at.node).span)) {
            return false;
        }
        for id in tree.inside(at.node) {
            if !matches!(tree.kind(id), Kind::NamedType { .. }) {
                continue;
            }
            let names = file.names.globals(id);
            if names.is_empty() || !names.iter().all(|name| is_plain(project, name)) {
                return false;
            }
            todo.extend(names.iter().flat_map(|name| project.defined(name)));
        }
    }
    true
}

/// Whether we know what is in a type. It is one of the project, or one that only has what is
/// written in its brackets.
fn is_plain(project: &Project, name: &str) -> bool {
    if project.is_own(name) {
        return !project.defined(name).is_empty();
    }
    let last = name.rsplit("::").next().unwrap_or(name);
    project.type_is(last, TypeFact::OnlyItsOwn)
        || library::cannot_hold_text(project.libraries(), name)
        || matches!(
            last,
            "Box" | "Bytes" | "Error" | "Option" | "Result" | "str"
        )
        || matches!(
            name,
            "serde_json::Map" | "serde_json::Value" | "serde_yaml::Value" | "toml::Value"
        )
}
