//! Finds the code that a rule means without the name of a function, such as a field.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use zeroday_ast::{
    CallFact, ExitKind, File, FileId, Kind, NodeId, Place, Project, Tree, Type, VariableId, ends,
    macro_name,
};

use crate::foreign;
use crate::shown;
use crate::taint::{
    Argument, Called, Clean, Function, NameFit, Origin, Picked, Taint, Which, label,
};

/// Looks up the code for everything in a rule that is not the name of a function. For one
/// of your own functions, it also finds the calls where that name is not enough.
pub fn find(project: &Project, mut taint: Taint) -> Taint {
    let through_errors = taint.through_errors;
    let look = |function: &mut Function, role: Role, which: Which| {
        function.fit = role.fit();
        let picked = match function.called {
            Called::Name(name) => {
                let found = by_name(project, name, role);
                (function.called, function.own) = (found.called, found.own);
                return;
            }
            Called::Method(_) | Called::Picked(_) => return,
            Called::Field(name) => field(project, name, role),
            Called::AnyOf(ref places, _) => any_of(project, places, function.label(), role, which),
            Called::ValueOf(ref places, _) if matches!(role, Role::Source | Role::Cleaner) => {
                any_of(project, places, function.label(), role, which)
            }
            Called::ValueOf(ref places, _) => {
                let mut picked = value_of(project, places, function.label());
                if through_errors {
                    let errors = places.iter().flat_map(|&place| errors_of(project, place));
                    picked.errors.extend(errors);
                }
                picked
            }
        };
        function.called = Called::Picked(Arc::new(picked));
    };
    for source in &mut taint.sources {
        match &mut source.0 {
            Origin::PublicInputs => {
                let functions = project.exported_functions();
                source.0 = origin(inputs_of(project, functions, "public_inputs".to_owned()));
            }
            Origin::InputsOf(functions, line) => {
                let all = functions.iter().copied();
                let picked = inputs_of(project, all, label("inputs_of", line));
                source.0 = origin(with_names(project, picked, functions));
            }
            Origin::Function(function) => look(function, Role::Source, Which::All),
            Origin::Numbers(numbers) => *source = numbers.find(project),
            Origin::WebRequest | Origin::InputOfType(_) => {}
        }
    }
    let each = |arguments: &mut Vec<Argument>, role: Role| {
        for argument in arguments {
            look(&mut argument.function, role, argument.which);
        }
    };
    each(&mut taint.sinks, Role::Sink);
    each(&mut taint.checks, Role::Check);
    each(&mut taint.part_checks, Role::Check);
    for check in &mut taint.part_checks {
        // A project that compares nothing is no mistake in the rule.
        if let Called::Picked(picked) = &mut check.function.called {
            Arc::make_mut(picked).is_own = false;
        }
    }
    each(&mut taint.passes, Role::Check);
    for cleaner in &mut taint.cleaners {
        match &mut cleaner.0 {
            Clean::Function(function) => look(function, Role::Cleaner, Which::All),
            Clean::Argument(Argument { function, which }) => {
                look(function, Role::Cleaner, *which);
            }
            Clean::Numbers => {}
        }
    }
    taint
}

/// A function or macro by its full name.
fn by_name(project: &Project, name: &'static str, role: Role) -> Function {
    let mut function = Function::new(Called::Name(name));
    function.fit = role.fit();
    match name.strip_suffix('!') {
        Some(name) => {
            let picked = match role {
                Role::Library => macros_for_sure(project, name, function.label()),
                _ => macros(project, name, function.label(), role),
            };
            function.called = Called::Picked(Arc::new(picked));
        }
        None => function.own = own(project, name, role).map(Arc::new),
    }
    function
}

/// The function that a library file describes, where nothing else may have its name.
pub fn trusted(project: &Project, name: &'static str) -> Function {
    by_name(project, name, Role::Library)
}

/// Whether a method with this full name is not always the one that runs. For
/// `impl Tidy for Cleaner { fn tidy(self) {} }`, Rust takes that one before the
/// `fn tidy(&self)` of the `Cleaner`. This only knows the methods of the project.
pub fn has_a_rival(project: &Project, name: &str) -> bool {
    let (owner, last) = name.rsplit_once("::").unwrap_or(("", name));
    let around = |at: Place| {
        let tree = &project.file(at.file).tree;
        tree.node(at.node).parent.map(|around| tree.kind(around))
    };
    let is_of_trait = |at: &Place| {
        matches!(
            around(*at),
            Some(Kind::Impl {
                interface: Some(_),
                ..
            })
        )
    };
    // The file is about the one of the type, if there is one.
    let mut functions = project.exactly_named(name);
    if !functions.iter().all(is_of_trait) {
        functions.retain(|at| !is_of_trait(at));
    }
    let Some(own) = functions
        .iter()
        .filter_map(|&at| self_rank(project, at))
        .max()
    else {
        return false;
    };
    let is_for_others = |at: Place| {
        let file = project.file(at.file);
        match around(at) {
            Some(Kind::Impl {
                interface, target, ..
            }) => {
                let names = file.names.globals(*target);
                // Nobody knows what `impl<T> Tidy for T` is for.
                let is_known = names.iter().all(|name| name.contains("::"));
                let is_it = names.iter().any(|name| project.is_exactly(name, owner));
                interface.is_none() || is_known && !names.is_empty() && !is_it
            }
            Some(Kind::Interface { .. }) => {
                matches!(file.tree.kind(at.node), Kind::Function { body: None, .. })
            }
            _ => true,
        }
    };
    let mut others = project.calls().with_last_name(last).iter();
    others.any(|&at| self_rank(project, at).is_some_and(|rank| rank < own) && !is_for_others(at))
}

/// Rust first looks for methods that take a `self`, then a `&self`, and then a `&mut self`. `None`
/// for a function without one.
fn self_rank(project: &Project, function: Place) -> Option<u8> {
    let tree = &project.file(function.file).tree;
    let Kind::Function { params, .. } = tree.kind(function.node) else {
        return None;
    };
    let first = *params.first().filter(|_| project.is_method(function))?;
    let text = tree.text(tree.node(first).span);
    let ty = text.split_once(':').map_or(text, |(_, ty)| ty.trim_start());
    Some(match (ty.starts_with('&'), ty.contains("mut ")) {
        (false, _) => 0,
        (true, false) => 1,
        (true, true) => 2,
    })
}

/// The function that a library file describes, also where it is only possible that this is the one.
pub fn possible(project: &Project, name: &'static str) -> Function {
    by_name(project, name, Role::Sink)
}

/// The calls of the project's own functions with this name. `None` if there is no such
/// function.
fn own(project: &Project, name: &str, role: Role) -> Option<Picked> {
    if !name.starts_with("crate::") && !project.is_own(name) {
        return None;
    }
    let mut functions = role.fit().all(project, name);
    if !role.is_safe()
        && let Some((owner, method)) = name.rsplit_once("::")
    {
        functions.extend(in_impls_of(project, owner, method));
    }
    let is_function = |at: &Place| {
        let code = project.file(at.file).tree.kind(at.node);
        matches!(code, Kind::Function { .. })
    };
    let functions: HashSet<Place> = functions.into_iter().filter(is_function).collect();
    (!functions.is_empty()).then(|| {
        let mut picked = Picked::new(name.to_owned(), true);
        add_callers(project, &functions, role, &mut picked);
        picked
    })
}

/// The method with this name in each `impl` of a trait.
fn in_impls_of(project: &Project, owner: &str, method: &str) -> Vec<Place> {
    let mut found = Vec::new();
    for (file, code) in project.files() {
        let tree = &code.tree;
        for node in tree.nodes() {
            let Kind::Impl {
                interface: Some(interface),
                items,
                ..
            } = tree.kind(node)
            else {
                continue;
            };
            let mut names = code.names.globals(*interface).iter();
            if names.any(|name| project.name_ends_with(name, owner)) {
                let name = |item: NodeId| tree.kind(item).name().map(|name| tree.text(name));
                let items = items.iter().filter(|&&item| name(item) == Some(method));
                found.extend(items.map(|&node| Place { file, node }));
            }
        }
    }
    found
}

fn add_callers(project: &Project, functions: &HashSet<Place>, role: Role, picked: &mut Picked) {
    let can_guess = |call| foreign::guess(project, call);
    for (call, is_sure) in project.calls().callers_of(functions, can_guess) {
        match is_sure {
            true => picked.sure.insert(call),
            false => picked.maybe.insert(call),
        };
    }
    // Nobody knows what those without code do, so they make nothing safe.
    if !role.is_safe() {
        add_declared(project, functions, picked);
    }
}

/// Adds the calls of functions without code. Those of a trait can have it in a macro, and
/// others are in a library, as in `extern "C" { fn run(..); }`.
fn add_declared(project: &Project, functions: &HashSet<Place>, picked: &mut Picked) {
    let is_declared = |at: &&Place| {
        let code = project.file(at.file).tree.kind(at.node);
        matches!(code, Kind::Function { body: None, .. })
    };
    let declared = functions.iter().filter(is_declared);
    let names: HashSet<String> = declared.flat_map(|&at| project.full_names(at)).collect();
    if names.is_empty() {
        return;
    }
    let is_last = |method: &str| {
        names
            .iter()
            .any(|name| name.rsplit("::").next() == Some(method))
    };
    for (file, code) in project.files() {
        for node in code.tree.nodes() {
            let place = Place { file, node };
            let method = match code.tree.kind(node) {
                Kind::MethodCall { method, .. } => Some(code.tree.text(*method)),
                Kind::Call { .. } => None,
                _ => continue,
            };
            if names.iter().any(|name| project.is_named(place, name)) {
                picked.sure.insert(place);
            } else if method.is_some_and(is_last)
                && project.method_names(place).is_empty()
                && foreign::can_be_own(project, place)
            {
                // Nobody wrote down the type, or it is the `T` of `fn f<T: Store>(x: T)`.
                picked.maybe.insert(place);
            }
        }
    }
}

/// If nothing came out of the code that a rule found, for example because nobody calls
/// these functions, the label also says which code that was.
fn with_names(project: &Project, mut picked: Picked, places: &[Place]) -> Picked {
    const SHOWN: usize = 3;

    if !picked.is_empty() || places.is_empty() {
        return picked;
    }
    let name = |&place: &Place| {
        let tree = &project.file(place.file).tree;
        let text = || tree.signature(tree.node(place.node).span);
        project
            .full_names(place)
            .into_iter()
            .next()
            .unwrap_or_else(text)
    };
    let mut names: Vec<String> = places.iter().take(SHOWN).map(name).collect();
    if places.len() > SHOWN {
        names.push(format!("{} more", places.len() - SHOWN));
    }
    picked.label = format!("{} ({})", picked.label, names.join(", "));
    picked
}

fn any_of(project: &Project, places: &[Place], label: String, role: Role, which: Which) -> Picked {
    let mut picked = Picked::new(label, true);
    let mut functions = HashSet::new();
    let mut values = HashSet::new();
    for &place in places {
        match project.file(place.file).tree.kind(place.node) {
            Kind::Function { .. } => functions.insert(place),
            Kind::FieldDef { .. } => {
                for name in field_names(project, place) {
                    picked.add_all(field(project, &name, role));
                }
                false
            }
            // Nobody gives data to a constant.
            Kind::Global { .. } if role == Role::Sink => false,
            Kind::Global { .. } => values.insert(place),
            // Nothing happens there, so without any other code the rule has a mistake.
            Kind::Param { .. } if role != Role::Source => false,
            // Nothing goes in, so it can only be about what comes out. But the `x` in `x.send()`
            // is still there for a rule that names it.
            Kind::Call { args, .. } | Kind::MethodCall { args, .. }
                if role == Role::Sink && which == Which::All && args.is_empty() =>
            {
                picked.results.insert(place)
            }
            _ => picked.sure.insert(place),
        };
    }
    if !functions.is_empty() {
        add_callers(project, &functions, role, &mut picked);
    }
    if !values.is_empty() {
        add_uses(project, &values, &mut picked);
    }
    with_names(project, picked, places)
}

/// The full names of a field, such as `crate::User::email` or `crate::Event::Login::email`.
fn field_names(project: &Project, field: Place) -> Vec<String> {
    let tree = &project.file(field.file).tree;
    let text_of = |node: NodeId| tree.kind(node).name().map(|name| tree.text(name));
    let mut names = Vec::new();
    let mut part = field.node;
    for around in tree.around(field.node) {
        let (Kind::TypeDef { parts, .. } | Kind::Variant { parts, .. }) = tree.kind(around) else {
            continue;
        };
        let number = parts.iter().position(|&other| other == part);
        let number = number.unwrap_or_default().to_string();
        names.push(text_of(part).map_or(number, str::to_owned));
        if matches!(tree.kind(around), Kind::TypeDef { .. }) {
            names.reverse();
            let owner = Place {
                node: around,
                ..field
            };
            let owners = project.full_names(owner).into_iter();
            let name = names.join("::");
            return owners.map(|owner| format!("{owner}::{name}")).collect();
        }
        part = around;
    }
    Vec::new()
}

/// Adds every place with the name of one of these constants.
fn add_uses(project: &Project, constants: &HashSet<Place>, picked: &mut Picked) {
    let names = constants.iter().flat_map(|&at| project.full_names(at));
    let names: HashSet<String> = names.collect();
    for (file, code) in project.files() {
        let uses = code.tree.nodes().filter(|&node| {
            let is_path = matches!(code.tree.kind(node), Kind::Path { .. });
            is_path
                && code
                    .names
                    .globals(node)
                    .iter()
                    .any(|name| names.contains(name))
        });
        picked.sure.extend(uses.map(|node| Place { file, node }));
    }
}

fn value_of(project: &Project, places: &[Place], label: String) -> Picked {
    let mut picked = Picked::new(label, true);
    for &Place { file, node } in places {
        let tree = &project.file(file).tree;
        let found = match tree.kind(node) {
            Kind::Function { body, .. } => body.map_or(Vec::new(), |body| results(tree, body)),
            Kind::Closure { body, .. } => results(tree, *body),
            Kind::Param { .. } => Vec::new(),
            _ => vec![node],
        };
        for node in found {
            picked.add_value(project, Place { file, node });
        }
    }
    with_names(project, picked, places)
}

/// Everything that can come out of the body of a function.
fn results(tree: &Tree, body: NodeId) -> Vec<NodeId> {
    let mut found = tree.branch_values(body);
    found.retain(|&node| {
        !matches!(
            tree.kind(node),
            Kind::Return { .. } | Kind::Block { label: None, .. }
        )
    });
    each_in_body(tree, body, |node| {
        if let Kind::Return { value } = tree.kind(node) {
            found.extend(*value);
        }
    });
    found
}

/// Where a function or closure returns with an error without a `return`, as with a `?`.
fn errors_of(project: &Project, function: Place) -> Vec<Place> {
    let file = project.file(function.file);
    let mut found = Vec::new();
    let body = match *file.tree.kind(function.node) {
        Kind::Function { body, .. } => body,
        Kind::Closure { body, .. } => Some(body),
        _ => None,
    };
    let Some(body) = body else {
        return found;
    };
    each_in_body(&file.tree, body, |node| {
        let place = Place { node, ..function };
        let is_exit = match file.tree.kind(node) {
            Kind::OrReturn { .. } => true,
            Kind::Macro { .. } => matches!(ends(project, place), Some((ExitKind::Error, _))),
            _ => false,
        };
        found.extend(is_exit.then_some(place));
    });
    found
}

/// Looks at all code of a function, but not at that of others in there. A `return` in one of
/// those is not one of this function.
fn each_in_body(tree: &Tree, body: NodeId, mut look: impl FnMut(NodeId)) {
    let mut todo = vec![body];
    while let Some(node) = todo.pop() {
        if matches!(
            tree.kind(node),
            Kind::Function { .. } | Kind::Closure { .. } | Kind::Async { .. }
        ) {
            continue;
        }
        look(node);
        tree.each_child(node, &mut |child| todo.push(child));
    }
}

/// Every use of a macro. `name` has no `!`.
fn macros(project: &Project, name: &str, label: String, role: Role) -> Picked {
    let is_full = name.starts_with("crate::");
    let mut picked = Picked::new(label, is_full || project.is_own(name));
    // The code has no `use` for a `macro_rules` of your own, so its name stays short.
    let last = name.rsplit("::").next().unwrap_or(name);
    let own = project.macros(last);
    let has_own = !own.is_empty();
    // Another module can have one that does something else.
    let has_several = own.iter().any(|at| at.file != own[0].file);
    let package = name.split_once("::").map(|(package, _)| package);
    let is_everywhere = !has_own && package.is_some_and(|name| passes_macros(project, name));
    for (file, code) in project.files() {
        for node in code.tree.nodes() {
            if !matches!(code.tree.kind(node), Kind::Macro { .. }) {
                continue;
            }
            let place = Place { file, node };
            let is_short = || project.full_names(place).iter().any(|name| name == last);
            let is_own = has_own && is_short();
            let is_named = role.fit().is_named(project, place, name);
            if !is_named && !(is_full && is_own) && !(is_everywhere && is_short()) {
                continue;
            }
            // One of your own that has the same name by accident is not always safe.
            match role.is_safe() && is_own && (!is_full || has_several) {
                true => picked.maybe.insert(place),
                false => picked.sure.insert(place),
            };
        }
    }
    picked
}

/// Every use of a macro that is surely the one of a library file. `name` has no `!`.
fn macros_for_sure(project: &Project, name: &str, label: String) -> Picked {
    let is_own = name.starts_with("crate::") || project.is_own(name);
    let mut picked = Picked::new(label, is_own);
    let last = name.rsplit("::").next().unwrap_or(name);
    // A `clean!` is the closest `macro_rules! clean` above it, whatever else has that name. So for
    // one of your own, there can only be this one.
    let is_this = |own: &[Place]| match own {
        [only] => {
            let names = project.names_of_macro(last, *only);
            !names.is_empty() && names.iter().all(|own| project.is_exactly(own, name))
        }
        _ => false,
    };
    let is_this = is_this(project.macros(last));
    let imports = match is_own {
        true => Vec::new(),
        false => macro_imports(project),
    };
    for (file, code) in project.files() {
        for node in code.tree.nodes() {
            let Kind::Macro { path, .. } = code.tree.kind(node) else {
                continue;
            };
            let place = Place { file, node };
            let here = code.tree.text(code.tree.node(*path).span);
            let has_rival = || !here.contains("::") && !project.macros(here).is_empty();
            let is_short = || here == last && project.full_names(place) == [last];
            let is_it = match project.is_exactly_named(place, name) {
                true => is_this || !has_rival(),
                false if is_own => is_this && is_short(),
                false => is_short() && !has_rival() && comes_from(project, &imports, file, name),
            };
            if is_it {
                picked.sure.insert(place);
            }
        }
    }
    picked
}

/// An `extern crate log` with a `#[macro_use]`.
struct MacroImport<'a> {
    at: Place,
    package: &'a str,
    /// Those in `#[macro_use(info, warn)]`, or `None` for all.
    only: Option<Vec<&'a str>>,
}

fn macro_imports(project: &Project) -> Vec<MacroImport<'_>> {
    let mut found = Vec::new();
    for (file, code) in project.files() {
        let tree = &code.tree;
        for node in tree.nodes() {
            let Kind::Import { path, .. } = tree.kind(node) else {
                continue;
            };
            let Some(&package) = path.first() else {
                continue;
            };
            let only = tree.extra(node).iter().find_map(|&id| match tree.kind(id) {
                Kind::Attribute { path, .. } if tree.text(tree.node(*path).span) == "macro_use" => {
                    let words = tree.tokens(tree.node(id).span).iter();
                    let words = words.map(|&token| tree.text(token));
                    let words = words.skip_while(|&word| word != "macro_use").skip(1);
                    let names = words.filter(|word| word.starts_with(char::is_alphabetic));
                    Some(names.collect::<Vec<_>>())
                }
                _ => None,
            });
            if let Some(only) = only {
                found.push(MacroImport {
                    at: Place { file, node },
                    package: tree.text(package),
                    only: (!only.is_empty()).then_some(only),
                });
            }
        }
    }
    found
}

/// Whether a short macro name in a file is the one of a library, such as `log::info`. So its
/// package has to be the only one with macros for everybody. Rust only takes that line in the file
/// where a program or library starts.
fn comes_from(project: &Project, imports: &[MacroImport], file: FileId, name: &str) -> bool {
    let Some((package, last)) = name.split_once("::") else {
        return false;
    };
    let is_it = |import: &MacroImport| {
        import.package == package
            && project.is_always_there(import.at)
            && import.only.as_ref().is_none_or(|only| only.contains(&last))
    };
    let starts = project.starts_of(file);
    !last.contains("::")
        && !starts.is_empty()
        && starts.iter().all(|&start| {
            let here = imports.iter().filter(|import| import.at.file == start);
            let mut here = here.peekable();
            here.peek().is_some() && here.all(is_it)
        })
}

/// Whether every file has the macros of a package, after `#[macro_use] extern crate log;`.
fn passes_macros(project: &Project, package: &str) -> bool {
    project.files().any(|(_, file)| {
        let tree = &file.tree;
        let is_macro_use = |&id: &NodeId| {
            matches!(tree.kind(id), Kind::Attribute { path, .. }
                if tree.text(tree.node(*path).span) == "macro_use")
        };
        tree.nodes().any(|id| match tree.kind(id) {
            Kind::Import { path, .. } => {
                path.first().is_some_and(|&name| tree.text(name) == package)
                    && tree.extra(id).iter().any(is_macro_use)
            }
            _ => false,
        })
    })
}

fn inputs_of(
    project: &Project,
    functions: impl IntoIterator<Item = Place>,
    label: String,
) -> Picked {
    let mut picked = Picked::new(label, true);
    for function in functions {
        picked.sure.extend(inputs(project, function));
    }
    picked
}

fn origin(picked: Picked) -> Origin {
    Origin::Function(Function::found(picked))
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
    Cleaner,
    /// The same.
    Check,
    /// What a library file of a user says about a call.
    Library,
}

impl Role {
    /// Whether it makes data safe.
    fn is_safe(self) -> bool {
        matches!(self, Role::Cleaner | Role::Check | Role::Library)
    }

    fn fit(self) -> NameFit {
        match self {
            Role::Source | Role::Sink => NameFit::Possible,
            Role::Cleaner | Role::Check => NameFit::Sure,
            Role::Library => NameFit::Exact,
        }
    }
}

/// The places with a field such as `crate::User::email`.
fn field(project: &Project, full_name: &str, role: Role) -> Picked {
    let (owner, name) = full_name.rsplit_once("::").unwrap_or(("", full_name));
    // Not everybody uses every type of a library, and `http::Parts::uri` is of one.
    let is_own = owner.starts_with("crate::")
        || !owner.starts_with(char::is_lowercase)
        || project.is_own(owner);
    let mut picked = Picked::new(full_name.to_owned(), is_own);
    let is_owner = |name: &str| project.name_ends_with(name, owner);
    let holders = match role {
        Role::Source => holders(project, is_owner),
        Role::Sink | Role::Cleaner | Role::Check | Role::Library => HashSet::new(),
    };
    // `Token(text)` has no number in it.
    let is_number = name.starts_with(|c: char| c.is_ascii_digit());
    for (id, file) in project.files() {
        let has_it = is_number || role == Role::Source || file.tree.source().contains(name);
        let mut wanted = Wanted {
            project,
            id,
            file,
            owner,
            name,
            role,
            holders: &holders,
            aliases: HashSet::new(),
        };
        if role == Role::Sink && has_it {
            wanted.aliases = wanted.aliases();
        }
        for node in file.tree.nodes().filter(|_| has_it) {
            match role {
                Role::Source => wanted.read(node, &mut picked),
                Role::Sink => wanted.written(node, &mut picked),
                Role::Cleaner | Role::Check | Role::Library => wanted.read_alone(node, &mut picked),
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
    role: Role,
    /// See [`holders`].
    holders: &'a HashSet<String>,
    /// The variables such as `x` after `let x = &mut page.html`.
    aliases: HashSet<VariableId>,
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
        // For `all.get(0)`, the result still has the field in its type. So what counts is where
        // that goes, which can be only the other half of a tuple.
        let gives_it = receiver.is_some() && self.has_it(self.place(node));
        if gives_it || !leaves(self.project, self.place(node)) {
            return;
        }
        let all = receiver.into_iter().chain(args.iter().copied());
        let whole = all.filter(|&arg| self.has_it(self.place(arg)));
        let mut whole: Vec<NodeId> = whole.collect();
        if !whole.is_empty() {
            let hidden = self.hidden_in_text(node, receiver, args);
            whole.retain(|arg| !hidden.contains(arg));
        }
        picked.sure.extend(whole.iter().map(|&arg| self.place(arg)));
    }

    /// Whether the type of some code has the field in it, or another type that does.
    fn has_it(&self, code: Place) -> bool {
        let ty = self.project.type_of(code);
        ty.is_some_and(|ty| self.is_with_it(&ty))
    }

    fn is_with_it(&self, ty: &Type) -> bool {
        let has_it = |name: &str| self.is_name_of_owner(name) || self.holders.contains(name);
        ty.with_parts().any(|ty| has_it(&ty.name))
    }

    /// What some code only puts into a text with your own `impl Debug` or `impl Display`, if
    /// that does not show the field.
    fn hidden_in_text(
        &self,
        node: NodeId,
        receiver: Option<NodeId>,
        args: &[NodeId],
    ) -> HashSet<NodeId> {
        let tree = &self.file.tree;
        let shown: Vec<(NodeId, &str)> = match (tree.kind(node), receiver) {
            (Kind::Macro { path, .. }, _)
                if macro_name(self.project, self.file, *path).is_some() =>
            {
                let shown = tree.shown_in_macro(args).into_iter();
                shown.map(|(number, how)| (args[number], how)).collect()
            }
            (Kind::MethodCall { method, .. }, Some(receiver))
                if tree.text(*method) == "to_string" && args.is_empty() =>
            {
                vec![(receiver, "Display")]
            }
            _ => Vec::new(),
        };
        let (hidden, open): (Vec<_>, Vec<_>) = shown
            .into_iter()
            .partition(|&(code, how)| self.is_hidden(self.place(code), how));
        let mut hidden: HashSet<NodeId> = hidden.into_iter().map(|(code, _)| code).collect();
        // `{user:?} {user}` can show it in one of the two.
        open.iter().for_each(|(code, _)| {
            hidden.remove(code);
        });
        hidden
    }

    /// Whether the text of a value surely does not show the field, also not in a part of it.
    fn is_hidden(&self, code: Place, how: &str) -> bool {
        let project = self.project;
        let mut todo = vec![(code, how)];
        let mut seen = HashSet::new();
        while let Some((code, how)) = todo.pop() {
            let Some(ty) = project.type_of(code) else {
                return false;
            };
            let ty = shown::own_type(&ty);
            // In a `Page<User>`, the type of a field is only `T`.
            if ty.args.iter().any(|arg| self.is_with_it(arg)) {
                return false;
            }
            if let Some(shown) = shown::fields_in_text(project, ty, how) {
                if shown.iter().any(|one| self.leads(&one.owner, &one.field)) {
                    return false;
                }
                continue;
            }
            // `#[derive(Debug)]` asks each field.
            let is_owner = self.is_name_of_owner(&ty.name);
            if is_owner || !shown::is_derived(project, &ty.name, how) {
                return false;
            }
            for (_, part) in self.parts_of(&ty.name) {
                if !self.is_known(part) {
                    return false;
                }
                if self.has_it(part) && seen.insert(part) {
                    todo.push((part, "Debug"));
                }
            }
        }
        true
    }

    fn is_known(&self, code: Place) -> bool {
        let ty = self.project.type_of(code);
        ty.is_some_and(|ty| ty.with_parts().all(Type::is_known))
    }

    /// The fields of a struct or of a case, each with its name or number, or the cases of an enum.
    fn parts_of(&self, ty: &str) -> Vec<(String, Place)> {
        let mut parts = Vec::new();
        let places = self.project.defined(ty).iter();
        for &ty in places.chain(self.project.cases(ty)) {
            let tree = &self.project.file(ty.file).tree;
            let (Kind::TypeDef { parts: all, .. } | Kind::Variant { parts: all, .. }) =
                tree.kind(ty.node)
            else {
                continue;
            };
            parts.extend(all.iter().enumerate().map(|(number, &node)| {
                let name = tree
                    .kind(node)
                    .name()
                    .map(|name| tree.text(name).to_owned());
                (
                    name.unwrap_or_else(|| number.to_string()),
                    Place { node, ..ty },
                )
            }));
        }
        parts
    }

    /// Whether a field of a type is the one we look for, or can have it inside.
    fn leads(&self, ty: &str, field: &str) -> bool {
        if self.is_name_of_owner(ty) && field == self.name {
            return true;
        }
        let parts = self.parts_of(ty);
        let mut parts = parts.iter().filter(|(name, _)| name == field).peekable();
        // We do not know a field that is not there, such as one behind a `Deref`.
        parts.peek().is_none() || parts.any(|&(_, part)| !self.is_known(part) || self.has_it(part))
    }

    /// Adds what is written to it.
    fn written(&self, node: NodeId, picked: &mut Picked) {
        let tree = &self.file.tree;
        match tree.kind(node) {
            Kind::Field { .. } if self.is_target(node) => self.add_if_ours(node, node, picked),
            // `*x = text` after `let x = &mut page.html`
            Kind::Unary { value, .. } if self.is_target(node) && self.is_alias(*value) => {
                picked.sure.insert(self.place(node));
            }
            // `page.html.push_str(text)`
            Kind::MethodCall {
                receiver, method, ..
            } if self
                .project
                .effect_of(tree.text(*method))
                .is(CallFact::Fills) =>
            {
                self.add_if_ours(*receiver, node, picked);
                if self.is_alias(*receiver) {
                    picked.sure.insert(self.place(node));
                }
            }
            // `mem::replace(&mut page.html, text)`
            Kind::Call { args, .. } if self.swaps(node) => {
                let &[a, b] = &args[..] else {
                    return;
                };
                for (field, other) in [(a, b), (b, a)] {
                    if let Kind::Borrow { value, .. } = *tree.kind(field) {
                        let mut found = Picked::new(String::new(), true);
                        self.add_if_ours(value, other, &mut found);
                        if !found.is_empty() {
                            picked.add_value(self.project, self.place(other));
                        }
                    }
                }
            }
            Kind::New { ty, fields, .. } if self.is_owner(*ty) => {
                for part in named(tree, fields, self.name) {
                    picked.add_value(self.project, self.place(part));
                }
            }
            // `Token(text)`
            Kind::Call { callee, args } if self.is_owner(*callee) => {
                let part = self.name.parse().ok().and_then(|n: usize| args.get(n));
                if let Some(&part) = part {
                    picked.add_value(self.project, self.place(part));
                }
            }
            // `texts.map(Token)`
            Kind::Path { .. } if self.is_owner(node) && !self.is_called(node) => {
                picked.sure.insert(self.place(node));
            }
            _ => {}
        }
    }

    fn aliases(&self) -> HashSet<VariableId> {
        let tree = &self.file.tree;
        let alias = |node| {
            let Kind::Let {
                pattern,
                value: Some(value),
                ..
            } = *tree.kind(node)
            else {
                return None;
            };
            let Kind::Borrow {
                value: field,
                mutable: true,
            } = *tree.kind(value)
            else {
                return None;
            };
            let mut picked = Picked::new(String::new(), true);
            self.add_if_ours(field, field, &mut picked);
            let variable = self.file.names.variable(pattern);
            variable.filter(|_| !picked.is_empty())
        };
        tree.nodes().filter_map(alias).collect()
    }

    fn is_alias(&self, node: NodeId) -> bool {
        let variable = self.file.names.variable(node);
        variable.is_some_and(|variable| self.aliases.contains(&variable))
    }

    /// Whether this is `mem::replace` or `mem::swap`.
    fn swaps(&self, call: NodeId) -> bool {
        let names = ["std::mem::replace", "std::mem::swap"];
        let mut names = names.iter();
        names.any(|name| self.project.is_named(self.place(call), name))
    }

    /// Whether this is the `f` in `f(x)`.
    fn is_called(&self, node: NodeId) -> bool {
        let tree = &self.file.tree;
        let parent = tree.node(node).parent.map(|id| tree.kind(id));
        matches!(parent, Some(Kind::Call { callee, .. }) if *callee == node)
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
        let is_owner = |ty: &Type| self.is_name_of_owner(&ty.name);
        // Without a field of that name, it is the one of what a `Deref` leads to.
        let is_deref = |ty: &Type| {
            let places = self.project.defined(&ty.name).iter();
            let mut types = places.filter_map(|at| {
                let tree = &self.project.file(at.file).tree;
                match tree.kind(at.node) {
                    Kind::TypeDef { parts, .. } => Some((tree, parts)),
                    _ => None,
                }
            });
            types.any(|(tree, parts)| named_parts(tree, parts, self.name).next().is_none())
        };
        match ty.map(|ty| {
            (
                ty.with_target().any(is_owner),
                ty.with_target().any(is_deref),
            )
        }) {
            Some((true, _)) => picked.sure.insert(self.place(code)),
            Some((false, false)) => false,
            _ => picked.maybe.insert(self.place(code)),
        };
    }

    /// Whether some code names the type that has the field.
    fn is_owner(&self, ty: NodeId) -> bool {
        let mut names = self.file.names.globals(ty).iter();
        names.any(|name| self.is_name_of_owner(name))
    }

    fn is_name_of_owner(&self, name: &str) -> bool {
        self.role.fit().fits(self.project, name, self.owner)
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

/// The fields of a type with this name or number.
fn named_parts<'a>(
    tree: &'a Tree,
    parts: &'a [NodeId],
    wanted: &'a str,
) -> impl Iterator<Item = NodeId> {
    let parts = parts.iter().enumerate();
    let parts = parts.filter(move |&(at, &part)| match tree.kind(part) {
        Kind::FieldDef {
            name: Some(name), ..
        } => tree.text(*name) == wanted,
        _ => wanted.parse() == Ok(at),
    });
    parts.map(|(_, &part)| part)
}

/// Whether a call gives a whole value to code that we cannot read, as in
/// `log(&user)`. For `user.clone()` it stays the same value.
fn leaves(project: &Project, call: Place) -> bool {
    let tree = &project.file(call.file).tree;
    let name = tree.kind(tree.name_node(call.node)).name();
    let name = name.map_or("", |name| tree.text(name));
    // `Admin(user)` still has the user. But `user.to_string()` is code that we do not have,
    // also if the type is yours.
    let names = project.full_names(call);
    let has_code =
        |name: &String| !project.defined(name).is_empty() || !project.cases(name).is_empty();
    !project.effect_of(name).is(CallFact::SameFields)
        && !names.iter().any(has_code)
        && project.calls().named_targets(project, call).is_empty()
}
