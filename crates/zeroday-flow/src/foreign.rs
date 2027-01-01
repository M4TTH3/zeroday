//! Tells which values are made by another package, so that their methods are not
//! the project's own.

use zeroday_ast::{
    CallFact, File, Guess, Kind, LIST, Libraries, NodeId, Place, Project, TUPLE, Type, TypeFact,
    VariableId, also_has_those_of, is_text_or_list,
};

use crate::library;

/// Whether a method of an unknown type can be one of the project.
pub fn can_be_own(project: &Project, call: Place) -> bool {
    guess(project, call) != Guess::Nothing
}

/// Whether a method is one of another package, and not one that the project added.
pub fn is_of_others(project: &Project, call: Place) -> bool {
    let Kind::MethodCall { receiver, .. } = project.file(call.file).tree.kind(call.node) else {
        return false;
    };
    let value = Place {
        node: *receiver,
        ..call
    };
    made_by_others(project, value).is_some() && !can_be_own(project, call)
}

/// Which methods of the project one of an unknown type can be.
pub fn guess(project: &Project, call: Place) -> Guess {
    let file = project.file(call.file);
    let Kind::MethodCall {
        receiver,
        method,
        args,
        ..
    } = file.tree.kind(call.node)
    else {
        return Guess::Nothing;
    };
    let name = file.tree.text(*method);
    let value = Place {
        node: *receiver,
        ..call
    };
    let calls = project.calls();
    let ty = project.type_of(value);
    if let Some(ty) = ty.filter(|ty| is_text_or_list(&ty.name)) {
        return match calls.is_added_to(name, &ty.name) {
            true => Guess::Added(Some(ty.name)),
            false => Guess::Nothing,
        };
    }
    // Your `call` is only the one of tower if it is in an `impl Service`, which others call.
    let can_be = match project.effect_of(name).is(CallFact::OfServers) {
        true if calls.has_own(name) && !sends_a_request(project, call) => Guess::Own,
        false if library::is_likely_own(project.libraries(), name, file, args) => Guess::Any,
        _ => return Guess::Nothing,
    };
    if project.effect_of(name).is(CallFact::Answer) && is_a_wrapper(project, value) {
        return Guess::Nothing;
    }
    // Your trait can add a method to a type of others.
    match made_by_others(project, value) {
        None => can_be,
        Some(Foreign::Type(ty)) if calls.is_added_to(name, &ty) => Guess::Added(Some(ty)),
        Some(Foreign::Unknown) if can_be_added(project, call) => Guess::Added(None),
        Some(Foreign::Builder(ty)) => Guess::Builder(ty),
        Some(_) => Guess::Nothing,
    }
}

/// Whether a method of a type of others can be one that a trait of the project adds to it. After
/// `impl Record for lib::Package`, that is not so for a `reqwest::Client::builder()`.
pub fn can_be_added(project: &Project, call: Place) -> bool {
    let tree = &project.file(call.file).tree;
    let Kind::MethodCall {
        receiver, method, ..
    } = tree.kind(call.node)
    else {
        return false;
    };
    let (calls, name) = (project.calls(), tree.text(*method));
    if !calls.is_added(name) {
        return false;
    }
    let value = Place {
        node: *receiver,
        ..call
    };
    if let Some(ty) = project.type_of(value) {
        let is_it = |ty: &Type| {
            calls.adds_to(name, |added| match project.is_own(added) {
                true => ty.name == added,
                false => can_have_those_of(project.libraries(), &ty.name, added),
            })
        };
        return ty
            .with_target()
            .any(|ty| ty.parameter().is_some() || is_it(ty));
    }
    // Your own trait can give anything.
    let builder = start_of_builder(project, value, |name, _| calls.is_added(name));
    let made_by = builder.map_or(&[][..], |callee| {
        project.file(call.file).names.globals(callee)
    });
    let Some((ty, function)) = made_by.first().and_then(|name| name.rsplit_once("::")) else {
        return true;
    };
    let owner = last_of(ty);
    calls.adds_to(name, |added| {
        let last = last_of(added);
        // `Client::builder()` gives a `Builder`, a `ClientBuilder`, or a `Client`.
        let built = last.strip_suffix("Builder");
        let built = built.filter(|ty| function != "builder" || ["", owner].contains(ty));
        // The last step can give something else, as in `Request::builder().uri(a).body(b)`.
        let is_given = matches!(last, "Option" | "Path" | "PathBuf" | "Result");
        last == owner
            || built.is_some()
            || is_given
            || is_text_or_list(last)
            || are_together(ty, added)
    })
}

/// Whether a value can have the methods of another type of a library, both by their full names.
/// A type can turn into another one by itself, as a `PoolConnection` does into a `PgConnection`.
fn can_have_those_of(libraries: &Libraries, ty: &str, other: &str) -> bool {
    let [last, wanted] = [ty, other].map(last_of);
    if last == wanted || also_has_those_of(last).contains(&wanted) {
        return true;
    }
    // Of those in the standard library, we know all. A builder never does that.
    let is_std = ty.starts_with("std::") || libraries.type_is(last, TypeFact::OnlyItsOwn);
    if is_std || last.ends_with("Builder") {
        return false;
    }
    // A `SmolStr` is also a `str`. Somebody who has a `Path` always has it in another type.
    let is_in_another = matches!(
        wanted,
        "CStr" | "OsStr" | "Path" | "Utf8Path" | "str" | LIST
    );
    let do_a_job = [ty, other]
        .into_iter()
        .all(|ty| library::is_of_a_job(libraries, ty));
    is_in_another || are_together(ty, other) || do_a_job
}

/// Whether two types are from one package, or from two such as `hyper` and `hyper_util`.
fn are_together(one: &str, other: &str) -> bool {
    let start = |name: &str| {
        let package = name.split_once("::")?.0;
        Some(package.split('_').next().unwrap_or(package).to_owned())
    };
    let start_of_one = start(one);
    start_of_one.is_some() && start_of_one == start(other)
}

fn last_of(name: &str) -> &str {
    name.rsplit("::").next().unwrap_or(name)
}

/// The type of a value that another package made.
enum Foreign {
    /// Its last name.
    Type(String),
    /// The one that a macro made for your own type, which has this last name.
    Builder(String),
    Unknown,
}

/// How many steps of a chain to look at. No real one is longer.
const MAX_STEPS: usize = 100;

/// Looks if a value is made by another package, as in `Client::new().post(url).json(&form)`.
fn made_by_others(project: &Project, value: Place) -> Option<Foreign> {
    let file = project.file(value.file);
    let mut node = value.node;
    let mut is_direct = true;
    let mut is_built = false;
    let mut is_known_builder = false;
    // Whether somebody takes something out, as in `x.read()?`.
    let mut is_opened = false;
    // The methods that get something.
    let mut setters = Vec::new();
    for _ in 0..MAX_STEPS {
        node = match file.tree.kind(node) {
            Kind::Borrow { value, .. } => *value,
            Kind::OrReturn { value } => {
                is_opened = true;
                *value
            }
            // `let client = { let mut b = Client::builder(); b.timeout(1) };`
            Kind::Block {
                value: Some(value), ..
            } => *value,
            // What comes out of a request can be anything.
            Kind::Await { value } if matches!(file.tree.kind(*value), Kind::Call { .. }) => *value,
            Kind::Await { value: call }
                if is_a_transaction(
                    project,
                    Place {
                        node: *call,
                        ..value
                    },
                ) =>
            {
                return Some(Foreign::Unknown);
            }
            Kind::MethodCall {
                receiver,
                method,
                args,
                types,
            } => {
                let name = file.tree.text(*method);
                let is_same = matches!(name, "build" | "expect" | "unwrap");
                // `x.json(&form)` adds something, and `x.json()` gives something. Only a builder
                // has methods such as `no_proxy()` that say what to do.
                let gives_something = !is_same && (args.is_empty() || !types.is_empty());
                if gives_something && !is_known_builder {
                    let made = Place { node, ..value };
                    is_known_builder = !is_opened && is_a_builder(project, made);
                    if !is_known_builder {
                        return None;
                    }
                }
                if !is_same && !args.is_empty() {
                    setters.push(name);
                }
                is_direct = false;
                is_built |= name == "build";
                is_opened = matches!(name, "expect" | "unwrap");
                *receiver
            }
            // A tuple or an array only has the methods that a trait adds to it.
            Kind::Repeat { .. } if is_direct => return Some(Foreign::Type(LIST.to_owned())),
            Kind::List { .. } if is_direct => {
                let is_tuple = file.tree.text(file.tree.node(node).span).starts_with('(');
                let name = if is_tuple { TUPLE } else { LIST };
                return Some(Foreign::Type(name.to_owned()));
            }
            Kind::Call { callee, .. } => {
                let call = Place { node, ..value };
                let callee = Place {
                    node: *callee,
                    ..value
                };
                let made = made_by_a_call(project, call, is_direct, is_built);
                let may_be_yours = || {
                    let ty = type_with_a_made_up_builder(project, call, callee);
                    ty.is_some_and(|ty| !setters.iter().all(|name| is_a_setter(project, ty, name)))
                };
                // `Job::builder().name(x).finish(y)` can be your `Job` already.
                let is_builder = matches!(made, Some(Foreign::Builder(_)));
                return made.filter(|_| !is_builder || !may_be_yours());
            }
            Kind::Path { .. } => match let_of(file, node)? {
                (value, false) => value,
                (both, true) => {
                    let both = Place {
                        node: both,
                        ..value
                    };
                    let is_one = is_channel(project, both) || is_connection(project, both);
                    return is_one.then_some(Foreign::Unknown);
                }
            },
            _ => return None,
        };
    }
    None
}

/// The value in the `let` of a variable, and whether that is taken apart, as in
/// `let (tx, rx) = channel()`. A `tx` has its own methods.
fn let_of(file: &File, path: NodeId) -> Option<(NodeId, bool)> {
    let variable = file.names.variable(path)?;
    // In another build, it can be from somewhere else.
    if file.names.otherwise(variable).is_some() {
        return None;
    }
    let mut around = file.tree.around(file.names.created_at(variable));
    let mut next = || Some(file.tree.kind(around.next()?));
    match *next()? {
        Kind::Let { value, .. } => Some((value?, false)),
        Kind::Pattern { path: None, .. } => match *next()? {
            Kind::Let { value, .. } => Some((value?, true)),
            _ => None,
        },
        _ => None,
    }
}

/// Whether a value is still the builder of a library, as in `Client::builder().no_proxy()`. After
/// `build()` it is not, and for the one that a macro made for your own type, nobody knows. There, a
/// `finish()` can be what gives your type.
pub fn is_a_builder(project: &Project, value: Place) -> bool {
    // Your own trait can give anything.
    let is_added = |name: &str, args: &[NodeId]| args.is_empty() && project.calls().is_added(name);
    start_of_builder(project, value, is_added).is_some()
}

/// The function that made the builder in [`is_a_builder`]. `is_other` says which methods can give
/// something else, by their name and inputs.
fn start_of_builder(
    project: &Project,
    value: Place,
    is_other: impl Fn(&str, &[NodeId]) -> bool,
) -> Option<NodeId> {
    let file = project.file(value.file);
    let mut node = value.node;
    for _ in 0..MAX_STEPS {
        node = match file.tree.kind(node) {
            Kind::Borrow { value, .. }
            | Kind::Block {
                value: Some(value), ..
            } => *value,
            Kind::MethodCall {
                receiver,
                method,
                args,
                types,
            } => {
                let name = file.tree.text(*method);
                let comes_out = matches!(name, "build" | "expect" | "unwrap");
                if is_other(name, args) || comes_out || !types.is_empty() {
                    return None;
                }
                *receiver
            }
            Kind::Path { .. } => match let_of(file, node) {
                Some((value, false)) => value,
                _ => return None,
            },
            Kind::Call { callee, .. } => {
                let call = Place { node, ..value };
                let callee = Place {
                    node: *callee,
                    ..value
                };
                let is_one = makes_a_builder(file, callee.node)
                    && name_with_a_made_up_builder(project, call, callee).is_none();
                return is_one.then_some(callee.node);
            }
            _ => return None,
        };
    }
    None
}

/// Whether a function gives a builder, as `Client::builder` and `ClientBuilder::new` do.
fn makes_a_builder(file: &File, callee: NodeId) -> bool {
    let names = file.names.globals(callee);
    let is_one = |name: &String| {
        let mut parts = name.rsplit("::");
        let function = parts.next().unwrap_or("");
        function == "builder"
            || function.ends_with("_builder")
            || parts.next().is_some_and(|ty| ty.ends_with("Builder"))
    };
    !names.is_empty() && names.iter().all(is_one)
}

/// The same for what a function gives. `is_direct` is false after more calls, as in
/// `Client::builder().timeout(1)`, and `is_built` is true after a `build()`.
fn made_by_a_call(
    project: &Project,
    call: Place,
    is_direct: bool,
    is_built: bool,
) -> Option<Foreign> {
    let file = project.file(call.file);
    let Kind::Call { callee, args } = file.tree.kind(call.node) else {
        return None;
    };
    let at = |node: NodeId| Place { node, ..call };
    let is_ours = |&arg: &NodeId| is_ours(project, at(arg));
    if is_direct && let Some(ty) = wrapped_in(project, at(*callee)) {
        // The methods of what is in it can be yours.
        return (!args.iter().any(is_ours)).then_some(Foreign::Type(ty));
    }
    // What comes out of a list can be yours, but a list itself is not.
    let is_list = is_direct && is_a_container(project, at(*callee));
    // `Data::new(Store::new())` has the methods of your `Store`. What it builds is yours again.
    if !is_built && let Some(ty) = name_with_a_made_up_builder(project, call, at(*callee)) {
        return Some(Foreign::Builder(ty));
    }
    let is_foreign =
        is_list || is_made_elsewhere(project, at(*callee)) && !args.iter().any(is_ours);
    let name = file.names.globals(*callee).iter().next();
    let name = name.and_then(|name| name.rsplit_once("::"));
    // `File::options()` gives no `File`.
    let is_plain = |function| {
        matches!(
            function,
            "connect" | "connect_lazy" | "default" | "new" | "with_capacity"
        )
    };
    let ty = name.filter(|(_, function)| is_list || is_plain(function));
    let ty = ty.map(|(ty, _)| ty.rsplit("::").next().unwrap_or(ty));
    is_foreign.then(|| match ty.filter(|_| is_direct) {
        Some(ty) => Foreign::Type(ty.to_owned()),
        None => Foreign::Unknown,
    })
}

fn is_channel(project: &Project, value: Place) -> bool {
    let file = project.file(value.file);
    let Kind::Call { callee, .. } = file.tree.kind(value.node) else {
        return false;
    };
    let mut names = file.names.globals(*callee).iter();
    names.any(|name| {
        let last = name.rsplit("::").next().unwrap_or(name);
        !project.is_own(name) && library::is_shared(project.libraries(), last)
    })
}

/// Whether this is `pool.begin()` of a library for databases. It gives something with a
/// `commit` and a `rollback`.
fn is_a_transaction(project: &Project, value: Place) -> bool {
    let file = project.file(value.file);
    let Kind::MethodCall {
        receiver,
        method,
        args,
        ..
    } = file.tree.kind(value.node)
    else {
        return false;
    };
    let name = file.tree.text(*method);
    let calls = project.calls();
    let packages = ["sea_orm", "sqlx"];
    let pool = project.type_of(Place {
        node: *receiver,
        ..value
    });
    let is_from_there = |ty: &Type| {
        // Your own one has no `begin`, so it turns into one of theirs.
        project.is_own(&ty.name) || library::is_from(project.libraries(), &ty.name, &packages)
    };
    // Another library can give you a type of yours.
    let has_one = match pool {
        Some(ty) => ty.with_target().any(is_from_there),
        None => packages.iter().any(|name| project.can_use(name)),
    };
    let is_own = calls.has_own(name) || calls.is_added(name) || calls.is_declared(name);
    name == "begin" && args.is_empty() && has_one && !is_own
}

/// Whether this gives the two ends of a connection, as `socket.split()` does.
fn is_connection(project: &Project, value: Place) -> bool {
    let file = project.file(value.file);
    let Kind::MethodCall {
        receiver,
        method,
        args,
        ..
    } = file.tree.kind(value.node)
    else {
        return false;
    };
    // The `split` of a text gets an argument.
    let is_split = matches!(file.tree.text(*method), "into_split" | "split") && args.is_empty();
    let socket = Place {
        node: *receiver,
        ..value
    };
    let ty = project.type_of(socket).filter(|_| is_split);
    ty.is_some_and(|ty| {
        let is_known = ty.with_target().all(|ty| ty.is_known());
        // The ends of a `Pair<Node, Node>` can be your own.
        is_known && !ty.with_parts().any(|ty| project.is_own(&ty.name))
    })
}

/// The last name of the type in [`type_with_a_made_up_builder`].
fn name_with_a_made_up_builder(project: &Project, call: Place, callee: Place) -> Option<String> {
    let ty = type_with_a_made_up_builder(project, call, callee)?;
    let tree = &project.file(ty.file).tree;
    let name = tree.kind(ty.node).name()?;
    Some(tree.text(name).to_owned())
}

/// The `User` if this calls `User::builder` or `User::admin_builder` of your own `User`, and a
/// macro for builders made it. Then it also made the methods of the builder.
fn type_with_a_made_up_builder(project: &Project, call: Place, callee: Place) -> Option<Place> {
    let mut names = project.file(callee.file).names.globals(callee.node).iter();
    names.find_map(|name| {
        let (ty, function) = name.rsplit_once("::")?;
        let is_it = (function == "builder" || function.ends_with("_builder"))
            && project.defined(name).is_empty()
            // It can also be in a trait.
            && project.calls().named_targets(project, call).is_empty();
        let mut types = project.defined(ty).iter().copied();
        types.find(|&ty| is_it && (says_builder(project, ty) || !built_by(project, ty).is_empty()))
    })
}

/// Whether some code has something like `#[derive(Builder)]` or `#[builder]`. Your own macro can
/// give any type.
fn says_builder(project: &Project, code: Place) -> bool {
    let tree = &project.file(code.file).tree;
    let mut extra = tree.extra(code.node).iter();
    extra.any(|&extra| {
        let is_attribute = matches!(tree.kind(extra), Kind::Attribute { .. });
        is_attribute && tree.text(tree.node(extra).span).contains("uilder")
    })
}

/// The functions of a type that have a `#[builder]`.
fn built_by(project: &Project, ty: Place) -> Vec<NodeId> {
    let file = project.file(ty.file);
    let tree = &file.tree;
    let is_of_it = |function: NodeId| {
        let owner = tree.around(function).next().map(|id| tree.kind(id));
        let Some(Kind::Impl { target, .. }) = owner else {
            return false;
        };
        let mut names = file.names.globals(*target).iter();
        names.any(|name| project.defined(name).contains(&ty))
    };
    let functions = file.names.definitions().iter().copied();
    let says_so = |&node: &NodeId| says_builder(project, Place { node, ..ty }) && is_of_it(node);
    functions.filter(says_so).collect()
}

/// Whether a method of the builder that a macro made only sets something: a field of your type,
/// or an input of its function with a `#[builder]`.
fn is_a_setter(project: &Project, ty: Place, method: &str) -> bool {
    let tree = &project.file(ty.file).tree;
    let functions = built_by(project, ty);
    let inputs = functions.iter().flat_map(|&id| match tree.kind(id) {
        Kind::Function { params, .. } => &params[..],
        _ => &[],
    });
    let inputs = inputs.filter_map(|&id| match *tree.kind(id) {
        Kind::Param { pattern, .. } => Some(tree.text(tree.node(pattern).span)),
        _ => None,
    });
    let parts = match tree.kind(ty.node) {
        Kind::TypeDef { parts, .. } => &parts[..],
        _ => &[],
    };
    let fields = parts.iter().filter_map(|&id| tree.kind(id).name());
    let mut all = fields.map(|name| tree.text(name)).chain(inputs);
    // `maybe_name(None)` sets the `name` too.
    let set = method.strip_prefix("maybe_").unwrap_or(method);
    all.any(|name| name == set)
}

/// Whether this is how tower gives a request to a client or a server, as in
/// `service.call(request)`. The answer is not what the visitor sent.
pub fn sends_a_request(project: &Project, call: Place) -> bool {
    let file = project.file(call.file);
    let Kind::MethodCall { args, types, .. } = file.tree.kind(call.node) else {
        return false;
    };
    let ([arg], []) = (&args[..], &types[..]) else {
        return false;
    };
    // A layer often has a request of any type.
    let is_tower = file.tree.source().contains("tower");
    let mut node = *arg;
    for _ in 0..MAX_STEPS {
        // The answer to a `ServiceRequest` of actix still has the request in it.
        if let Some(ty) = project.type_of(Place { node, ..call }) {
            let is_request = ty.name.rsplit("::").next() == Some("Request");
            return is_request || is_tower && !is_text_or_list(&ty.name);
        }
        node = match file.tree.kind(node) {
            Kind::OrReturn { value }
            | Kind::MethodCall {
                receiver: value, ..
            } => *value,
            Kind::Path { .. } => {
                let variable = file.names.variable(node);
                let is_only = |one: &VariableId| file.names.otherwise(*one).is_none();
                let Some(variable) = variable.filter(is_only) else {
                    break;
                };
                let mut around = file.tree.around(file.names.created_at(variable));
                match around.next().map(|id| file.tree.kind(id)) {
                    Some(&Kind::Let {
                        value: Some(value), ..
                    }) => value,
                    _ => break,
                }
            }
            Kind::Call { callee, .. } => {
                let mut names = file.names.globals(*callee).iter();
                let is_request = names.any(|name| name.rsplit("::").nth(1) == Some("Request"));
                return is_request || is_tower;
            }
            _ => break,
        };
    }
    is_tower
}

/// Whether a function makes a standard list, map or text, as `HashMap::new()` does.
fn is_a_container(project: &Project, callee: Place) -> bool {
    let mut names = project.file(callee.file).names.globals(callee.node).iter();
    let mut is_one = names.len() > 0;
    is_one &= names.all(|name| {
        let ty = name.rsplit("::").nth(1).unwrap_or("");
        !project.is_own(name) && project.type_is(ty, TypeFact::OnlyItsOwn)
    });
    is_one
}

/// Whether a function is one of a type in another package. Not for a type that
/// holds others, such as a `Mutex` or a list.
fn is_made_elsewhere(project: &Project, callee: Place) -> bool {
    /// Those in the standard library.
    const MODULES: &[&str] = &["env", "fs", "io", "net", "path", "process", "time"];

    let file = project.file(callee.file);
    let Kind::Path { types, .. } = file.tree.kind(callee.node) else {
        return false;
    };
    let names = file.names.globals(callee.node);
    types.is_empty()
        && !names.is_empty()
        && names.iter().all(|name| {
            let ty = name.rsplit("::").nth(1).unwrap_or("");
            let mut from_start = name.split("::");
            // A macro may have made a `Store` that nobody imports.
            let is_from_nowhere = name.matches("::").count() < 2;
            let is_ours = project.is_own(name) || is_from_nowhere || name.starts_with('<');
            let is_plain = match from_start.next() {
                Some("std" | "core" | "alloc") => from_start
                    .next()
                    .is_some_and(|name| MODULES.contains(&name)),
                _ => true,
            };
            ty.starts_with(char::is_uppercase)
                && !is_ours
                && is_plain
                && !library::holds_others(project.libraries(), ty)
        })
}

/// Whether this is something like `Json(user)`, which has the methods of your `User`, but its own
/// way to turn into an answer.
fn is_a_wrapper(project: &Project, value: Place) -> bool {
    let file = project.file(value.file);
    let Kind::Call { callee, .. } = file.tree.kind(value.node) else {
        return false;
    };
    let mut names = file.names.globals(*callee).iter();
    names.any(|name| {
        let last = name.rsplit("::").next().unwrap_or(name);
        !project.is_own(name) && library::holds_others(project.libraries(), last)
    })
}

/// The type of another package that this makes, as in `Html(text)`. Gives nothing if it also has
/// the methods of what is in it.
fn wrapped_in(project: &Project, callee: Place) -> Option<String> {
    let names = project.file(callee.file).names.globals(callee.node);
    let [name] = names else {
        return None;
    };
    let mut parts = name.rsplit("::");
    let (ty, module) = (parts.next()?, parts.next()?);
    let is_type = ty.starts_with(char::is_uppercase) && module.starts_with(char::is_lowercase);
    // A macro may have made a type that nobody imports.
    let is_known = parts.next().is_some() && !project.is_own(name);
    (is_type && is_known && !library::holds_others(project.libraries(), ty)).then(|| ty.to_owned())
}

/// Whether a value is of one of the project's own types.
fn is_ours(project: &Project, value: Place) -> bool {
    let file = project.file(value.file);
    if let Some(ty) = project.type_of(value) {
        return ty.with_target().any(|ty| project.is_own(&ty.name));
    }
    let is_own_type = |name: &str| {
        let last = name.rsplit("::").next().unwrap_or(name);
        project.is_own(name) && last.starts_with(char::is_uppercase)
    };
    match file.tree.kind(value.node) {
        Kind::Borrow { value: node, .. } => is_ours(
            project,
            Place {
                node: *node,
                ..value
            },
        ),
        // `Store::open()`
        Kind::Call { callee, .. } => {
            let mut names = file.names.globals(*callee).iter();
            names.any(|name| {
                name.rsplit_once("::")
                    .is_some_and(|(ty, _)| is_own_type(ty))
            })
        }
        _ => false,
    }
}
