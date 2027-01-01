//! Works out what each name in a file refers to.
//!
//! A name is either a variable or something with a full name, such as
//! `sqlx::query`. The rules here are the ones Rust uses for scopes and imports.
//!
//! After `use a::*`, any `b` may be `a::b`. That is written as `a::*::b` until
//! `exports` has seen all files and knows what `a` has.

use std::borrow::Borrow;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::sync::{Arc, OnceLock};

use crate::from_outside::{FromOutside, from_outside};
use crate::made_types::{self, MadeTypes};
use crate::modules::{Home, Package};
use crate::{Kind, NodeId, Span, Tree};

/// How many full names one name can have. Real code has a few at most.
pub(crate) const MAX_NAMES: usize = 32;

/// How long a full name can be.
pub(crate) const MAX_LENGTH: usize = 1_000;

/// How many `use a::*` lines are looked at for one name.
const MAX_STARS: usize = 256;

/// How many full names one file can have. A normal one has a few thousand.
const MAX_IN_FILE: usize = 500_000;

/// The number of a variable in its file. Two variables with the same name have
/// different numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VariableId(pub(crate) u32);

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

/// Whether a module has something.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Has {
    #[default]
    No,
    /// It has a `#[cfg]`, or a macro makes it. So the search has to go on, or
    /// code that is never compiled could hide the real thing.
    Maybe,
    Yes,
}

/// Who can use something in a module.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Access {
    /// The module itself, and all modules in it.
    pub inside: Has,
    /// Everybody else.
    pub outside: Has,
}

impl Access {
    /// Adds another thing with the same name.
    fn add(&mut self, other: Access) {
        self.inside = self.inside.max(other.inside);
        self.outside = self.outside.max(other.outside);
    }
}

/// Something that a module imports.
#[derive(Clone, Debug)]
pub(crate) struct Passed {
    /// Its full name.
    pub name: String,
    pub access: Access,
}

/// What a module gives to code that uses it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Module {
    pub types: HashMap<String, Access>,
    pub values: HashMap<String, Access>,
    /// The cases of its enums, such as `Shape::Circle`.
    pub cases: HashSet<String>,
    /// For `type A = b::C`, the full names of `b::C`.
    pub aliases: HashMap<String, Vec<String>>,
    pub imports: HashMap<String, Vec<Passed>>,
    /// Modules it imports everything from.
    pub stars: Vec<Passed>,
    /// Other packages that were given a new name for all files.
    pub crates: HashMap<String, Vec<String>>,
}

/// Modules by their full name.
pub(crate) type Modules = HashMap<String, Module>;

impl Module {
    pub fn has(&self, name: &str, space: Space) -> Access {
        has(&self.types, &self.values, name, space)
    }

    pub fn add(&mut self, other: Module) {
        for (all, more) in [
            (&mut self.types, other.types),
            (&mut self.values, other.values),
        ] {
            for (name, access) in more {
                all.entry(name).or_default().add(access);
            }
        }
        self.cases.extend(other.cases);
        self.stars.extend(other.stars);
        for (all, more) in [
            (&mut self.aliases, other.aliases),
            (&mut self.crates, other.crates),
        ] {
            for (name, full) in more {
                all.entry(name).or_default().extend(full);
            }
        }
        for (name, passed) in other.imports {
            self.imports.entry(name).or_default().extend(passed);
        }
    }
}

fn has<K: Borrow<str> + Eq + Hash>(
    types: &HashMap<K, Access>,
    values: &HashMap<K, Access>,
    name: &str,
    space: Space,
) -> Access {
    let mut access = Access::default();
    if matches!(space, Space::Type | Space::Any) {
        access.add(types.get(name).copied().unwrap_or_default());
    }
    if matches!(space, Space::Value | Space::Any) {
        access.add(values.get(name).copied().unwrap_or_default());
    }
    access
}

/// What stands for the `*` in a name that may come from `use a::*`.
pub(crate) const STAR: &str = "::*::";

/// Goes in front of a full name if something else can have the same short name.
/// `exports` then looks at the next one too, and removes the mark.
pub(crate) const UNSURE: char = '?';

fn marked(name: String, has: Has) -> String {
    match has == Has::Yes || name.starts_with(UNSURE) {
        true => name,
        false => format!("{UNSURE}{name}"),
    }
}

/// Where a file belongs, and what its code can use.
#[derive(Clone, Copy)]
pub(crate) struct Surroundings<'a> {
    pub home: &'a Home,
    pub package: Option<&'a Package>,
}

impl Surroundings<'_> {
    /// What we call a package that has the name `name` in this code.
    fn package<'n>(&'n self, name: &'n str) -> &'n str {
        let others = self.package.map(|package| &package.others);
        others
            .and_then(|others| others.get(name))
            .map_or(name, String::as_str)
    }

    /// Whether code can use a package by this name.
    fn may_be_package(&self, name: &str) -> bool {
        self.package.is_none() || self.is_package(name)
    }

    /// The same, but only if we are sure.
    fn is_package(&self, name: &str) -> bool {
        matches!(name, "std" | "core" | "alloc")
            || self.package.is_some_and(|own| {
                own.dependencies.contains(name) || own.others.contains_key(name) || own.name == name
            })
    }
}

/// How the full names of one thing were found.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Origin {
    /// The names before `pub use` was followed. If one comes from `use a::*`,
    /// this also has how long the `a` is.
    pub written: Vec<(String, Option<usize>)>,
    /// The full names without those that are a guess, because a `use b::*` of
    /// another package may have them.
    pub certain: Vec<String>,
}

impl Origin {
    fn of(names: &[String]) -> Self {
        Origin {
            written: names.iter().map(|name| (name.clone(), None)).collect(),
            certain: names.to_vec(),
        }
    }
}

/// A full name the way the file has it. For `use crate::web::Json` that is
/// `crate::web::Json`, even if `web` only passes on `axum::Json`.
#[derive(Clone, Copy)]
pub(crate) struct Written<'a> {
    pub name: &'a str,
    /// The `a` of the `use a::*` that it comes from.
    pub star: Option<&'a str>,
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
    /// Every import, one for each name.
    imports: Vec<NodeId>,
    /// How the names were found, if that is not clear from the names.
    pub(crate) origins: HashMap<NodeId, Arc<Origin>>,
    /// For a `use a::*`, other packages that `a` has a `pub use b::*` for.
    pub(crate) brings: HashMap<NodeId, Vec<String>>,
    /// Names that are short because of an import in this file.
    through_import: HashSet<NodeId>,
    variables: Vec<NodeId>,
    /// For a variable that is not always created, what its name means without it.
    otherwise: HashMap<VariableId, VariableId>,
    /// The same, but at once the last one that it can be. Code can have thousands of them, and going
    /// through all of them for each name takes long.
    first_versions: HashMap<VariableId, VariableId>,
    /// The nodes of each variable, found the first time somebody asks.
    uses: OnceLock<HashMap<VariableId, Vec<NodeId>>>,
    /// What each closure uses from outside, found the first time somebody asks.
    from_outside: OnceLock<FromOutside>,
    /// Every `macro_rules`.
    macros: Vec<NodeId>,
    /// The full names of the modules written inside this file.
    modules: Vec<String>,
    /// Which of those each `mod` is.
    module_numbers: HashMap<NodeId, usize>,
    /// Whether some names were left out because there are far too many.
    pub(crate) too_many: bool,
}

impl Names {
    /// Looks up every name in a file. Also gives what each module has.
    pub(crate) fn of(tree: &Tree, around: Surroundings) -> (Self, Modules) {
        let mut resolver = Resolver {
            tree,
            around,
            left: Cell::new(MAX_IN_FILE),
            names: Names::default(),
            modules: Modules::new(),
            made: MadeTypes::of(tree),
            scopes: Vec::new(),
            own_types: Vec::new(),
        };
        let Kind::File { items } = tree.kind(tree.root()) else {
            return (resolver.names, resolver.modules);
        };
        let is_sure = !around.home.is_conditional && !tree.is_conditional(tree.root());
        resolver.module(around.home.module.clone(), items, is_sure);
        resolver.names.too_many |= resolver.left.get() == 0;
        (resolver.names, resolver.modules)
    }

    /// Adds what the names are if the file is another module too.
    pub(crate) fn add(&mut self, other: Names) {
        for (id, meaning) in other.meanings {
            if let Some(Meaning::Global(known)) = self.meanings.get_mut(&id)
                && let Meaning::Global(names) = meaning
            {
                let (own, more) = (self.origins.get(&id), other.origins.get(&id));
                if own.is_some() || more.is_some() {
                    let all = |origin: Option<&Arc<Origin>>, names: &[String]| {
                        origin.map_or_else(|| Origin::of(names), |origin| (**origin).clone())
                    };
                    let mut origin = all(own, known);
                    let more = all(more, &names);
                    origin.written.extend(more.written);
                    origin.certain.extend(more.certain);
                    self.origins.insert(id, origin.into());
                }
                let new = names.into_iter().filter(|name| !known.contains(name));
                let new: Vec<String> = new.collect();
                known.extend(new);
            }
        }
        for (id, names) in other.brings {
            self.brings.entry(id).or_default().extend(names);
        }
        self.too_many |= other.too_many;
    }

    /// The module some code is in, if that is written in this file.
    pub(crate) fn module_at(&self, tree: &Tree, id: NodeId) -> Option<usize> {
        let span = tree.node(id).span;
        let mut around = std::iter::once(id).chain(tree.around(id));
        // An attribute above a module is not inside it.
        around.find_map(|id| {
            let number = self.module_numbers.get(&id)?;
            tree.node(id).span.contains(span).then_some(*number)
        })
    }

    /// The full names of the modules written inside the file.
    pub(crate) fn module_names(&self) -> impl Iterator<Item = &str> {
        self.modules.iter().map(String::as_str)
    }

    pub(crate) fn module_name(&self, index: usize) -> &str {
        &self.modules[index]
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

    /// The full names the way the file has them.
    pub(crate) fn written(&self, id: NodeId) -> impl Iterator<Item = Written<'_>> {
        let origin = self.origins.get(&id);
        let known = origin.into_iter().flat_map(|origin| &origin.written);
        let known = known.map(|(name, star)| Written {
            name,
            star: star.map(|end| &name[..end]),
        });
        let same = if origin.is_none() {
            self.globals(id)
        } else {
            &[]
        };
        known.chain(same.iter().map(|name| Written { name, star: None }))
    }

    /// The full names, and those before a `pub use` was followed.
    pub fn with_written(&self, id: NodeId) -> impl Iterator<Item = &str> {
        let written = self.written(id).map(|written| written.name);
        self.globals(id).iter().map(String::as_str).chain(written)
    }

    /// The full names without guesses.
    pub(crate) fn certain(&self, id: NodeId) -> &[String] {
        match self.origins.get(&id) {
            Some(origin) => &origin.certain,
            None => self.globals(id),
        }
    }

    /// The node that creates a variable. With `#[cfg(unix)] let a = 1; #[cfg(windows)] let a = 2;`
    /// that is only the last one, and [`Names::each_version`] has the others.
    pub fn created_at(&self, variable: VariableId) -> NodeId {
        self.variables[variable.0 as usize]
    }

    /// Every node that creates or uses a variable, sorted by number.
    pub fn uses_of(&self, variable: VariableId) -> &[NodeId] {
        let uses = self.uses.get_or_init(|| {
            let mut uses: HashMap<VariableId, Vec<NodeId>> = HashMap::new();
            for (&node, meaning) in &self.meanings {
                let Meaning::Variable(first) = meaning else {
                    continue;
                };
                let all = self.each_version(*first);
                all.for_each(|one| uses.entry(one).or_default().push(node));
            }
            uses.values_mut().for_each(|nodes| nodes.sort_unstable());
            uses
        });
        uses.get(&variable).map_or(&[], Vec::as_slice)
    }

    /// For the second `a` in `let a = 1; #[cfg(unix)] let a = 2;`, gives the
    /// first one.
    pub fn otherwise(&self, variable: VariableId) -> Option<VariableId> {
        self.otherwise.get(&variable).copied()
    }

    /// A variable, and all others that it can be in another build, from the last one to the first
    /// one. For the `a` in `f(a)` after `let a = 1; #[cfg(unix)] let a = 2;`, these are two. Who
    /// says that some code is fine because of what a variable is has to look at each of them.
    pub fn each_version(&self, variable: VariableId) -> impl Iterator<Item = VariableId> + '_ {
        std::iter::successors(Some(variable), |&one| self.otherwise(one))
    }

    /// The last one that [`Names::each_version`] gives, without going through the others.
    pub fn first_version(&self, variable: VariableId) -> VariableId {
        let first = self.first_versions.get(&variable);
        first.copied().unwrap_or(variable)
    }

    /// The variables that some code uses, and that are created outside of it. `code` is a closure,
    /// an `async` block or a macro. They are in the order in which the code names them, and `tree`
    /// is the one of this file.
    pub fn used_from_outside(&self, tree: &Tree, code: NodeId) -> &[VariableId] {
        let all = self.from_outside.get_or_init(|| {
            from_outside(tree, |node| {
                let variable = self.variable(node)?;
                Some((variable, self.created_at(variable)))
            })
        });
        all.get(&code).map_or(&[], Vec::as_slice)
    }

    /// [`Names::each_version`] of the variable that some code names. Empty if it names none.
    pub fn versions_of(&self, code: NodeId) -> impl Iterator<Item = VariableId> + '_ {
        let last = self.variable(code).into_iter();
        last.flat_map(|last| self.each_version(last))
    }

    /// Whether the name is only this short because of an import in the file.
    pub(crate) fn is_through_import(&self, id: NodeId) -> bool {
        self.through_import.contains(&id)
    }

    /// The functions, types, traits and constants in the file.
    pub fn definitions(&self) -> &[NodeId] {
        &self.definitions
    }

    /// Every `macro_rules` in the file.
    pub(crate) fn macros(&self) -> &[NodeId] {
        &self.macros
    }

    /// Every import in the file, such as the `a::b` and the `a::c` of `use a::{b, c}`.
    pub(crate) fn imports(&self) -> &[NodeId] {
        &self.imports
    }

    /// Every `impl Trait for Type` in the file.
    pub fn impls(&self) -> &[NodeId] {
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
    types: HashMap<&'t str, Access>,
    values: HashMap<&'t str, Access>,
    /// For `type A = b::C`, the parts of `b::C`.
    aliases: HashMap<&'t str, Vec<&'t [Span]>>,
    imports: HashMap<&'t str, Vec<Passed>>,
    stars: Vec<Passed>,
    /// For `extern crate a as b`, the `b`.
    crates: Vec<&'t str>,
    variables: HashMap<&'t str, VariableId>,
}

/// One import while its scope is being filled.
struct Import<'t> {
    id: NodeId,
    /// What it is called here. `None` for `use a::*`.
    name: Option<&'t str>,
    path: Vec<&'t str>,
    access: Access,
    state: State,
}

/// A definition or import in a scope.
struct Item {
    id: NodeId,
    access: Access,
}

enum State {
    New,
    Busy,
    Done(Vec<String>),
}

struct Resolver<'t> {
    tree: &'t Tree,
    around: Surroundings<'t>,
    /// How many more full names there is room for.
    left: Cell<usize>,
    names: Names,
    modules: Modules,
    /// The types that the macros of this file make.
    made: MadeTypes<'t>,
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

    /// `is_sure` is false if the module is not always compiled.
    fn module(&mut self, path: String, items: &[NodeId], is_sure: bool) {
        self.scopes.push(Scope {
            prefix: path.clone(),
            is_module: true,
            ..Scope::default()
        });
        self.define(items);
        if self.around.home.is_in_parts {
            // The other files of this module can have the names we need.
            let access = Access {
                inside: Has::Yes,
                outside: Has::No,
            };
            let name = self.around.home.module.clone();
            self.top().stars.push(Passed { name, access });
        }
        let module = self.describe_module(&path, items, is_sure);
        self.modules.entry(path).or_default().add(module);

        self.all(items);
        self.scopes.pop();
    }

    /// What the module of the current scope gives to other code.
    fn describe_module(&self, path: &str, items: &[NodeId], is_sure: bool) -> Module {
        let mut module = Module::default();
        let Some(scope) = self.scopes.last() else {
            return module;
        };
        let seen = |access: Access| match is_sure {
            true => access,
            false => Access {
                outside: access.outside.min(Has::Maybe),
                ..access
            },
        };
        let pass = |passed: &Passed| Passed {
            name: passed.name.clone(),
            access: seen(passed.access),
        };
        let owned = |names: &HashMap<&str, Access>| {
            let names = names.iter();
            names
                .map(|(&name, &access)| (name.to_owned(), seen(access)))
                .collect()
        };
        module.types = owned(&scope.types);
        module.values = owned(&scope.values);
        module.stars = scope.stars.iter().map(pass).collect();
        for (&name, passed) in &scope.imports {
            let passed = passed.iter().map(pass).collect();
            module.imports.insert(name.to_owned(), passed);
        }
        for (&name, targets) in &scope.aliases {
            let full = |target: &&[Span]| self.full_names(&self.texts(target), Space::Type).0;
            let full = targets.iter().flat_map(full).collect();
            module.aliases.insert(name.to_owned(), full);
        }
        if path == self.around.home.root {
            // `extern crate a as b` works in all files.
            for &name in &scope.crates {
                let passed = scope.imports.get(name).into_iter().flatten();
                let mut full: Vec<String> = passed.clone().map(|one| one.name.clone()).collect();
                if !passed.into_iter().any(|one| one.access.inside == Has::Yes) {
                    full.push(name.to_owned());
                }
                module.crates.insert(name.to_owned(), full);
            }
        }
        for Item { id, .. } in self.found_in_all(items) {
            if let Kind::TypeDef { name, parts } = self.tree.kind(id) {
                for &part in parts {
                    if let Kind::Variant { name: case, .. } = self.tree.kind(part) {
                        let (ty, case) = (self.text(*name), self.text(*case));
                        // All cases have the name of the enum in theirs.
                        if ty.len() + case.len() < MAX_LENGTH {
                            module.cases.insert(join(ty, &[case]));
                        }
                    }
                }
            }
        }
        module
    }

    /// Who can use something. `outer` is what has its attributes, such as the
    /// whole `use a::{b, c}`.
    fn access(&self, id: NodeId, outer: NodeId, in_macro: bool) -> Access {
        let tree = self.tree;
        let is_conditional = tree.is_conditional(id) || tree.is_conditional(outer);
        let inside = match in_macro || is_conditional {
            true => Has::Maybe,
            false => Has::Yes,
        };
        let is_shared = in_macro || tree.marks(id).shared;
        let outside = if is_shared { inside } else { Has::No };
        Access { inside, outside }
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
        for Item { id, access } in self.found_in_all(items) {
            let kind = tree.kind(id);
            if let Kind::Import { path, alias, star } = kind {
                let path = self.texts(path);
                let name = match (alias, star) {
                    (_, true) => None,
                    (Some(alias), _) => Some(self.text(*alias)),
                    (None, _) => path.last().copied(),
                };
                let mut words = tree.tokens(tree.node(id).span).iter().take(5);
                let is_crate = words.any(|&word| tree.text(word) == "extern");
                if let Some(name) = name
                    && is_crate
                    && path != [name]
                {
                    self.top().crates.push(name);
                }
                imports.push(Import {
                    id,
                    name,
                    path,
                    access,
                    state: State::New,
                });
                continue;
            }
            let Some(name) = kind.name().map(|name| self.text(name)) else {
                continue;
            };
            let is_value = match kind {
                Kind::Function { .. } | Kind::Global { .. } => true,
                Kind::TypeDef { parts, .. } => self.is_value(id, parts),
                _ => false,
            };
            let is_type = !matches!(kind, Kind::Function { .. } | Kind::Global { .. });
            let scope = self.top();
            if is_value {
                scope.values.entry(name).or_default().add(access);
            }
            if is_type {
                scope.types.entry(name).or_default().add(access);
            }
            if let Kind::TypeAlias { ty, .. } = kind
                && let Kind::NamedType { segments, .. } = tree.kind(*ty)
            {
                scope.aliases.entry(name).or_default().push(segments);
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
                let Import {
                    id, name, access, ..
                } = imports[index];
                let scope = self.top();
                let list = match name {
                    Some(name) => scope.imports.entry(name).or_default(),
                    None => &mut scope.stars,
                };
                let passed = full.iter().cloned();
                list.extend(passed.map(|name| Passed { name, access }));
                self.names.meanings.insert(id, Meaning::Global(full));
                self.names.imports.push(id);
            }
        }
    }

    /// Whether a type is also a function or value, as with `struct Id(u8);` and
    /// `struct Id;`.
    fn is_value(&self, id: NodeId, parts: &[NodeId]) -> bool {
        let is_unnamed =
            |&part: &NodeId| matches!(self.tree.kind(part), Kind::FieldDef { name: None, .. });
        match parts.is_empty() {
            true => self.text(self.tree.node(id).span).ends_with(';'),
            false => parts.iter().all(is_unnamed),
        }
    }

    fn found_in_all(&self, items: &[NodeId]) -> Vec<Item> {
        let mut found = Vec::new();
        for &item in items {
            self.find_in(item, false, &mut found);
        }
        found
    }

    /// The definitions and imports in a statement.
    fn find_in(&self, item: NodeId, in_macro: bool, found: &mut Vec<Item>) {
        let new = |id| Item {
            id,
            access: self.access(id, item, in_macro),
        };
        match self.tree.kind(item) {
            Kind::Import { .. }
            | Kind::Function { .. }
            | Kind::TypeDef { .. }
            | Kind::TypeAlias { .. }
            | Kind::Interface { .. }
            | Kind::Global { .. }
            | Kind::Module { .. } => found.push(new(item)),
            // `use a::{b, c}` and `extern "C" { fn a(); }`
            Kind::Other { children, .. } => {
                let is_name = |id: &&NodeId| {
                    let kind = self.tree.kind(**id);
                    matches!(
                        kind,
                        Kind::Import { .. } | Kind::Function { .. } | Kind::Global { .. }
                    )
                };
                found.extend(children.iter().filter(is_name).map(|&id| new(id)));
            }
            // Macros such as `cfg_rt! { mod a; }` pass on what is in them.
            Kind::Macro { path, args } => {
                if let Some(made) = self.made.by(self.tree, *path) {
                    let types = made.types.iter().map(|&id| Item {
                        id,
                        access: self.access(id, item, in_macro || !made.is_sure),
                    });
                    found.extend(types);
                    let given = made_types::given_name(self.tree, args);
                    let given = given.filter(|_| made.takes_a_name);
                    found.extend(given.map(|id| Item {
                        id,
                        access: self.access(id, item, true),
                    }));
                }
                for &arg in args {
                    match self.tree.kind(arg) {
                        Kind::Block { body, .. } => {
                            for &item in body {
                                self.find_in(item, true, found);
                            }
                        }
                        Kind::Module { .. } | Kind::Import { .. } | Kind::Function { .. } => {
                            self.find_in(arg, true, found);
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
        // After `use thiserror::Error`, the one in `use Error::*` is still your own `enum Error`.
        // The other one is only a macro then.
        let is_outer = path.len() > 1 || imports[index].name.is_none();
        let is_defined = is_outer
            && path.first().is_some_and(|a| {
                has(&self.top().types, &HashMap::new(), a, Space::Type).inside == Has::Yes
            });
        let others = path.first().and_then(|first| by_name.get(first));
        let mut full = Vec::new();
        let mut is_sure = false;
        if let Some(others) = others
            && !is_own_name
            && !is_defined
        {
            for &other in others.iter().take(MAX_NAMES) {
                let start = self.import(imports, by_name, other, depth + 1);
                let has = imports[other].access.inside;
                is_sure |= has == Has::Yes && !start.is_empty();
                full.extend(
                    start
                        .iter()
                        .map(|start| marked(join(start, &path[1..]), has)),
                );
            }
        }
        if !is_sure {
            let space = if is_outer { Space::Type } else { Space::Any };
            let mut names = self.full_names(&path, space).0;
            // With `use uuid::Uuid`, there cannot be a `use a::*` with another `uuid`.
            // The compiler would ask which one is meant.
            if path.len() > 1 && self.around.is_package(path[0]) {
                names.retain(|name| !name.contains(STAR));
            }
            full.extend(names);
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
        let is_type = matches!(first_space, Space::Type | Space::Any);
        let mut names: Vec<String> = Vec::new();
        // Everything but guesses, which come from a `*`.
        let mut was_found = false;
        let mut is_import = false;
        for scope in self.scopes.iter().rev() {
            if is_type && scope.generics.contains(&first) {
                // The marks tell a `T` from a type with that name.
                names.push(join(&format!("<{first}>"), rest));
                return (names, is_import);
            }
            let here = has(&scope.types, &scope.values, first, first_space).inside;
            if here != Has::No {
                was_found = true;
                match scope.aliases.get(first) {
                    Some(targets) if !rest.is_empty() && depth < MAX_DEPTH => {
                        for target in targets {
                            let target = self.texts(target);
                            let found = self.full_names_at(&target, Space::Type, depth + 1).0;
                            let full = found.iter().map(|name| marked(join(name, rest), here));
                            names.extend(full);
                        }
                    }
                    _ => names.push(marked(join(&scope.prefix, path), here)),
                }
                if here == Has::Yes {
                    self.count(&mut names);
                    return (names, is_import);
                }
            }
            if let Some(passed) = scope.imports.get(first) {
                is_import |= !was_found;
                was_found = true;
                let full = passed.iter();
                names.extend(full.map(|one| marked(join(&one.name, rest), one.access.inside)));
            }
            let stars = scope.stars.iter().take(MAX_STARS).map(|star| {
                let name = join(&star.name, &[&["*"], path].concat());
                marked(name, star.access.inside)
            });
            names.extend(stars);
            if scope.is_module || self.left.get() < names.len() {
                break;
            }
        }
        // It can still be another package, or something that is always there.
        let last = match rest.is_empty() {
            true => (!was_found).then(|| first.to_owned()),
            false => {
                let may_be_package = !was_found || self.around.may_be_package(first);
                let has = if was_found { Has::Maybe } else { Has::Yes };
                may_be_package.then(|| marked(self.outside(path), has))
            }
        };
        let last = last.filter(|name| !names.contains(name));
        names.extend(last);
        self.count(&mut names);
        (names, is_import)
    }

    /// Keeps one file from filling the memory with names.
    fn count(&self, names: &mut Vec<String>) {
        self.left.set(self.left.get().saturating_sub(names.len()));
        if self.left.get() == 0 {
            names.truncate(1);
        }
    }

    /// The full name of something in another package.
    fn outside(&self, path: &[&str]) -> String {
        match path.split_first() {
            Some((&first, rest)) => join(self.around.package(first), rest),
            None => String::new(),
        }
    }

    /// The full names of a path such as `crate::a` or `super::super::a`.
    fn after_keyword(&self, path: &[&str]) -> Option<Vec<String>> {
        let (&first, mut rest) = path.split_first()?;
        let mut start = match first {
            // `$crate` is how a macro says it.
            "crate" | "$crate" => self.around.home.root.clone(),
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

    /// The variable a name means. `is_called` is for `name(1)`.
    fn find_variable(&self, name: &str, is_called: bool) -> Option<VariableId> {
        for scope in self.scopes.iter().rev() {
            if let Some(&variable) = scope.variables.get(name) {
                return Some(variable);
            }
            // `{ use a::name; name(1) }` does not call the variable outside. If
            // nothing is called, `a::name` is more likely a module.
            let is_sure = |access: &Access| access.inside == Has::Yes;
            let imports = scope.imports.get(name).into_iter().flatten();
            let is_hidden = scope.values.get(name).is_some_and(is_sure)
                || is_called && imports.map(|one| &one.access).any(is_sure);
            if is_hidden || scope.is_function || scope.is_module {
                break;
            }
        }
        None
    }

    /// Creates the variables in the pattern of a `let` or an input. If that is
    /// not always compiled, their names can still mean something else.
    fn bind_from(&mut self, id: NodeId, pattern: NodeId) {
        let mut hidden: Vec<(&str, VariableId)> = Vec::new();
        if self.tree.is_conditional(id) {
            for part in self.tree.inside(pattern) {
                if let Kind::Binding { name, .. } = self.tree.kind(part) {
                    let name = self.text(*name);
                    hidden.extend(self.find_variable(name, false).map(|old| (name, old)));
                }
            }
        }
        self.bind(pattern);
        for (name, old) in hidden {
            let new = self.top().variables[name];
            self.names.otherwise.insert(new, old);
            let first = self.names.first_version(old);
            self.names.first_versions.insert(new, first);
        }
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
                    let number = self.names.modules.len();
                    self.names.module_numbers.insert(id, number);
                    self.names.modules.push(path.clone());
                    let is_sure = self.access(id, id, false).inside == Has::Yes;
                    self.module(path, items, is_sure);
                }
            }
            Kind::Function {
                name,
                params,
                result,
                body,
            } => {
                let owners = self.owners(id);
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
                let owners = self.owners(id);
                self.record(id, &owners, *name);
                self.children(id);
            }
            // The `type Item = User` in an `impl` belongs to the type, as `Self::Item`.
            Kind::TypeAlias { name, .. } => {
                let owners = self.owners(id);
                self.record(id, &owners, *name);
                self.generic_scope(id, |this| this.children(id));
            }
            Kind::TypeDef { name, .. } | Kind::Interface { name, .. } => {
                // `type Item = u8;` can be in an `impl`.
                let owners = self.owners(id);
                let full = self.record(id, &owners, *name);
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
                self.bind_from(id, *pattern);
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
                self.bind_from(id, *pattern);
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
                let parent = tree.node(id).parent.map(|parent| tree.kind(parent));
                let is_called = matches!(parent, Some(Kind::Call { callee, .. }) if *callee == id);
                match segments[..] {
                    [name]
                        if let Some(variable) = self.find_variable(self.text(name), is_called) =>
                    {
                        self.names.meanings.insert(id, Meaning::Variable(variable));
                    }
                    // In `make_parser!(Name)` it can be both.
                    _ if matches!(parent, Some(Kind::Macro { .. })) => {
                        self.global(id, segments, Space::Any)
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
            Kind::Other { name, .. } => {
                if *name == "macro_rules" {
                    self.names.macros.push(id);
                }
                self.children(id);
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

    /// What a function or constant belongs to. A type, a trait or a module.
    fn owners(&self, id: NodeId) -> Vec<String> {
        let parent = self.tree.node(id).parent;
        match parent.map(|parent| self.tree.kind(parent)) {
            Some(Kind::Impl { .. } | Kind::Interface { .. }) => {
                self.own_types.last().cloned().unwrap_or_default()
            }
            _ => vec![self.prefix().to_owned()],
        }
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
