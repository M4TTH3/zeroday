//! Finds the code that a rule means without the name of a function, such as a field.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use zeroday_ast::{File, FileId, Kind, NodeId, Place, Project, Tree, Type};

use crate::foreign;
use crate::library;
use crate::taint::{Argument, Called, Clean, Function, Origin, Picked, Taint, label};

/// Looks up the code for everything in a rule that is not the name of a function.
pub fn find(project: &Project, mut taint: Taint) -> Taint {
    let look = |function: &mut Function, role: Role| {
        let picked = match function.called {
            Called::Name(name) => match name.strip_suffix('!') {
                Some(name) => macros(project, name, function.label(), role),
                None => return,
            },
            Called::Method(_) | Called::Picked(_) => return,
            Called::Field(name) => field(project, name, role),
            Called::AnyOf(ref places, _) => any_of(project, places, function.label(), role),
        };
        function.called = Called::Picked(Arc::new(picked));
    };
    for source in &mut taint.sources {
        match &mut source.0 {
            Origin::PublicInputs => {
                let functions = project.public_functions();
                source.0 = inputs_of(project, functions, "public_inputs".to_owned());
            }
            Origin::InputsOf(functions, line) => {
                let functions = functions.iter().copied();
                source.0 = inputs_of(project, functions, label("inputs_of", line));
            }
            Origin::Function(function) => look(function, Role::Source),
            Origin::WebRequest | Origin::InputOfType(_) => {}
        }
    }
    let each = |arguments: &mut Vec<Argument>, role: Role| {
        for argument in arguments {
            look(&mut argument.function, role);
        }
    };
    each(&mut taint.sinks, Role::Sink);
    each(&mut taint.checks, Role::Other);
    each(&mut taint.passes, Role::Other);
    for cleaner in &mut taint.cleaners {
        if let Clean::Function(function) = &mut cleaner.0 {
            look(function, Role::Other);
        }
    }
    taint
}

fn any_of(project: &Project, places: &[Place], label: String, role: Role) -> Picked {
    let mut picked = Picked::new(label, true);
    let mut functions = HashSet::new();
    for &place in places {
        match project.file(place.file).tree.kind(place.node) {
            Kind::Function { .. } => functions.insert(place),
            // Nothing happens there, so without any other code the rule has a mistake.
            Kind::Param { .. } if role != Role::Source => false,
            _ => picked.sure.insert(place),
        };
    }
    if !functions.is_empty() {
        let can_guess = |call| foreign::can_be_own(project, call);
        for (call, is_sure) in project.calls().callers_of(&functions, can_guess) {
            match is_sure {
                true => picked.sure.insert(call),
                false => picked.maybe.insert(call),
            };
        }
    }
    picked
}

/// Every use of a macro. `name` has no `!`.
fn macros(project: &Project, name: &str, label: String, role: Role) -> Picked {
    let is_full = name.starts_with("crate::");
    let mut picked = Picked::new(label, is_full);
    // The code has no `use` for a `macro_rules` of your own, so its name stays short.
    let last = name.rsplit("::").next().unwrap_or(name);
    let has_own = !project.macros(last).is_empty();
    for (file, code) in project.files() {
        for node in code.tree.nodes() {
            if !matches!(code.tree.kind(node), Kind::Macro { .. }) {
                continue;
            }
            let place = Place { file, node };
            let is_own = has_own && project.full_names(place).iter().any(|name| name == last);
            if !project.is_named(place, name) && !(is_full && is_own) {
                continue;
            }
            // One of your own that has the same name by accident is not always safe.
            match role == Role::Other && !is_full && is_own {
                true => picked.maybe.insert(place),
                false => picked.sure.insert(place),
            };
        }
    }
    picked
}

fn inputs_of(
    project: &Project,
    functions: impl IntoIterator<Item = Place>,
    label: String,
) -> Origin {
    let mut picked = Picked::new(label, true);
    for function in functions {
        picked.sure.extend(inputs(project, function));
    }
    Origin::Function(Function {
        called: Called::Picked(Arc::new(picked)),
        after: None,
    })
}

fn inputs(project: &Project, function: Place) -> impl Iterator<Item = Place> {
    let params: &[NodeId] = match project.file(function.file).tree.kind(function.node) {
        Kind::Function { params, .. } | Kind::Closure { params, .. } => params,
        _ => &[],
    };
    let tree = &project.file(function.file).tree;
    let inputs = params.iter().filter(|&&param| match tree.kind(param) {
        Kind::Param { pattern, .. } => {
            let name = tree.kind(*pattern).name();
            name.is_none_or(|name| tree.text(name) != "self")
        }
        _ => false,
    });
    inputs.map(move |&node| Place { node, ..function })
}

/// What a rule wants to know about a field.
#[derive(Clone, Copy, PartialEq)]
enum Role {
    /// Where it is read, also as a part of the whole.
    Source,
    /// Where it is written.
    Sink,
    /// Where it is read by itself.
    Other,
}

/// The places with a field such as `crate::User::email`.
fn field(project: &Project, full_name: &'static str, role: Role) -> Picked {
    let (owner, name) = full_name.rsplit_once("::").unwrap_or(("", full_name));
    // Not everybody uses every type of a library, and `http::Parts::uri` is of one.
    let is_own = owner.starts_with("crate::") || !owner.starts_with(char::is_lowercase);
    let mut picked = Picked::new(full_name.to_owned(), is_own);
    let is_owner = |name: &str| project.name_ends_with(name, owner);
    let holders = match role {
        Role::Source => holders(project, is_owner),
        Role::Sink | Role::Other => HashSet::new(),
    };
    // `Token(text)` has no number in it.
    let is_number = name.starts_with(|c: char| c.is_ascii_digit());
    for (id, file) in project.files() {
        let has_it = is_number || role == Role::Source || file.tree.source().contains(name);
        let wanted = Wanted {
            project,
            id,
            file,
            owner,
            name,
            holders: &holders,
        };
        for node in file.tree.nodes().filter(|_| has_it) {
            match role {
                Role::Source => wanted.read(node, &mut picked),
                Role::Sink => wanted.written(node, &mut picked),
                Role::Other => wanted.read_alone(node, &mut picked),
            }
        }
    }
    picked
}

/// A field to look for in a file.
struct Wanted<'a> {
    project: &'a Project,
    id: FileId,
    file: &'a File,
    /// The type that has it.
    owner: &'a str,
    name: &'a str,
    /// See [`holders`].
    holders: &'a HashSet<String>,
}

impl Wanted<'_> {
    /// Adds `user.email`, and what `User { email }` takes out of a user.
    fn read_alone(&self, node: NodeId, picked: &mut Picked) {
        let tree = &self.file.tree;
        match tree.kind(node) {
            Kind::Field { .. } if !self.is_target(node) => self.add_if_ours(node, node, picked),
            Kind::Pattern {
                path: Some(ty),
                parts,
            } if self.is_owner(*ty) => {
                let parts = named(tree, parts, self.name);
                picked.sure.extend(parts.map(|part| self.place(part)));
            }
            _ => {}
        }
    }

    /// Adds the same, and all of a user that goes into code that we cannot read.
    fn read(&self, node: NodeId, picked: &mut Picked) {
        self.read_alone(node, picked);
        let (receiver, args) = match self.file.tree.kind(node) {
            Kind::MethodCall { receiver, args, .. } => (Some(*receiver), args),
            Kind::Call { args, .. } | Kind::Macro { args, .. } => (None, args),
            _ => return,
        };
        if !leaves(self.project, self.place(node)) {
            return;
        }
        let has_it = |name: &str| {
            self.project.name_ends_with(name, self.owner) || self.holders.contains(name)
        };
        let all = receiver.into_iter().chain(args.iter().copied());
        let whole = all.filter(|&arg| {
            let ty = self.project.type_of(self.place(arg));
            ty.is_some_and(|ty| ty.with_parts().any(|ty| has_it(&ty.name)))
        });
        picked.sure.extend(whole.map(|arg| self.place(arg)));
    }

    /// Adds what is written to it.
    fn written(&self, node: NodeId, picked: &mut Picked) {
        let tree = &self.file.tree;
        match tree.kind(node) {
            Kind::Field { .. } if self.is_target(node) => self.add_if_ours(node, node, picked),
            // `page.html.push_str(text)`
            Kind::MethodCall {
                receiver, method, ..
            } if library::adds_to_it(tree.text(*method)) => {
                self.add_if_ours(*receiver, node, picked);
            }
            Kind::New { ty, fields, .. } if self.is_owner(*ty) => {
                let parts = named(tree, fields, self.name);
                picked.sure.extend(parts.map(|part| self.place(part)));
            }
            // `Token(text)`
            Kind::Call { callee, args } if self.is_owner(*callee) => {
                let part = self.name.parse().ok().and_then(|n: usize| args.get(n));
                picked.sure.extend(part.map(|&part| self.place(part)));
            }
            _ => {}
        }
    }

    /// Adds some code if `field` is something like `user.email`. If nobody wrote down
    /// the type of the `user`, that is a guess.
    fn add_if_ours(&self, field: NodeId, code: NodeId, picked: &mut Picked) {
        let tree = &self.file.tree;
        let Kind::Field { of, name } = tree.kind(field) else {
            return;
        };
        if tree.text(*name) != self.name {
            return;
        }
        let ty = self.project.type_of(self.place(*of));
        let is_owner = |ty: &Type| self.project.name_ends_with(&ty.name, self.owner);
        match ty.map(|ty| ty.with_target().any(is_owner)) {
            Some(true) => picked.sure.insert(self.place(code)),
            Some(false) => false,
            None => picked.maybe.insert(self.place(code)),
        };
    }

    /// Whether some code names the type that has the field.
    fn is_owner(&self, ty: NodeId) -> bool {
        let mut names = self.file.names.globals(ty).iter();
        names.any(|name| self.project.name_ends_with(name, self.owner))
    }

    /// Whether this is the left side of an `=`.
    fn is_target(&self, node: NodeId) -> bool {
        let tree = &self.file.tree;
        let parent = tree.node(node).parent.map(|id| tree.kind(id));
        matches!(parent, Some(Kind::Assign { target, .. }) if *target == node)
    }

    fn place(&self, node: NodeId) -> Place {
        Place {
            file: self.id,
            node,
        }
    }
}

/// The names of all types that have one of the owners in them, such as an `App` with a
/// `config: Config`. If a log shows the `App`, it also shows what is in the `Config`.
fn holders(project: &Project, is_owner: impl Fn(&str) -> bool) -> HashSet<String> {
    let mut users: HashMap<&str, Vec<Place>> = HashMap::new();
    for (file, code) in project.files() {
        for node in code.tree.nodes() {
            if !matches!(code.tree.kind(node), Kind::TypeDef { .. }) {
                continue;
            }
            let used = code.tree.inside(node);
            let used = used.filter(|&id| matches!(code.tree.kind(id), Kind::NamedType { .. }));
            for name in used.flat_map(|id| code.names.globals(id)) {
                let users = users.entry(name).or_default();
                users.push(Place { file, node });
            }
        }
    }
    let mut todo: Vec<&str> = users.keys().copied().filter(|n| is_owner(n)).collect();
    let mut found = HashSet::new();
    while let Some(name) = todo.pop() {
        for &user in users.get(name).into_iter().flatten() {
            for name in project.full_names(user) {
                if found.insert(name.clone()) {
                    todo.extend(users.get_key_value(name.as_str()).map(|(name, _)| *name));
                }
            }
        }
    }
    found
}

/// Those of the parts of a struct that have this name. For `Token(text)` that is a number.
fn named<'a>(tree: &'a Tree, parts: &'a [NodeId], wanted: &'a str) -> impl Iterator<Item = NodeId> {
    let number: Option<usize> = wanted.parse().ok();
    // After `..` we do not know which one it is.
    let rest = parts
        .iter()
        .position(|&part| tree.text(tree.node(part).span) == "..");
    let parts = (0..).zip(parts.iter().copied());
    let parts = parts.filter(move |&(at, part)| match tree.kind(part) {
        Kind::Named { name, .. } => tree.text(*name) == wanted,
        _ => number.is_some_and(|number| at == number || rest.is_some_and(|rest| at > rest)),
    });
    parts.map(|(_, part)| part)
}

/// Whether a call gives a whole value to code that we cannot read, as in
/// `log(&user)`. For `user.clone()` it stays the same value.
fn leaves(project: &Project, call: Place) -> bool {
    let tree = &project.file(call.file).tree;
    let name = tree.kind(tree.name_node(call.node)).name();
    let name = name.map_or("", |name| tree.text(name));
    let names = project.full_names(call);
    !library::keeps_fields(name)
        && !names.iter().any(|name| project.is_own(name))
        && project.calls().definitions(project, call).is_empty()
}
