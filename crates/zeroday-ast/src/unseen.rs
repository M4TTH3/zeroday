//! Values that have another type in code that a `#[cfg]` hides from another program.

use std::collections::{HashMap, HashSet};

use crate::known::{KnownMethods, NameAt};
use crate::project::File;
use crate::{FileId, Kind, NodeId, Place, Project, Span};

/// If more methods have the same name, such as `new`, it does not say what comes out.
const MAX_SAME: usize = 4;

/// The methods, by name, of types that a value can have where the other program did not
/// look.
///
/// After `#[cfg(windows)] fn open() -> Db` and `#[cfg(unix)] fn open() -> Log`, it can say
/// that `open().save()` is `Log::save`. But that is only so on this computer. Code
/// without a second version does not count, because it cannot change a type elsewhere.
pub fn methods<'a>(project: &'a Project, known: &KnownMethods) -> HashMap<&'a str, Vec<Place>> {
    let mut functions: HashMap<&str, Vec<Place>> = HashMap::new();
    for (id, file) in project.files() {
        for node in file.tree.nodes() {
            if let Kind::Function { name, .. } = file.tree.kind(node) {
                let same = functions.entry(file.tree.text(*name)).or_default();
                same.push(Place { file: id, node });
            }
        }
    }
    let mut types = Types {
        project,
        known,
        functions: &functions,
        found: HashSet::new(),
    };
    for (id, file) in project.files() {
        if !file.is_test(file.tree.root()) {
            types.read(id, file);
        }
    }

    let types = types.found;
    let has_owner = |place: &Place| {
        let file = project.file(place.file);
        owners(file, place.node).any(|owner| types.contains(owner))
    };
    for same in functions.values_mut() {
        same.retain(has_owner);
    }
    functions
}

struct Types<'a, 'f> {
    project: &'a Project,
    known: &'f KnownMethods,
    functions: &'f HashMap<&'a str, Vec<Place>>,
    found: HashSet<&'a str>,
}

impl<'a> Types<'a, '_> {
    /// Adds the types that come out of the conditional code in a file.
    fn read(&mut self, id: FileId, file: &'a File) {
        let tree = &file.tree;
        let mut versions: HashMap<(&str, &str), Vec<Place>> = HashMap::new();
        for node in tree.nodes().filter(|&node| !tree.is_test(node)) {
            if let Some(key) = in_file(file, node) {
                versions
                    .entry(key)
                    .or_default()
                    .push(Place { file: id, node });
            }
        }

        let mut todo = vec![(tree.root(), file.is_conditional)];
        while let Some((node, is_inside)) = todo.pop() {
            if tree.is_test(node) {
                continue;
            }
            // What is in a block inside of it does not leave that block.
            let is_outer = tree.is_conditional(node) || is_chosen(file, node);
            let is_inside = is_inside || is_outer;
            tree.each_child(node, &mut |child| todo.push((child, is_inside)));
            if !is_inside {
                continue;
            }
            let at = Place { file: id, node };
            let same = in_file(file, node).map_or(&[][..], |key| &versions[&key]);
            match *tree.kind(node) {
                Kind::Import { .. } => {
                    let target = |at: &Place| file.names.globals(at.node);
                    if same.iter().any(|other| target(other) != target(&at)) {
                        self.add_import(file, node);
                    }
                }
                Kind::Param { pattern, ty, .. } if is_outer && !self.has_seen(id, pattern) => {
                    ty.into_iter().for_each(|ty| self.add(file, ty));
                }
                Kind::Let {
                    pattern, ty, value, ..
                } if is_outer && !self.has_seen(id, pattern) => {
                    let parts = ty.into_iter().chain(value);
                    parts.for_each(|part| self.add(file, part));
                }
                Kind::Block {
                    value: Some(value), ..
                } if is_outer && gives_type(file, node) => self.add(file, value),
                Kind::Call { .. }
                | Kind::MethodCall { .. }
                | Kind::Path { .. }
                | Kind::New { .. }
                    if is_outer && gives_type(file, node) =>
                {
                    self.add(file, node);
                }
                _ if same.len() > 1 => self.add_version(at, same),
                _ => {
                    if let Some(name) = file.names.globals(node).first() {
                        self.add_version(at, self.project.defined(name));
                    }
                }
            }
        }
    }

    /// Whether the other program knows the names in a definition.
    fn has_seen(&self, file: FileId, definition: NodeId) -> bool {
        let tree = &self.project.file(file).tree;
        let has_seen = |name: Span| {
            self.known.has_seen(&NameAt {
                file: file.index(),
                byte: name.start,
            })
        };
        match tree.kind(definition).name() {
            Some(name) => has_seen(name),
            // Such as `(a, b)`.
            None => {
                let mut names = tree
                    .inside(definition)
                    .filter_map(|id| match tree.kind(id) {
                        Kind::Binding { name, .. } => Some(*name),
                        _ => None,
                    });
                names.any(has_seen)
            }
        }
    }

    /// Adds the types that a definition names, and that no other version of it does which
    /// was seen.
    fn add_version(&mut self, at: Place, versions: &[Place]) {
        let is_other = |other: &&Place| **other != at;
        if !versions.iter().any(|other| is_other(&other)) || self.has_seen(at.file, at.node) {
            return;
        }
        let project = self.project;
        let types = |at: Place| {
            let tree = &project.file(at.file).tree;
            let ty = match *tree.kind(at.node) {
                Kind::Function { result, .. } => result,
                Kind::TypeAlias { ty, .. } => Some(ty),
                Kind::Global { ty, .. } => ty,
                Kind::FieldDef { ty, .. } => Some(ty),
                _ => None,
            };
            let parts = ty.into_iter().flat_map(|ty| tree.inside(ty));
            let names = parts.filter_map(|part| tree.kind(part).name());
            names.map(|name| tree.text(name))
        };
        let others = versions.iter().filter(is_other);
        let seen = others.filter(|other| self.has_seen(other.file, other.node));
        let seen: HashSet<&str> = seen.flat_map(|&other| types(other)).collect();
        self.found
            .extend(types(at).filter(|name| !seen.contains(name)));
    }

    /// Adds the types that a value can have, as far as the code says so.
    fn add(&mut self, file: &'a File, value: NodeId) {
        let mut todo = vec![value];
        while let Some(node) = todo.pop() {
            match file.tree.kind(node) {
                Kind::Path { segments, .. } | Kind::NamedType { segments, .. } => {
                    let names = segments.iter().map(|&name| file.tree.text(name));
                    self.found.extend(names);
                }
                Kind::Call { callee, args } => {
                    todo.push(*callee);
                    let names = file.names.globals(*callee).iter();
                    let own: Vec<Place> = names
                        .flat_map(|name| self.project.defined(name))
                        .copied()
                        .collect();
                    self.add_result(&own);
                    if own.is_empty() {
                        // Such as `Arc::new(db)`.
                        todo.extend(args);
                    }
                }
                Kind::MethodCall {
                    receiver,
                    method,
                    args,
                    ..
                } => match self.functions.get(file.tree.text(*method)) {
                    Some(own) if own.len() <= MAX_SAME => self.add_result(own),
                    // Such as `db.unwrap()`.
                    _ => {
                        todo.push(*receiver);
                        todo.extend(args);
                    }
                },
                Kind::Block { value, .. } => todo.extend(value),
                Kind::New { ty, .. } | Kind::Cast { ty, .. } => todo.push(*ty),
                Kind::If {
                    then, otherwise, ..
                } => todo.extend([*then].iter().chain(otherwise)),
                Kind::Match { arms, .. } => todo.extend(arms),
                Kind::Arm { body, .. } => todo.push(*body),
                Kind::Closure { .. } | Kind::Binary { .. } => {}
                _ => file.tree.each_child(node, &mut |child| todo.push(child)),
            }
        }
    }

    /// Adds the types that functions give.
    fn add_result(&mut self, functions: &[Place]) {
        for place in functions {
            let tree = &self.project.file(place.file).tree;
            if let Kind::Function {
                result: Some(result),
                ..
            } = tree.kind(place.node)
            {
                let parts = tree.inside(*result);
                let names = parts.filter_map(|part| tree.kind(part).name());
                self.found.extend(names.map(|name| tree.text(name)));
            }
        }
    }

    /// Adds what an import gives another name. That can be a whole module.
    fn add_import(&mut self, file: &'a File, import: NodeId) {
        for target in file.names.globals(import) {
            self.found.extend(target.rsplit("::").next());
            self.add_result(self.project.defined(target));
            for name in self.project.defined_names() {
                let rest = name.strip_prefix(target.as_str());
                if let Some(inner) = rest.and_then(|rest| rest.strip_prefix("::")) {
                    self.found.extend(inner.split("::").next());
                    self.add_result(self.project.defined(name));
                }
            }
        }
    }
}

/// The name of something that can have several versions in one file, and the module or type
/// that it is in. Several modules can have the same name too.
fn in_file(file: &File, node: NodeId) -> Option<(&str, &str)> {
    let tree = &file.tree;
    let name = |node: NodeId| tree.kind(node).name().map(|name| tree.text(name));
    let owner = match tree.kind(node) {
        Kind::Import { .. } | Kind::TypeAlias { .. } => {
            let module = file.names.module_at(tree, node);
            module.map_or("", |module| file.names.module_name(module))
        }
        Kind::FieldDef { .. } => tree.node(node).parent.and_then(name)?,
        _ => return None,
    };
    // Two of `use unix::*` and `use windows::*` can also give the same name.
    let is_star = matches!(tree.kind(node), Kind::Import { star: true, .. });
    let is_star = is_star && tree.is_conditional(node);
    Some((owner, if is_star { "*" } else { name(node)? }))
}

/// Whether a conditional value can decide a type. Everywhere else, other code already says
/// what it is, such as the function that gets it.
fn gives_type(file: &File, value: NodeId) -> bool {
    let mut kinds = file.tree.around(value).map(|id| file.tree.kind(id));
    let is_outside = |kind: &&Kind| {
        !matches!(
            kind,
            Kind::Block { .. } | Kind::If { .. } | Kind::Macro { .. }
        )
    };
    let outside = kinds.find(is_outside);
    matches!(
        outside,
        Some(Kind::Let { .. } | Kind::Closure { .. } | Kind::Match { .. })
    )
}

/// Whether some code is right in `cfg_if!`, the macro that chooses code like a `#[cfg]`.
fn is_chosen(file: &File, node: NodeId) -> bool {
    let tree = &file.tree;
    let mut outside = tree.around(node).map(|id| tree.kind(id));
    if !matches!(outside.next(), Some(Kind::Block { .. })) {
        return false;
    }
    match outside.find(|kind| !matches!(kind, Kind::If { .. })) {
        Some(Kind::Macro { path, .. }) => {
            let name = tree.kind(*path).name();
            name.is_some_and(|name| tree.text(name) == "cfg_if")
        }
        _ => false,
    }
}

/// The names of the type and the trait that a method belongs to.
fn owners(file: &File, method: NodeId) -> impl Iterator<Item = &str> {
    let kinds = file.tree.around(method).map(|id| file.tree.kind(id));
    let names = kinds.flat_map(|kind| match kind {
        Kind::Impl {
            target, interface, ..
        } => {
            let name = |id: &NodeId| file.tree.kind(*id).name();
            [name(target), interface.as_ref().and_then(name)]
        }
        Kind::Interface { name, .. } => [Some(*name), None],
        _ => [None, None],
    });
    names.flatten().map(|name| file.tree.text(name))
}
