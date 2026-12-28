//! Works out what each name in a file refers to.
//!
//! A name is either a variable or something with a full name, such as
//! `sqlx::query`. The rules here are the ones Rust uses for scopes and imports.

use std::collections::{HashMap, HashSet};

use crate::{Kind, NodeId, Span, Tree};

/// The number of a variable in its file. Two variables with the same name have
/// different numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VariableId(u32);

/// What a name refers to.
#[derive(Clone, Debug, PartialEq)]
pub enum Meaning {
    /// A variable or parameter.
    Variable(VariableId),
    /// Something with a full name, such as `sqlx::query`. There can be several
    /// possible names after an import such as `use sqlx::*`.
    Global(Vec<String>),
}

/// A function, type or trait, with its full name.
#[derive(Clone, Debug)]
pub struct Definition {
    /// Where it is.
    pub node: NodeId,
    /// Such as `app::db::Pool::get`.
    pub name: String,
}

/// What a module gives to code that uses it.
#[derive(Clone, Debug, Default)]
pub struct Module {
    /// Things defined in it.
    pub items: HashSet<String>,
    /// Things it imports, each with its full name.
    pub imports: HashMap<String, String>,
    /// Modules it imports everything from.
    pub stars: Vec<String>,
}

/// What the names in one file refer to.
#[derive(Debug, Default)]
pub struct Names {
    /// Holds paths, types, imports, created variables, and calls on `self`.
    pub(crate) meanings: HashMap<NodeId, Meaning>,
    pub(crate) definitions: Vec<Definition>,
    pub(crate) modules: HashMap<String, Module>,
    /// Names that are short because of an import in this file.
    through_import: HashSet<NodeId>,
    variables: Vec<NodeId>,
}

impl Names {
    /// Looks up every name in a file. `module` is the module the file is, and
    /// `root` is the one `crate` refers to.
    pub fn of(tree: &Tree, module: &str, root: &str) -> Self {
        let mut resolver = Resolver {
            tree,
            root: root.to_owned(),
            names: Names::default(),
            scopes: Vec::new(),
            own_types: Vec::new(),
        };
        let Kind::File { items } = tree.kind(tree.root()) else {
            return resolver.names;
        };
        resolver.module(module.to_owned(), items);
        resolver.names
    }

    /// What a node refers to, if it is a name we know something about.
    pub fn meaning(&self, id: NodeId) -> Option<&Meaning> {
        self.meanings.get(&id)
    }

    /// The variable a node creates or uses.
    pub fn variable(&self, id: NodeId) -> Option<VariableId> {
        match self.meaning(id)? {
            Meaning::Variable(variable) => Some(*variable),
            Meaning::Global(_) => None,
        }
    }

    /// The full names a node may refer to. Empty for a variable.
    pub fn globals(&self, id: NodeId) -> &[String] {
        match self.meaning(id) {
            Some(Meaning::Global(names)) => names,
            _ => &[],
        }
    }

    /// The node that creates a variable.
    pub fn created_at(&self, variable: VariableId) -> NodeId {
        self.variables[variable.0 as usize]
    }

    /// Whether the name is only this short because of an import in the file.
    pub fn is_through_import(&self, id: NodeId) -> bool {
        self.through_import.contains(&id)
    }

    /// The functions, types and traits in the file.
    pub fn definitions(&self) -> &[Definition] {
        &self.definitions
    }
}

/// The names that can be used in one part of a file.
#[derive(Default)]
struct Scope<'t> {
    /// What comes before the names of things defined here.
    prefix: String,
    /// Names from further out are only visible through an import.
    is_module: bool,
    /// Variables from further out are not visible.
    is_function: bool,
    items: HashMap<&'t str, String>,
    imports: HashMap<&'t str, String>,
    stars: Vec<String>,
    variables: HashMap<&'t str, VariableId>,
}

struct Resolver<'t> {
    tree: &'t Tree,
    root: String,
    names: Names,
    scopes: Vec<Scope<'t>>,
    /// What `Self` means, from the outside in.
    own_types: Vec<Option<String>>,
}

impl<'t> Resolver<'t> {
    fn text(&self, span: Span) -> &'t str {
        self.tree.text(span)
    }

    fn prefix(&self) -> &str {
        self.scopes.last().map_or("", |scope| &scope.prefix)
    }

    fn module(&mut self, path: String, items: &[NodeId]) {
        self.scopes.push(Scope {
            prefix: path.clone(),
            is_module: true,
            ..Scope::default()
        });
        self.define(items);
        let scope = &self.scopes[self.scopes.len() - 1];
        let owned = |(name, path): (&&str, &String)| ((*name).to_owned(), path.clone());
        let module = Module {
            items: scope.items.keys().map(|&name| name.to_owned()).collect(),
            imports: scope.imports.iter().map(owned).collect(),
            stars: scope.stars.clone(),
        };
        self.names.modules.insert(path, module);

        self.all(items);
        self.scopes.pop();
    }

    fn scope(&mut self, is_function: bool, inside: impl FnOnce(&mut Self)) {
        self.scopes.push(Scope {
            prefix: self.prefix().to_owned(),
            is_function,
            ..Scope::default()
        });
        inside(self);
        self.scopes.pop();
    }

    /// Adds definitions and imports to the current scope. Rust lets code use
    /// them before the line they are on.
    fn define(&mut self, items: &[NodeId]) {
        let mut imports = Vec::new();
        let found: Vec<NodeId> = items.iter().flat_map(|&item| self.found_in(item)).collect();
        for id in found {
            match self.tree.kind(id) {
                Kind::Import { path, alias, star } => {
                    let path: Vec<&str> = path.iter().map(|&part| self.text(part)).collect();
                    let name = match (alias, star) {
                        (_, true) => None,
                        (Some(alias), _) => Some(self.text(*alias)),
                        (None, _) => path.last().copied(),
                    };
                    imports.push((id, name, path));
                }
                kind => {
                    if let Some(name) = kind.name() {
                        let name = self.text(name);
                        let full = join(self.prefix(), &[name]);
                        self.top().items.insert(name, full);
                    }
                }
            }
        }
        for index in 0..imports.len() {
            let (id, name, _) = imports[index];
            let full = self.import(&imports, index, 0);
            match name {
                Some(name) => {
                    self.top().imports.insert(name, full.clone());
                }
                None => self.top().stars.push(full.clone()),
            }
            self.names.meanings.insert(id, Meaning::Global(vec![full]));
        }
    }

    /// The definitions and imports in a statement.
    fn found_in(&self, item: NodeId) -> Vec<NodeId> {
        match self.tree.kind(item) {
            Kind::Import { .. }
            | Kind::Function { .. }
            | Kind::TypeDef { .. }
            | Kind::TypeAlias { .. }
            | Kind::Interface { .. }
            | Kind::Global { .. }
            | Kind::Module { .. } => vec![item],
            // `use a::{b, c}` is a group of imports.
            Kind::Other { children, .. } => {
                let is_import = |id: &&NodeId| matches!(self.tree.kind(**id), Kind::Import { .. });
                children.iter().filter(is_import).copied().collect()
            }
            _ => Vec::new(),
        }
    }

    /// The full name of one import. It can start with a name from another one.
    fn import(
        &self,
        imports: &[(NodeId, Option<&'t str>, Vec<&'t str>)],
        index: usize,
        steps: usize,
    ) -> String {
        const MAX_STEPS: usize = 8;
        let (_, own_name, path) = &imports[index];
        let Some((&first, rest)) = path.split_first() else {
            return String::new();
        };
        if let Some(name) = self.after_keyword(path) {
            return name;
        }
        let other = imports.iter().enumerate().position(|(i, (_, name, _))| {
            i != index && *name == Some(first) && *own_name != Some(first)
        });
        if let Some(other) = other
            && steps < MAX_STEPS
        {
            return join(&self.import(imports, other, steps + 1), rest);
        }
        match self.lookup(first) {
            Some((start, _)) if rest.is_empty() => start,
            Some((start, _)) => join(&start, rest),
            None => path.join("::"),
        }
    }

    /// The full name of a path such as `crate::a` or `super::super::a`.
    fn after_keyword(&self, path: &[&str]) -> Option<String> {
        let (&first, mut rest) = path.split_first()?;
        let mut start = self.keyword(first)?;
        while first == "super" && rest.first() == Some(&"super") {
            start.truncate(start.rfind("::").unwrap_or(start.len()));
            rest = &rest[1..];
        }
        Some(join(&start, rest))
    }

    /// What `crate`, `self`, `super` or `Self` stands for.
    fn keyword(&self, word: &str) -> Option<String> {
        let module = || {
            let mut scopes = self.scopes.iter().rev();
            scopes.find(|s| s.is_module).map(|s| s.prefix.clone())
        };
        match word {
            "crate" => Some(self.root.clone()),
            "self" => module(),
            "super" => module().map(|path| match path.rsplit_once("::") {
                Some((parent, _)) => parent.to_owned(),
                None => path,
            }),
            "Self" => self.own_types.last().cloned().flatten(),
            _ => None,
        }
    }

    /// Finds a definition or import. Also says if it was an import.
    fn lookup(&self, name: &str) -> Option<(String, bool)> {
        for scope in self.scopes.iter().rev() {
            if let Some(full) = scope.items.get(name) {
                return Some((full.clone(), false));
            }
            if let Some(full) = scope.imports.get(name) {
                return Some((full.clone(), true));
            }
            if scope.is_module {
                break;
            }
        }
        None
    }

    /// Finds the full name of something that is not a variable.
    fn global(&mut self, id: NodeId, segments: &[Span]) {
        let path: Vec<&str> = segments.iter().map(|&part| self.text(part)).collect();
        let Some((&first, rest)) = path.split_first() else {
            return;
        };
        let names = if let Some(name) = self.after_keyword(&path) {
            vec![name]
        } else if let Some((start, is_import)) = self.lookup(first) {
            if is_import {
                self.names.through_import.insert(id);
            }
            vec![join(&start, rest)]
        } else {
            let mut names = vec![path.join("::")];
            for scope in self.scopes.iter().rev() {
                names.extend(scope.stars.iter().map(|star| join(star, &path)));
                if scope.is_module {
                    break;
                }
            }
            names
        };
        self.names.meanings.insert(id, Meaning::Global(names));
    }

    fn top(&mut self) -> &mut Scope<'t> {
        self.scopes.last_mut().expect("a file always has a scope")
    }

    fn find_variable(&self, name: &str) -> Option<VariableId> {
        for scope in self.scopes.iter().rev() {
            if let Some(&variable) = scope.variables.get(name) {
                return Some(variable);
            }
            if scope.is_function || scope.is_module {
                break;
            }
        }
        None
    }

    /// Creates the variables in a pattern.
    fn bind(&mut self, pattern: NodeId) {
        // `A(x) | B(x)` creates one variable, not two.
        let mut created: HashMap<&str, VariableId> = HashMap::new();
        for id in self.tree.inside(pattern) {
            match self.tree.kind(id) {
                Kind::Binding { name, .. } => {
                    let name = self.text(*name);
                    let variables = &mut self.names.variables;
                    let variable = *created.entry(name).or_insert_with(|| {
                        variables.push(id);
                        VariableId(variables.len() as u32 - 1)
                    });
                    self.names.meanings.insert(id, Meaning::Variable(variable));
                }
                Kind::Path { segments, .. } | Kind::NamedType { segments, .. } => {
                    self.global(id, segments);
                }
                _ => {}
            }
        }
        self.top().variables.extend(created);
    }

    fn all(&mut self, ids: &[NodeId]) {
        ids.iter().for_each(|&id| self.visit(id));
    }

    fn maybe(&mut self, id: &Option<NodeId>) {
        self.all(id.as_slice());
    }

    fn define_type(&mut self, node: NodeId, name: String) {
        self.names.definitions.push(Definition { node, name });
    }

    fn visit(&mut self, id: NodeId) {
        let tree = self.tree;
        let node = tree.node(id);
        self.all(&node.extra);
        match &node.kind {
            Kind::Module { name, items } => {
                if let Some(items) = items {
                    let path = join(self.prefix(), &[self.text(*name)]);
                    self.module(path, items);
                }
            }
            Kind::Function {
                name,
                params,
                result,
                body,
            } => {
                let start = match self.owner(id) {
                    Some(owner) => owner,
                    None => self.prefix().to_owned(),
                };
                let full = join(&start, &[self.text(*name)]);
                self.define_type(id, full.clone());
                self.scope(true, |this| {
                    this.top().prefix = full;
                    this.all(params);
                    this.maybe(result);
                    this.maybe(body);
                });
            }
            Kind::TypeDef { name, .. } | Kind::TypeAlias { name, .. } => {
                let full = join(self.prefix(), &[self.text(*name)]);
                self.define_type(id, full.clone());
                self.own_types.push(Some(full));
                self.children(id);
                self.own_types.pop();
            }
            Kind::Interface { name, items } => {
                let full = join(self.prefix(), &[self.text(*name)]);
                self.define_type(id, full.clone());
                self.own_types.push(Some(full));
                self.all(items);
                self.own_types.pop();
            }
            Kind::Impl {
                target,
                interface,
                items,
            } => {
                self.maybe(interface);
                self.visit(*target);
                let own = self.names.globals(*target).first().cloned();
                self.own_types.push(own);
                self.all(items);
                self.own_types.pop();
            }
            Kind::Param { pattern, ty } => {
                self.maybe(ty);
                self.bind(*pattern);
            }
            Kind::Block { body, value, .. } => self.scope(false, |this| {
                this.define(body);
                this.all(body);
                this.maybe(value);
            }),
            // `let x = x;` uses the old `x`.
            Kind::Let {
                pattern,
                ty,
                value,
                otherwise,
            } => {
                self.maybe(ty);
                self.maybe(value);
                self.maybe(otherwise);
                self.bind(*pattern);
            }
            Kind::LetCondition { pattern, value } => {
                self.visit(*value);
                self.bind(*pattern);
            }
            Kind::If {
                condition,
                then,
                otherwise,
            } => {
                self.scope(false, |this| this.all(&[*condition, *then]));
                self.maybe(otherwise);
            }
            Kind::While {
                condition, body, ..
            } => self.scope(false, |this| this.all(&[*condition, *body])),
            Kind::For {
                pattern,
                over,
                body,
                ..
            } => {
                self.visit(*over);
                self.scope(false, |this| {
                    this.bind(*pattern);
                    this.visit(*body);
                });
            }
            Kind::Arm {
                pattern,
                guard,
                body,
            } => self.scope(false, |this| {
                this.bind(*pattern);
                this.maybe(guard);
                this.visit(*body);
            }),
            Kind::Closure { .. } => self.scope(false, |this| this.children(id)),
            Kind::Path { segments, types } => {
                self.all(types);
                match segments[..] {
                    [name] if let Some(variable) = self.find_variable(self.text(name)) => {
                        self.names.meanings.insert(id, Meaning::Variable(variable));
                    }
                    _ => self.global(id, segments),
                }
            }
            Kind::NamedType { segments, types } => {
                self.all(types);
                self.global(id, segments);
            }
            // A macro is never a variable, even if one has the same name.
            Kind::Macro { path, args } | Kind::Attribute { path, args } => {
                if let Kind::Path { segments, .. } = tree.kind(*path) {
                    self.global(*path, segments);
                }
                self.all(args);
            }
            Kind::MethodCall {
                receiver, method, ..
            } => {
                self.children(id);
                if tree.is_self(*receiver)
                    && let Some(Some(own)) = self.own_types.last()
                {
                    let full = join(own, &[self.text(*method)]);
                    let meaning = Meaning::Global(vec![full]);
                    self.names.meanings.insert(id, meaning);
                }
            }
            _ => self.children(id),
        }
    }

    fn children(&mut self, id: NodeId) {
        let mut children = Vec::new();
        self.tree
            .kind(id)
            .each_child(&mut |child| children.push(child));
        self.all(&children);
    }

    /// The type or trait a function belongs to.
    fn owner(&self, function: NodeId) -> Option<String> {
        let parent = self.tree.node(function).parent?;
        match self.tree.kind(parent) {
            Kind::Impl { .. } | Kind::Interface { .. } => self.own_types.last().cloned().flatten(),
            _ => None,
        }
    }
}

/// Joins `a::b` and `c` to `a::b::c`.
fn join(start: &str, rest: &[&str]) -> String {
    let mut path = start.to_owned();
    for part in rest {
        if !path.is_empty() {
            path.push_str("::");
        }
        path.push_str(part);
    }
    path
}
