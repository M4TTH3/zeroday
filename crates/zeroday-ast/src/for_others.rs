//! What other packages can use.
//!
//! A `pub fn` in a module that is not `pub` is only for the project itself, unless a `pub use`
//! passes it on. And who gets a value from a function can call the methods of its type, in
//! whatever module that is.

use std::collections::{HashMap, HashSet};

use crate::{File, Kind, NodeId, Place, Project, Tree};

/// Everything in the libraries of a project that others can use. Does not have methods, fields
/// and variants, because these come with their type.
#[derive(Debug, Default)]
pub struct Exported(HashSet<Place>);

impl Exported {
    pub fn of(project: &Project) -> Self {
        let mut search = Search {
            project,
            items: HashMap::new(),
            impls: HashMap::new(),
            seen: HashSet::new(),
            modules: Vec::new(),
            found: HashSet::new(),
            todo: Vec::new(),
        };
        search.read();
        loop {
            if let Some(module) = search.modules.pop() {
                search.open(module);
            } else if let Some(place) = search.todo.pop() {
                search.add_types_of(place);
            } else {
                return Exported(search.found);
            }
        }
    }
}

struct Search<'a> {
    project: &'a Project,
    /// What each module has with a `pub` in front.
    items: HashMap<&'a str, Vec<Place>>,
    /// The `impl` blocks of each type.
    impls: HashMap<Place, Vec<Place>>,
    /// The modules that are open to others.
    seen: HashSet<&'a str>,
    modules: Vec<&'a str>,
    found: HashSet<Place>,
    /// What was found, but not looked into.
    todo: Vec<Place>,
}

impl<'a> Search<'a> {
    fn read(&mut self) {
        let project = self.project;
        for (id, file) in project.files() {
            // Nobody gets the code that is only for our own tests.
            for node in file.tree.nodes().filter(|&node| !file.is_test(node)) {
                let place = Place { file: id, node };
                if let Kind::Impl { target, .. } = file.tree.kind(node) {
                    for name in file.names.globals(*target) {
                        for &ty in project.defined(name) {
                            self.impls.entry(ty).or_default().push(place);
                        }
                    }
                } else if is_item(&file.tree, node) {
                    for module in modules_of(file, node) {
                        self.items.entry(module).or_default().push(place);
                    }
                }
            }
            if file.is_library {
                let modules = file.modules.iter().map(String::as_str);
                let roots = modules.filter(|name| project.is_root(name));
                self.modules.extend(roots);
            }
        }
        self.seen.extend(&self.modules);
    }

    /// Others can use everything in a module that has a `pub`.
    fn open(&mut self, module: &str) {
        let project = self.project;
        for place in self.items.get(module).cloned().unwrap_or_default() {
            let file = project.file(place.file);
            match file.tree.kind(place.node) {
                Kind::Module { name, .. } => {
                    self.found.insert(place);
                    self.add_module(&format!("{module}::{}", file.tree.text(*name)));
                }
                Kind::Import { star, .. } => {
                    self.found.insert(place);
                    for name in file.names.globals(place.node) {
                        self.add_module(name);
                        for &at in project.defined(name) {
                            // `pub use a::*` does not give the name `a` to others.
                            let kind = project.file(at.file).tree.kind(at.node);
                            if !star || !matches!(kind, Kind::Module { .. }) {
                                self.add(at);
                            }
                        }
                    }
                }
                _ => self.add(place),
            }
        }
    }

    fn add_module(&mut self, name: &str) {
        if let Some((&name, _)) = self.items.get_key_value(name)
            && self.seen.insert(name)
        {
            self.modules.push(name);
        }
    }

    fn add(&mut self, place: Place) {
        if self.found.insert(place) {
            self.todo.push(place);
        }
    }

    /// Others can get values of the types that a definition mentions.
    fn add_types_of(&mut self, place: Place) {
        let tree = &self.project.file(place.file).tree;
        self.add_types_in(place, tree.declaration(place.node));
        for block in self.impls.get(&place).cloned().unwrap_or_default() {
            let tree = &self.project.file(block.file).tree;
            let Kind::Impl {
                interface, items, ..
            } = tree.kind(block.node)
            else {
                continue;
            };
            let is_open = |&item: &NodeId| interface.is_some() || tree.marks(item).public;
            for item in items.iter().copied().filter(is_open) {
                self.add_types_in(block, tree.declaration(item));
            }
        }
    }

    fn add_types_in(&mut self, at: Place, nodes: Vec<NodeId>) {
        let project = self.project;
        let file = project.file(at.file);
        for node in nodes {
            if let Kind::NamedType { .. } = file.tree.kind(node) {
                for name in file.names.globals(node) {
                    for &place in project.defined(name) {
                        self.add(place);
                    }
                }
            }
        }
    }
}

/// Whether this is something in a module, with a `pub` in front.
fn is_item(tree: &Tree, node: NodeId) -> bool {
    let is_kind = matches!(
        tree.kind(node),
        Kind::Module { .. }
            | Kind::Import { .. }
            | Kind::Function { .. }
            | Kind::TypeDef { .. }
            | Kind::TypeAlias { .. }
            | Kind::Interface { .. }
            | Kind::Global { .. }
    );
    let is_inside = |id: NodeId| {
        matches!(
            tree.kind(id),
            Kind::Function { .. } | Kind::Impl { .. } | Kind::Interface { .. }
        )
    };
    is_kind && tree.marks(node).public && !tree.around(node).any(is_inside)
}

/// The full names of the modules that some code is in.
pub(crate) fn modules_of(file: &File, node: NodeId) -> Vec<&str> {
    let parent = file.tree.node(node).parent;
    let inner = parent.and_then(|parent| file.names.module_at(&file.tree, parent));
    match inner {
        Some(index) => vec![file.names.module_name(index)],
        None => file.modules.iter().map(String::as_str).collect(),
    }
}

/// Whether other programs can find it by a name of its own, or a macro has no module.
fn is_open_everywhere(tree: &Tree, node: NodeId) -> bool {
    let extra = tree.extra(node).iter();
    let attributes = extra.filter(|&&id| matches!(tree.kind(id), Kind::Attribute { .. }));
    // Also in `#[unsafe(no_mangle)]`.
    let mut names = attributes.flat_map(|&id| tree.inside(id)).filter_map(|id| {
        let name = tree.kind(id).name()?;
        Some(tree.text(name))
    });
    names.any(|name| matches!(name, "no_mangle" | "export_name" | "macro_export"))
}

impl Tree {
    /// All code that says how to use a definition, from top to bottom: the inputs, the result,
    /// and what is in `<..>` and `where`. For a type, that is everything but its private fields,
    /// and for a constant it is its type. Has no attributes and no code that runs.
    pub fn declaration(&self, definition: NodeId) -> Vec<NodeId> {
        let is_private = |id: NodeId| {
            let parent = self.node(id).parent.map(|parent| self.kind(parent));
            matches!(self.kind(id), Kind::FieldDef { .. })
                && !matches!(parent, Some(Kind::Variant { .. }))
                && !self.marks(id).public
        };
        let mut found = Vec::new();
        let mut todo = vec![definition];
        while let Some(node) = todo.pop() {
            let skipped = match self.kind(node) {
                Kind::Attribute { .. } => continue,
                _ if is_private(node) => continue,
                Kind::Function { body, .. } => *body,
                Kind::Closure { body, .. } => Some(*body),
                Kind::Global { value, .. } => *value,
                _ => None,
            };
            if node != definition {
                found.push(node);
            }
            let first = todo.len();
            self.each_child(node, &mut |child| {
                if Some(child) != skipped {
                    todo.push(child);
                }
            });
            todo[first..].reverse();
        }
        found
    }
}

impl Project {
    /// Whether other packages can use a definition, or a method, field or variant of one. For a
    /// method of a trait, they need the type and the trait.
    pub fn is_exported(&self, at: Place) -> bool {
        let exported = &self.exported.get_or_init(|| Exported::of(self)).0;
        let File { tree, names, .. } = self.file(at.file);
        if self.file(at.file).is_test(at.node) {
            return false;
        }
        // What comes from a library is always there for others.
        let is_open = |ty: NodeId| {
            let names = names.globals(ty).iter();
            let mut own = names.flat_map(|name| self.defined(name)).peekable();
            own.peek().is_none() || own.any(|place| exported.contains(place))
        };
        let is_known = |node: NodeId| exported.contains(&Place { node, ..at });
        let is_public = tree.marks(at.node).public;
        let Some(parent) = tree.node(at.node).parent else {
            return false;
        };
        if is_open_everywhere(tree, at.node) {
            return true;
        }
        match (tree.kind(at.node), tree.kind(parent)) {
            (Kind::Variant { .. }, _) | (_, Kind::Interface { .. }) => is_known(parent),
            (Kind::FieldDef { .. }, Kind::Variant { .. }) => {
                tree.node(parent).parent.is_some_and(is_known)
            }
            (Kind::FieldDef { .. }, _) => is_public && is_known(parent),
            (
                _,
                Kind::Impl {
                    target, interface, ..
                },
            ) => match interface {
                Some(interface) => is_open(*target) && is_open(*interface),
                None => is_public && is_open(*target),
            },
            _ => is_known(at.node),
        }
    }
}
