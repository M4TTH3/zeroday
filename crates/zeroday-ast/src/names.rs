//! Works out what each name in a file refers to.
//!
//! A name is either a variable or something with a full name, such as
//! `sqlx::query`. The rules here are the ones Rust uses for scopes and imports.
//!
//! After `use a::*`, any `b` may be `a::b`. That is written as `a::*::b` until
//! `exports` has seen all files and knows what `a` has.

use std::collections::{HashMap, HashSet};

use crate::{Kind, NodeId, Span, Tree};

/// How many full names one name can have. Real code has a few at most.
pub(crate) const MAX_NAMES: usize = 32;

/// How long a full name can be.
pub(crate) const MAX_LENGTH: usize = 1_000;

/// How many `use a::*` lines are looked at for one name.
const MAX_STARS: usize = 256;

/// The number of a variable in its file. Two variables with the same name have
/// different numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VariableId(u32);

/// What a name refers to.
#[derive(Clone, Debug, PartialEq)]
pub enum Meaning {
    /// A variable or parameter.
    Variable(VariableId),
    /// Something with a full name, such as `sqlx::query`. There can be several,
    /// after an import such as `use sqlx::*` or with `#[cfg]`.
    Global(Vec<String>),
}

/// The same name can be a type, a value and a macro at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Space {
    /// Types, traits and modules.
    Type,
    /// Functions and constants.
    Value,
    Macro,
    Any,
}

/// What a module gives to code that uses it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Module {
    pub types: HashSet<String>,
    pub values: HashSet<String>,
    /// The cases of its enums, such as `Shape::Circle`.
    pub cases: HashSet<String>,
    /// For `type A = b::C`, the full names of `b::C`.
    pub aliases: HashMap<String, Vec<String>>,
    /// Things it imports, each with its full names.
    pub imports: HashMap<String, Vec<String>>,
    /// Modules it imports everything from.
    pub stars: Vec<String>,
    /// Other packages that were given a new name for all files.
    pub crates: HashMap<String, String>,
}

impl Module {
    pub fn has(&self, name: &str, space: Space) -> bool {
        match space {
            Space::Type => self.types.contains(name),
            Space::Value => self.values.contains(name),
            Space::Any => self.types.contains(name) || self.values.contains(name),
            Space::Macro => false,
        }
    }

    pub fn add(&mut self, other: Module) {
        self.types.extend(other.types);
        self.values.extend(other.values);
        self.cases.extend(other.cases);
        self.stars.extend(other.stars);
        self.crates.extend(other.crates);
        for (name, full) in other.imports {
            self.imports.entry(name).or_default().extend(full);
        }
        for (name, full) in other.aliases {
            self.aliases.entry(name).or_default().extend(full);
        }
    }
}

/// What the names in one file refer to.
#[derive(Debug, Default)]
pub struct Names {
    /// Holds definitions, paths, types, imports, created variables, and calls
    /// on `self`.
    pub(crate) meanings: HashMap<NodeId, Meaning>,
    definitions: Vec<NodeId>,
    /// Every `impl Trait for Type`.
    impls: Vec<NodeId>,
    pub(crate) modules: HashMap<String, Module>,
    /// Names that are short because of an import in this file.
    through_import: HashSet<NodeId>,
    variables: Vec<NodeId>,
    /// Whether some names were left out because there are far too many.
    pub(crate) too_many: bool,
}

impl Names {
    /// Looks up every name in a file. `module` is the module the file is, and
    /// `root` is the one `crate` refers to. `others` has the packages that code
    /// calls something else than we do.
    pub(crate) fn of(
        tree: &Tree,
        module: &str,
        root: &str,
        others: &HashMap<String, String>,
    ) -> Self {
        let mut resolver = Resolver {
            tree,
            root,
            others,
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

    /// The functions, types, traits and constants in the file.
    pub fn definitions(&self) -> &[NodeId] {
        &self.definitions
    }

    /// Every `impl Trait for Type` in the file.
    pub(crate) fn impls(&self) -> &[NodeId] {
        &self.impls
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
    /// Type parameters such as `T`.
    generics: Vec<&'t str>,
    types: HashSet<&'t str>,
    values: HashSet<&'t str>,
    /// For `type A = b::C`, the parts of `b::C`.
    aliases: HashMap<&'t str, &'t [Span]>,
    imports: HashMap<&'t str, Vec<String>>,
    stars: Vec<String>,
    variables: HashMap<&'t str, VariableId>,
}

/// One import while its scope is being filled.
struct Import<'t> {
    id: NodeId,
    /// What it is called here. `None` for `use a::*`.
    name: Option<&'t str>,
    path: Vec<&'t str>,
    state: State,
}

enum State {
    New,
    Busy,
    Done(Vec<String>),
}

struct Resolver<'t> {
    tree: &'t Tree,
    root: &'t str,
    others: &'t HashMap<String, String>,
    names: Names,
    scopes: Vec<Scope<'t>>,
    /// The full names of `Self`, from the outside in.
    own_types: Vec<Vec<String>>,
}

impl<'t> Resolver<'t> {
    fn text(&self, span: Span) -> &'t str {
        self.tree.text(span)
    }

    fn texts(&self, spans: &[Span]) -> Vec<&'t str> {
        spans.iter().map(|&span| self.text(span)).collect()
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
        let mut module = self.describe_module(items);
        if path == self.root {
            // `extern crate a as b` works in all files.
            let renamed = |(name, full): (&String, &Vec<String>)| match &full[..] {
                [one] if one != name && !one.contains("::") => Some((name.clone(), one.clone())),
                _ => None,
            };
            module.crates = module.imports.iter().filter_map(renamed).collect();
        }
        self.names.modules.entry(path).or_default().add(module);

        self.all(items);
        self.scopes.pop();
    }

    /// What the module of the current scope gives to other code.
    fn describe_module(&self, items: &[NodeId]) -> Module {
        let mut module = Module::default();
        let Some(scope) = self.scopes.last() else {
            return module;
        };
        let owned = |names: &HashSet<&str>| names.iter().map(|&name| name.to_owned()).collect();
        module.types = owned(&scope.types);
        module.values = owned(&scope.values);
        module.stars = scope.stars.clone();
        for (&name, full) in &scope.imports {
            module.imports.insert(name.to_owned(), full.clone());
        }
        for (&name, target) in &scope.aliases {
            let full = self.full_names(&self.texts(target), Space::Type).0;
            module.aliases.insert(name.to_owned(), full);
        }
        for item in self.found_in_all(items) {
            if let Kind::TypeDef { name, parts } = self.tree.kind(item) {
                for &part in parts {
                    if let Kind::Variant { name: case, .. } = self.tree.kind(part) {
                        let case = join(self.text(*name), &[self.text(*case)]);
                        module.cases.insert(case);
                    }
                }
            }
        }
        module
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

    /// The part of a definition where its type parameters can be used.
    fn generic_scope(&mut self, id: NodeId, inside: impl FnOnce(&mut Self)) {
        let tree = self.tree;
        if tree.generics(id).is_empty() {
            return inside(self);
        }
        let generics = self.texts(tree.generics(id));
        self.scope(false, |this| {
            this.top().generics = generics;
            this.all(tree.extra(id));
            inside(this);
        });
    }

    /// Adds definitions and imports to the current scope. Rust lets code use
    /// them before the line they are on.
    fn define(&mut self, items: &[NodeId]) {
        let tree = self.tree;
        let mut imports = Vec::new();
        for id in self.found_in_all(items) {
            let kind = tree.kind(id);
            if let Kind::Import { path, alias, star } = kind {
                let path = self.texts(path);
                let name = match (alias, star) {
                    (_, true) => None,
                    (Some(alias), _) => Some(self.text(*alias)),
                    (None, _) => path.last().copied(),
                };
                let state = State::New;
                imports.push(Import {
                    id,
                    name,
                    path,
                    state,
                });
                continue;
            }
            let Some(name) = kind.name().map(|name| self.text(name)) else {
                continue;
            };
            let is_value = matches!(
                kind,
                Kind::Function { .. } | Kind::Global { .. } | Kind::TypeDef { .. }
            );
            let is_type = !matches!(kind, Kind::Function { .. } | Kind::Global { .. });
            let scope = self.top();
            if is_value {
                scope.values.insert(name);
            }
            if is_type {
                scope.types.insert(name);
            }
            if let Kind::TypeAlias { ty, .. } = kind
                && let Kind::NamedType { segments, .. } = tree.kind(*ty)
            {
                scope.aliases.insert(name, segments);
            }
        }

        let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
        for (index, import) in imports.iter().enumerate() {
            if let Some(name) = import.name {
                by_name.entry(name).or_default().push(index);
            }
        }
        // Names can come from a `*`, so those go first.
        let (stars, named): (Vec<_>, Vec<_>) =
            (0..imports.len()).partition(|&index| imports[index].name.is_none());
        for group in [stars, named] {
            let found: Vec<Vec<String>> = group
                .iter()
                .map(|&index| self.import(&mut imports, &by_name, index, 0))
                .collect();
            for (index, full) in group.into_iter().zip(found) {
                let Import { id, name, .. } = imports[index];
                let scope = self.top();
                let list = match name {
                    Some(name) => scope.imports.entry(name).or_default(),
                    None => &mut scope.stars,
                };
                list.extend(full.clone());
                self.names.meanings.insert(id, Meaning::Global(full));
            }
        }
    }

    fn found_in_all(&self, items: &[NodeId]) -> Vec<NodeId> {
        let mut found = Vec::new();
        items
            .iter()
            .for_each(|&item| self.find_in(item, &mut found));
        found
    }

    /// The definitions and imports in a statement.
    fn find_in(&self, item: NodeId, found: &mut Vec<NodeId>) {
        match self.tree.kind(item) {
            Kind::Import { .. }
            | Kind::Function { .. }
            | Kind::TypeDef { .. }
            | Kind::TypeAlias { .. }
            | Kind::Interface { .. }
            | Kind::Global { .. }
            | Kind::Module { .. } => found.push(item),
            // `use a::{b, c}` and `extern "C" { fn a(); }`
            Kind::Other { children, .. } => {
                let is_name = |id: &&NodeId| {
                    let kind = self.tree.kind(**id);
                    matches!(
                        kind,
                        Kind::Import { .. } | Kind::Function { .. } | Kind::Global { .. }
                    )
                };
                found.extend(children.iter().filter(is_name));
            }
            // Macros such as `cfg_rt! { mod a; }` pass on what is in them.
            Kind::Macro { args, .. } => {
                for &arg in args {
                    match self.tree.kind(arg) {
                        Kind::Block { body, .. } => {
                            body.iter().for_each(|&item| self.find_in(item, found));
                        }
                        Kind::Module { .. } | Kind::Import { .. } | Kind::Function { .. } => {
                            found.push(arg);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    /// The full names of one import. It can start with a name from another one.
    fn import(
        &mut self,
        imports: &mut [Import<'t>],
        by_name: &HashMap<&str, Vec<usize>>,
        index: usize,
        depth: usize,
    ) -> Vec<String> {
        const MAX_DEPTH: usize = 100;
        match &imports[index].state {
            State::Done(full) => return full.clone(),
            State::Busy => return Vec::new(),
            State::New => {}
        }
        if depth == MAX_DEPTH {
            self.names.too_many = true;
            return Vec::new();
        }
        imports[index].state = State::Busy;
        let path = std::mem::take(&mut imports[index].path);
        // In `use a::a`, the first `a` is something else.
        let is_own_name = imports[index].name == path.first().copied();
        let is_defined =
            path.len() > 1 && path.first().is_some_and(|a| self.top().types.contains(a));
        let others = path.first().and_then(|first| by_name.get(first));
        let mut full = Vec::new();
        if let Some(others) = others
            && !is_own_name
            && !is_defined
        {
            for &other in others.iter().take(MAX_NAMES) {
                let start = self.import(imports, by_name, other, depth + 1);
                full.extend(start.iter().map(|start| join(start, &path[1..])));
            }
        }
        if full.is_empty() {
            let space = if path.len() > 1 {
                Space::Type
            } else {
                Space::Any
            };
            full = self.full_names(&path, space).0;
        }
        self.limit(&mut full);
        imports[index].state = State::Done(full.clone());
        full
    }

    fn limit(&mut self, names: &mut Vec<String>) {
        if names.len() > MAX_NAMES {
            self.names.too_many = true;
            names.truncate(MAX_NAMES);
        }
    }

    /// The full names a path such as `a::b` can have where we are now. Also says
    /// if it starts with the name of an import.
    fn full_names(&self, path: &[&str], space: Space) -> (Vec<String>, bool) {
        self.full_names_at(path, space, 0)
    }

    fn full_names_at(&self, path: &[&str], space: Space, depth: usize) -> (Vec<String>, bool) {
        const MAX_DEPTH: usize = 20;
        let Some((&first, rest)) = path.split_first() else {
            return (Vec::new(), false);
        };
        if first.is_empty() {
            return (vec![self.outside(rest)], false);
        }
        if let Some(names) = self.after_keyword(path) {
            return (names, false);
        }
        let first_space = if rest.is_empty() { space } else { Space::Type };
        let mut guesses = Vec::new();
        for scope in self.scopes.iter().rev() {
            if scope.generics.contains(&first) {
                return (vec![path.join("::")], false);
            }
            if !rest.is_empty()
                && depth < MAX_DEPTH
                && let Some(target) = scope.aliases.get(first)
            {
                let target = self.texts(target);
                let (names, _) = self.full_names_at(&target, Space::Type, depth + 1);
                return (names.iter().map(|name| join(name, rest)).collect(), false);
            }
            let is_here = match first_space {
                Space::Type => scope.types.contains(first),
                Space::Value => scope.values.contains(first),
                Space::Any => scope.types.contains(first) || scope.values.contains(first),
                Space::Macro => false,
            };
            if is_here {
                return (vec![join(&scope.prefix, path)], false);
            }
            if let Some(names) = scope.imports.get(first) {
                return (names.iter().map(|name| join(name, rest)).collect(), true);
            }
            let stars = scope.stars.iter().take(MAX_STARS - guesses.len());
            guesses.extend(stars.map(|star| join(star, &[&["*"], path].concat())));
            if scope.is_module {
                break;
            }
        }
        let mut names = vec![match rest.is_empty() {
            true => first.to_owned(),
            false => self.outside(path),
        }];
        names.extend(guesses);
        (names, false)
    }

    /// The full name of something in another package.
    fn outside(&self, path: &[&str]) -> String {
        match path.split_first() {
            Some((&first, rest)) => {
                let start = self.others.get(first).map_or(first, String::as_str);
                join(start, rest)
            }
            None => String::new(),
        }
    }

    /// The full names of a path such as `crate::a` or `super::super::a`.
    fn after_keyword(&self, path: &[&str]) -> Option<Vec<String>> {
        let (&first, mut rest) = path.split_first()?;
        let mut start = match first {
            "crate" => self.root.to_owned(),
            "self" | "super" => {
                let module = self.scopes.iter().rev().find(|scope| scope.is_module);
                module.map_or(String::new(), |scope| scope.prefix.clone())
            }
            "Self" => {
                let own = self.own_types.last()?;
                return Some(own.iter().map(|own| join(own, rest)).collect());
            }
            _ => return None,
        };
        let mut next = first;
        while next == "self" || next == "super" {
            if next == "super" {
                start.truncate(start.rfind("::").unwrap_or(start.len()));
            }
            next = match rest.split_first() {
                Some((&word @ ("self" | "super"), after)) => {
                    rest = after;
                    word
                }
                _ => "",
            };
        }
        Some(vec![join(&start, rest)])
    }

    /// Finds the full names of something that is not a variable.
    fn global(&mut self, id: NodeId, segments: &[Span], space: Space) {
        if segments.is_empty() {
            return;
        }
        let (mut names, is_import) = self.full_names(&self.texts(segments), space);
        if is_import {
            self.names.through_import.insert(id);
        }
        // A file can have very many names, so only a few guesses are kept.
        let is_short = |name: &String| name.len() < MAX_LENGTH;
        if names.len() > MAX_STARS || !names.iter().all(is_short) {
            self.names.too_many = true;
        }
        names.truncate(MAX_STARS);
        names.retain(is_short);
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
                Kind::Path { segments, .. } => self.global(id, segments, Space::Value),
                Kind::NamedType { segments, .. } => self.global(id, segments, Space::Type),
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

    /// Notes a definition in `owners`, which is a module or a type.
    fn record(&mut self, id: NodeId, owners: &[String], name: Span) -> Vec<String> {
        let name = self.text(name);
        let names: Vec<String> = owners.iter().map(|owner| join(owner, &[name])).collect();
        self.names
            .meanings
            .insert(id, Meaning::Global(names.clone()));
        self.names.definitions.push(id);
        names
    }

    fn visit(&mut self, id: NodeId) {
        let tree = self.tree;
        if tree.generics(id).is_empty() {
            self.all(tree.extra(id));
        }
        match tree.kind(id) {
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
                let owners = match self.is_in_type(id) {
                    true => self.own_types.last().cloned().unwrap_or_default(),
                    false => vec![self.prefix().to_owned()],
                };
                let full = self.record(id, &owners, *name);
                self.generic_scope(id, |this| {
                    this.scope(true, |this| {
                        this.top().prefix = full.into_iter().next().unwrap_or_default();
                        this.all(params);
                        this.maybe(result);
                        this.maybe(body);
                    });
                });
            }
            Kind::Global { name, .. } => {
                self.record(id, &[self.prefix().to_owned()], *name);
                self.children(id);
            }
            Kind::TypeDef { name, .. }
            | Kind::TypeAlias { name, .. }
            | Kind::Interface { name, .. } => {
                let full = self.record(id, &[self.prefix().to_owned()], *name);
                self.own_types.push(full);
                self.generic_scope(id, |this| {
                    this.children(id);
                });
                self.own_types.pop();
            }
            Kind::Impl {
                target,
                interface,
                items,
            } => self.generic_scope(id, |this| {
                if interface.is_some() {
                    this.names.impls.push(id);
                }
                this.maybe(interface);
                this.visit(*target);
                let mut own = this.names.globals(*target).to_vec();
                if own.is_empty() {
                    // Such as `[u8]`, which has no name.
                    let ty = tree.signature(tree.node(*target).span);
                    own.push(format!("<{ty}>"));
                }
                this.own_types.push(own);
                this.all(items);
                this.own_types.pop();
            }),
            Kind::Param { pattern, ty, .. } => {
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
                    _ => self.global(id, segments, Space::Value),
                }
            }
            Kind::NamedType { segments, types } => {
                self.all(types);
                self.global(id, segments, Space::Type);
            }
            // A macro is never a variable, even if one has the same name.
            Kind::Macro { path, args } | Kind::Attribute { path, args } => {
                if let Kind::Path { segments, .. } = tree.kind(*path) {
                    self.global(*path, segments, Space::Macro);
                }
                self.all(args);
            }
            Kind::MethodCall {
                receiver, method, ..
            } => {
                self.children(id);
                if tree.is_self(*receiver)
                    && let Some(own) = self.own_types.last()
                {
                    let method = self.text(*method);
                    let full = own.iter().map(|own| join(own, &[method])).collect();
                    self.names.meanings.insert(id, Meaning::Global(full));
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

    /// Whether a function belongs to a type or trait.
    fn is_in_type(&self, function: NodeId) -> bool {
        let parent = self.tree.node(function).parent;
        let kind = parent.map(|parent| self.tree.kind(parent));
        matches!(kind, Some(Kind::Impl { .. } | Kind::Interface { .. }))
    }
}

/// Joins `a::b` and `c` to `a::b::c`.
pub(crate) fn join(start: &str, rest: &[&str]) -> String {
    let mut path = start.to_owned();
    for part in rest {
        if !path.is_empty() {
            path.push_str("::");
        }
        path.push_str(part);
    }
    path
}
