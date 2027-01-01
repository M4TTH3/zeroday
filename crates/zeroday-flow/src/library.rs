//! What the engine asks about a function, a method or a type of a library. The answers are in the
//! library files, see [`Libraries`]. What is added here are guesses by how a name sounds, such as
//! `is_ready` or `push_mut`.

use std::cell::Cell;

use zeroday_ast::{
    CallFact, File, Gives, InMap, Kind, LIST, Libraries, NodeId, OfResult, PackageFact, Passes,
    Place, Project, TUPLE, Type, TypeFact, UNKNOWN_ERROR,
};

/// The last part of a full name.
fn last_of(name: &str) -> &str {
    name.rsplit("::").next().unwrap_or(name)
}

/// Which arguments are in the result of a function or method, by its last name. `None` if nobody
/// knows.
pub fn passes(libraries: &Libraries, name: &str) -> Option<Passes> {
    let known = libraries.named(name).passes;
    known.or_else(|| {
        // `Some(x)`, `Json(x)` or your own `Query(x)`.
        let has_all = name.starts_with(char::is_uppercase)
            || is_arithmetic(name)
            || gives_a_number(libraries, name);
        has_all.then_some(Passes::All)
    })
}

/// What a method does with the keys and values of a map, if the value before the dot surely is one.
/// Also gives the full name of the map. `args` is how many arguments there are.
pub fn in_map_at(
    project: &Project,
    map: Place,
    method: &str,
    args: usize,
) -> Option<(InMap, String)> {
    let libraries = project.libraries();
    // Most methods are none of a map, and it takes time to find a type.
    let usual = libraries.named_with(method, args + 1).in_map;
    let usual = usual.filter(|does| !is_of_an_item(*does))?;
    let ty = project.type_of(map)?;
    let mut types = ty.with_target();
    let map = types.find(|ty| is_a_map(libraries, ty) && !project.is_own(&ty.name))?;
    let mut own = libraries.of_method(&map.name, method);
    let own = own.find_map(|effect| effect.in_map);
    Some((own.unwrap_or(usual), map.name.clone()))
}

fn is_of_an_item(does: InMap) -> bool {
    matches!(does, InMap::KeyOfItem | InMap::ValueOfItem)
}

/// The same for a method of an item of a map. Nobody writes the type of such an item, and it does
/// no harm for anything else.
pub fn of_an_item(libraries: &Libraries, method: &str, args: usize) -> Option<InMap> {
    let does = libraries.named_with(method, args + 1).in_map;
    does.filter(|does| is_of_an_item(*does))
}

/// Whether a type of a library is a map. They all have the same methods.
pub fn is_a_map(libraries: &Libraries, ty: &Type) -> bool {
    libraries.type_is(&ty.name, TypeFact::Map)
        || ty.args.len() > 1 && libraries.type_is(&ty.name, TypeFact::MapOfTwo)
}

/// Whether a method runs a function of the project with another name, and gives it all it has. So
/// `row.into()` runs a `from`. `zeroday-ast` finds the functions.
pub fn turns_into_another(method: &str) -> bool {
    matches!(method, "into" | "parse" | "try_into")
}

/// Whether a name is the one of a type. For a function, that means it makes a value, as in
/// `Extension(app)`.
pub fn is_type_name(name: &str) -> bool {
    let last = name.rsplit("::").next().unwrap_or(name);
    last.starts_with(char::is_uppercase)
}

/// Whether a type can also have an error. Many libraries have their own, as a `PyResult<User>`.
pub fn can_have_an_error(ty: &str) -> bool {
    ty.ends_with("Result")
}

/// Whether a function only sets up what is done with each request, by its full name.
pub fn is_middleware(libraries: &Libraries, function: &str) -> bool {
    libraries.call_is(function, CallFact::Middleware)
        || libraries.named(last_of(function)).is(CallFact::Middleware)
}

/// Whether a method gives a number, by its name, as `value.as_u64()` does for JSON, and
/// `count.to_usize()` with `num_traits`.
pub fn gives_a_number(libraries: &Libraries, method: &str) -> bool {
    let mut ways = ["as_", "to_"].iter();
    let ty = ways.find_map(|way| method.strip_prefix(way));
    ty.is_some_and(|ty| {
        ty.starts_with(|c: char| c.is_ascii_lowercase()) && cannot_hold_text(libraries, ty)
    })
}

/// Whether a method makes a number out of one or two others, as `a.checked_add(b)` does. Like
/// `a + b`, that has something of both.
fn is_arithmetic(method: &str) -> bool {
    let ways = [
        "checked_",
        "overflowing_",
        "saturating_",
        "strict_",
        "unchecked_",
        "wrapping_",
    ];
    if let Some(sign) = ways.iter().find_map(|way| method.strip_prefix(way)) {
        let first = sign.split('_').next().unwrap_or_default();
        return matches!(
            first,
            "abs" | "add" | "div" | "mul" | "neg" | "pow" | "rem" | "shl" | "shr" | "sub"
        ) || is_arithmetic(sign);
    }
    matches!(
        method,
        "abs"
            | "abs_diff"
            | "ceil"
            | "div_ceil"
            | "div_euclid"
            | "floor"
            | "from_be_bytes"
            | "from_le_bytes"
            | "from_ne_bytes"
            | "isqrt"
            | "midpoint"
            | "mul_add"
            | "next_multiple_of"
            | "next_power_of_two"
            | "pow"
            | "powf"
            | "powi"
            | "rem_euclid"
            | "round"
            | "sqrt"
            | "swap_bytes"
            | "to_be"
            | "to_be_bytes"
            | "to_le"
            | "to_le_bytes"
            | "to_ne_bytes"
            | "trunc"
            | "unsigned_abs"
    )
}

/// Words in the names of methods that are in the standard library.
const COMMON_WORDS: &[&str] = &[
    "and",
    "array",
    "as",
    "ascii",
    "at",
    "back",
    "borrow",
    "by",
    "bytes",
    "case",
    "char",
    "chars",
    "chunk",
    "chunks",
    "default",
    "else",
    "end",
    "eq",
    "err",
    "exact",
    "first",
    "for",
    "from",
    "front",
    "get",
    "if",
    "in",
    "inclusive",
    "init",
    "inner",
    "insert",
    "into",
    "key",
    "last",
    "line",
    "lock",
    "lossy",
    "lowercase",
    "make",
    "map",
    "matches",
    "mut",
    "next",
    "of",
    "ok",
    "or",
    "path",
    "pop",
    "prefix",
    "push",
    "query",
    "raw",
    "read",
    "ref",
    "remove",
    "replace",
    "rsplit",
    "slice",
    "split",
    "start",
    "str",
    "string",
    "strip",
    "suffix",
    "swap",
    "take",
    "to",
    "trim",
    "unchecked",
    "until",
    "unwrap",
    "uppercase",
    "utf8",
    "value",
    "values",
    "whitespace",
    "with",
    "write",
];

/// Whether a library can well have a method with this long name too. That is so for one that
/// gives the same value in another form, such as `to_snake_case`, and for one with only common
/// words, such as `read_to_string`.
pub fn can_be_of_others(method: &str) -> bool {
    let is_another_form = ["as_", "from_", "get_or_", "into_", "to_", "try_"];
    let is_another_form = is_another_form
        .iter()
        .any(|start| method.starts_with(start));
    is_another_form || method.split('_').all(|word| COMMON_WORDS.contains(&word))
}

/// Whether a function moves whole values, by its full name. All fields stay the same.
pub fn moves_a_value(libraries: &Libraries, function: &str) -> bool {
    let is_it = |name: &str| libraries.call_is(name, CallFact::SameFields);
    // An example can leave out its imports, as in `mem::take(&mut list)`.
    is_it(function) || !function.starts_with("std::") && is_it(&format!("std::{function}"))
}

/// Macros that wait for all arguments and give a tuple with what each gave.
pub fn joins(macro_name: &str) -> bool {
    matches!(macro_name, "join" | "try_join")
}

/// Whether a method is not the one of the standard library, because of what it gets. There `count`
/// gets nothing and `filter` gets a closure, so `query.count("id").filter(name)` has other ones.
pub fn is_another(libraries: &Libraries, method: &str, file: &File, args: &[NodeId]) -> bool {
    let effect = libraries.named(method);
    effect.is(CallFact::TakesNothing) && !args.is_empty()
        || effect.is(CallFact::TakesCode) && args.iter().any(|&arg| is_data(file, arg))
}

/// Whether a method of an unknown type is likely one of the project's own, and not one of the
/// standard library.
pub fn is_likely_own(libraries: &Libraries, method: &str, file: &File, args: &[NodeId]) -> bool {
    passes(libraries, method).is_none()
        || is_another(libraries, method, file, args)
        || libraries.named(method).is(CallFact::ManyMeanings)
            && args.iter().any(|&arg| is_data(file, arg))
}

/// Whether an argument can be data, and not a closure, function or constant.
fn is_data(file: &File, arg: NodeId) -> bool {
    match file.tree.kind(arg) {
        Kind::Borrow { value, .. } => is_data(file, *value),
        Kind::Closure { .. } | Kind::Literal(_) => false,
        Kind::Path { .. } => file.names.variable(arg).is_some(),
        _ => true,
    }
}

/// Whether visitors can send files that this code writes down, or gets as a path as with the
/// `TempFile` of rocket and actix. Then what is in a file can be from them too.
pub fn gets_uploads(code: &str) -> bool {
    let has = |word: &str| code.contains(word);
    // The one of a client is `reqwest::multipart`.
    let is_saved = || has("TempFile") || has("File::create") || has("fs::write");
    has("Multipart") && is_saved() || has("rocket") && has("TempFile")
}

/// Whether these methods do what they do in the standard library, by the full name of their type.
pub fn is_well_known(libraries: &Libraries, ty: &str) -> bool {
    let first = ty.split("::").next();
    matches!(first, Some("std" | "core" | "alloc"))
        || libraries.type_is(ty, TypeFact::LikeStd)
        || libraries.type_is(ty, TypeFact::NoTextIfInside)
        || is_from_a_visitor(libraries, ty)
        || cannot_hold_text(libraries, ty)
}

/// Whether a type is known to hold values of other types, by its last name.
pub fn holds_others(libraries: &Libraries, ty: &str) -> bool {
    let facts = [
        TypeFact::LikeStd,
        TypeFact::NoTextIfInside,
        TypeFact::OfServer,
    ];
    facts.iter().any(|&fact| libraries.type_is(ty, fact)) || is_shared(libraries, ty)
}

/// Whether a type has data that can change without `mut`, or a function makes one, by its last name.
pub fn is_shared(libraries: &Libraries, name: &str) -> bool {
    libraries.type_is(name, TypeFact::Shares) || libraries.type_is(name, TypeFact::Locks)
}

/// What a method says about the result of a check. `None` if it can say
/// anything, and otherwise whether it says the same or the opposite.
pub fn says_the_same(method: &str) -> Option<bool> {
    match (method, zeroday_ast::gives(method)) {
        ("is_ok" | "is_some", _) | (_, Some(Gives::Inside | Gives::OtherError | Gives::Itself)) => {
            Some(true)
        }
        ("err" | "is_err" | "is_none", _) => Some(false),
        _ => None,
    }
}

/// Whether nothing goes on after a macro if its first two inputs are not the same. The one for
/// `debug` does nothing in a release build.
pub fn stops_unless_same(name: &str) -> bool {
    name == "assert_eq"
}

/// Whether a method only says something about a value, such as how long it is, and does not
/// give a part of it.
pub fn only_describes(libraries: &Libraries, method: &str) -> bool {
    method.starts_with("is_")
        || method.starts_with("has_")
        || libraries.named(method).is(CallFact::Describes)
}

/// Which arguments are in the result of a macro.
pub fn macro_(name: &str) -> Option<Passes> {
    Some(match name {
        "format" | "format_args" | "concat" | "vec" | "write" | "writeln" | "json" | "dbg"
        | "try_join" | "join" | "try" | "ready" | "pin" | "params" | "named_params" => Passes::All,
        "print" | "println" | "eprint" | "eprintln" | "panic" | "unreachable" | "todo"
        | "unimplemented" | "assert" | "assert_eq" | "assert_ne" | "debug_assert"
        | "debug_assert_eq" | "debug_assert_ne" | "matches" | "trace" | "debug" | "info"
        | "warn" | "error" | "log" | "event" | "span" | "anyhow" | "eyre" | "bail" | "ensure"
        | "env" | "option_env" | "include_str" | "include_bytes" | "line" | "file" | "column"
        | "module_path" | "stringify" | "cfg" => Passes::Nothing,
        // From `sqlx`, where the command has to be a text in the code.
        "query" | "query_as" | "query_scalar" | "query_file" | "query_file_as" => Passes::Nothing,
        _ => return None,
    })
}

/// Whether a function runs what it gets at the same time as what comes next.
pub fn spawns(name: &str) -> bool {
    name.starts_with("spawn")
}

/// Whether a function may run the closure it gets later.
pub fn may_run_later(libraries: &Libraries, name: &str) -> bool {
    spawns(name) || passes(libraries, name).is_none()
}

/// Whether a method runs the function that it gets right there, as in `list.map(show)`.
/// `list.push(show)` keeps it for somebody else.
pub fn runs_it_here(libraries: &Libraries, method: &str) -> bool {
    let gives = [Passes::First, Passes::Closure, Passes::ClosureOrOther];
    passes(libraries, method).is_some_and(|passes| gives.contains(&passes))
        || libraries.named(method).is(CallFact::RunsHere)
}

/// Methods that give a part of what they are called on, and not a copy. After
/// `let mut first = list.get_mut(0)`, writing to `first` changes `list`.
pub fn gives_a_part(libraries: &Libraries, method: &str) -> bool {
    let starts = ["as_mut_", "get_or_insert", "or_insert"];
    let facts = [CallFact::Opened, CallFact::Part, CallFact::Whole];
    method.ends_with("_mut")
        || starts.iter().any(|start| method.starts_with(start))
        || libraries.named(method).is_any(&facts)
}

/// Those of them that give all of it, such as `text.as_mut()`.
pub fn gives_all(libraries: &Libraries, method: &str) -> bool {
    let facts = [CallFact::Opened, CallFact::Whole];
    method.starts_with("as_mut_") || libraries.named(method).is_any(&facts)
}

/// Whether `state.0` or `state.inner()` is the `App` in a type such as `State<App>`, by the full
/// name of the type. `way` is the `0` or the `inner`.
pub fn gives_the_inside(libraries: &Libraries, ty: &str, way: &str) -> bool {
    let types = libraries.opened_by(way);
    types.is_some_and(|types| types.contains(&last_of(ty)))
}

/// Methods with a closure that gets the error of a `Result` first.
pub fn gives_the_error(libraries: &Libraries, method: &str) -> bool {
    matches!(
        libraries.named(method).of_result,
        Some(
            OfResult::Both | OfResult::InsteadOfError | OfResult::OtherError | OfResult::SeesError
        )
    )
}

/// Whether an attribute only says something about a function. Another one, such as
/// `#[pymethods]`, can give the function to somebody who calls it.
pub fn is_only_a_note(attribute: &str) -> bool {
    matches!(
        attribute,
        "allow"
            | "cfg"
            | "cfg_attr"
            | "cold"
            | "deny"
            | "deprecated"
            | "doc"
            | "expect"
            | "forbid"
            | "inline"
            | "instrument"
            | "macro_use"
            | "must_use"
            | "path"
            | "skip"
            | "track_caller"
            | "warn"
    )
}

/// Whether a type is an `Option` or a `Result`, by its full name. The `Result` of a library such as
/// `anyhow` is only another name for the usual one. A `lib::Option` is something else.
pub fn is_a_result(ty: &str) -> bool {
    is_an_option(ty) || ty.rsplit("::").next() == Some("Result")
}

pub fn is_an_option(ty: &str) -> bool {
    matches!(
        ty,
        "Option" | "std::option::Option" | "core::option::Option"
    )
}

/// How many arguments the method of an `Option` or a `Result` can have.
pub fn most_inputs(libraries: &Libraries, method: &str) -> usize {
    let effect = libraries.named(method);
    let has_two =
        effect.passes == Some(Passes::ClosureOrOther) || effect.of_result == Some(OfResult::Both);
    if has_two { 2 } else { 1 }
}

/// Whether a macro makes an error out of a text, or returns with one.
pub fn makes_an_error(name: &str) -> bool {
    matches!(name, "anyhow" | "bail" | "ensure" | "eyre" | "format_err")
}

/// Methods that write over all of a list, and the number of the list, where 0 is the `x` in
/// `x.name(y)`. `random.fill(&mut key)` has another one than `key.fill(1)`, so `lends` says
/// whether the argument is a `&mut`.
pub fn writes_over(libraries: &Libraries, method: &str, args: usize, lends: bool) -> Option<usize> {
    let effect = libraries.named_with(method, args + 1);
    if lends {
        effect.is(CallFact::WritesOverInput).then_some(1)
    } else {
        effect.is(CallFact::WritesOverIt).then_some(0)
    }
}

/// Whether something is from one of these packages, or from one that lends out
/// their connections. That is by its full name.
pub fn is_from(libraries: &Libraries, name: &str, packages: &[&str]) -> bool {
    let first = name.split("::").next().unwrap_or(name);
    libraries.package_is(name, PackageFact::Pool)
        || packages.iter().any(|package| first.contains(package))
}

/// Whether a type is a database connection, by its full name. deadpool calls it an `Object`.
fn is_a_connection(libraries: &Libraries, ty: &str) -> bool {
    let mut ends = CLIENTS.iter().chain(&["Transaction"]);
    let has_the_name =
        ends.any(|end| ty.ends_with(end)) || libraries.type_is(ty, TypeFact::Connection);
    has_the_name && is_from(libraries, ty, libraries.databases())
}

/// Whether something is from a package with a `client.query(..)` that is not for a database, by
/// its full name.
pub fn is_other_client(libraries: &Libraries, name: &str) -> bool {
    name.contains("::") && libraries.package_is(name, PackageFact::OtherClient)
}

/// How the name of a client ends.
const CLIENTS: [&str; 4] = ["Client", "Conn", "Connection", "Pool"];

/// Functions and methods that give a statement and not a connection.
pub fn makes_a_statement(name: &str) -> bool {
    let mut starts = ["bind", "from_s", "prep", "query", "raw_sql", "sql"].iter();
    starts.any(|start| name.starts_with(start))
}

/// Of those, the ones that get the whole command. Their other arguments go to the database apart
/// from it, so nothing dangerous comes out.
pub fn takes_a_command(libraries: &Libraries, name: &str) -> bool {
    name.starts_with("prepare") || libraries.named(name).is(CallFact::Command)
}

/// Whether a function runs a query that somebody built, by its full name. What comes out can have
/// what the query inserted, but the connection stays the same.
pub fn runs_a_query(libraries: &Libraries, name: &str) -> bool {
    let owner = name.rsplit_once("::").map(|(owner, _)| owner);
    owner.is_some_and(|owner| libraries.type_is(owner, TypeFact::RunsQueries))
}

/// Whether a type is a statement and not a connection, by its full name.
pub fn is_statement_type(ty: &str) -> bool {
    let last = ty.rsplit("::").next().unwrap_or(ty);
    let mut parts = ["Map", "Query", "Row", "Statement"].iter();
    parts.any(|part| last.contains(part)) && last != "Queryable"
}

/// Methods of a connection that run something. What they get does not end up in
/// the connection.
pub fn runs_a_statement(method: &str) -> bool {
    let mut starts = [
        "batch_execute",
        "exec",
        "fetch",
        "get_result",
        "prepare",
        "query",
    ]
    .iter();
    method == "prep" || starts.any(|start| method.starts_with(start))
}

/// Whether a type holds what a visitor sent. A name with only one part comes
/// from code without its imports, such as an example.
pub fn is_from_a_visitor(libraries: &Libraries, ty: &str) -> bool {
    let is = |fact| libraries.type_is(ty, fact);
    let Some((path, _)) = ty.rsplit_once("::") else {
        return is(TypeFact::Request);
    };
    // `http::response::Parts` is what a server answers.
    !path.split("::").any(|module| module == "response")
        && (is(TypeFact::OnlyThere)
            || (is(TypeFact::Request) || is(TypeFact::OftenOwn))
                && libraries.package_is(ty, PackageFact::Web))
}

/// Who has a value of a type that servers and clients share, such as those of the `http` crate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HeldBy {
    /// Only a client.
    Client,
    /// A server. A client only gives it to a function that fills it in, as in
    /// `fn sign(request: &mut tonic::Request<T>)`.
    Server,
    /// A server or a client.
    Both,
    /// A server or a client, and nothing in the type says which one.
    Anybody,
    /// Anybody, and in a server only a function that answers requests.
    Function,
}

/// See [`HeldBy`]. `None` if a client never has the type. `body` is the `T` of a `Request<T>`.
pub fn held_by(libraries: &Libraries, ty: &str, body: Option<&str>) -> Option<HeldBy> {
    let is = |fact| libraries.type_is(ty, fact);
    // An example can leave out its imports.
    let is_shared = !ty.contains("::") || is(TypeFact::OfHttp);
    match () {
        () if is(TypeFact::ForServers) => return Some(HeldBy::Server),
        () if !is_shared => return None,
        () if is(TypeFact::HttpAddress) => return Some(HeldBy::Function),
        () if is(TypeFact::ForBoth) => return Some(HeldBy::Both),
        () if !is(TypeFact::ByItsBody) => return None,
        () => {}
    }
    let body = body?;
    match () {
        () if libraries.type_is(body, TypeFact::ClientBody) => Some(HeldBy::Client),
        // A `Request<()>` has no body, such as the first one of a websocket.
        () if body == TUPLE || libraries.type_is(body, TypeFact::WholeBody) => Some(HeldBy::Both),
        // As in `fn send<B>(&self, request: Request<B>)`.
        () if last_of(body).starts_with('<') => Some(HeldBy::Anybody),
        () => None,
    }
}

/// Whether a name is one of a constant, such as `MAX_SIZE`. Functions are never written
/// that way.
pub fn is_constant(name: &str) -> bool {
    name.len() > 1 && !name.contains(char::is_lowercase)
}

/// Whether a path is a value and not a function, such as `MAX`, `None` or `Shape::Empty`.
/// `names` are its full names.
pub fn is_plain_value(project: &Project, name: &str, names: &[String]) -> bool {
    let is_none = |name: &str| {
        matches!(
            name,
            "None" | "std::option::Option::None" | "core::option::Option::None"
        )
    };
    let is_empty = |name: &String| is_none(name) || project.is_empty_case(name);
    is_constant(name) || !names.is_empty() && names.iter().all(is_empty)
}

/// Whether a function waits for something from somebody else, by its last name.
pub fn receives(name: &str) -> bool {
    matches!(name, "incoming" | "next" | "poll_next" | "try_next")
        || ["accept", "read", "receive", "recv"]
            .iter()
            .any(|start| name.starts_with(start))
}

/// Whether a type of a library is for programs that answer requests, by its full name.
/// Leaves out those that are a source by themselves.
pub fn is_of_a_server(libraries: &Libraries, ty: &str) -> bool {
    libraries.package_is(ty, PackageFact::ForServers)
        || ty.split("::").skip(1).any(|part| part == "server")
}

/// Whether a function gives the state of the server to a function that it gets, such as
/// `from_fn_with_state`. `names` are its full names. See [`is_state`].
pub fn gives_state(libraries: &Libraries, names: &[String]) -> bool {
    let is_one = |name: &String| libraries.call_is(name, CallFact::GivesState);
    !names.is_empty() && names.iter().all(is_one)
}

/// Whether an input can have the state of the server, as in `State(app): State<App>`. The
/// request has nothing of it. If there is no type, we do not know.
pub fn is_state(project: &Project, param: Place) -> bool {
    let tree = &project.file(param.file).tree;
    let Kind::Param { ty: Some(ty), .. } = *tree.kind(param.node) else {
        return true;
    };
    let written = tree.kind(ty).name().map(|name| tree.text(name));
    let is_it = |name: &str| project.libraries().type_is(name, TypeFact::State);
    // The type is also known after `type St = State<App>`.
    match project.outer_type_of(param) {
        Some(ty) => is_it(&ty.name),
        None => written.is_none_or(is_it),
    }
}

/// Whether an input such as `State(app): State<App>` gets all of the state that a server has. A
/// `State(db): State<Db>` can get a part of it, with a `FromRef` that we may not see. If a type
/// is not known, it can be a part too.
pub fn gets_all_of_state(project: &Project, state: Place, param: Place) -> bool {
    let wanted = project.outer_type_of(param);
    let wanted = wanted.as_ref().and_then(|ty| ty.args.first());
    wanted.is_some() && wanted == project.outer_type_of(state).as_ref()
}

/// Whether a function by its full name takes the code for one address, as in `get(load)`. What
/// that answers goes to the visitor, and not to the `save` in `get(load).post(save)`.
pub fn takes_a_handler(function: &str) -> bool {
    let (module, name) = function.rsplit_once("::").unwrap_or(("", function));
    let is_method = matches!(
        name,
        "any"
            | "connect"
            | "delete"
            | "get"
            | "head"
            | "on"
            | "options"
            | "patch"
            | "post"
            | "put"
            | "trace"
    );
    // In a `macro_rules`, as in `axum::routing::$verb(load)`.
    let is_verb = is_method || name.starts_with('$');
    is_verb && matches!(module, "actix_web::web" | "axum::routing")
}

/// Attributes that make a function answer a request, by their last name.
pub fn is_route(attribute: &str) -> bool {
    matches!(
        attribute,
        "connect" | "delete" | "get" | "head" | "options" | "patch" | "post" | "put" | "route"
    )
}

/// Whether an attribute says that somebody else calls a function to answer requests.
pub fn answers_requests(attribute: &str) -> bool {
    is_route(attribute)
        || matches!(
            attribute,
            "endpoint" | "handler" | "http_component" | "routes"
        )
}

/// Whether an attribute makes the methods of an `impl` answer requests to a GraphQL API.
pub fn is_for_graphql(attribute: &str) -> bool {
    matches!(
        attribute,
        "ComplexObject" | "Object" | "Subscription" | "graphql_object" | "graphql_subscription"
    )
}

/// Functions and methods that get another one to answer requests with, such as
/// `axum::routing::get`.
pub fn is_router(name: &str) -> bool {
    is_route(name)
        || name.strip_suffix("_with").is_some_and(is_route)
        || name.strip_prefix("typed_").is_some_and(is_route)
        || matches!(
            name,
            "any" | "fallback" | "method_not_allowed_fallback" | "on" | "to" | "trace"
        )
}

/// The same for methods that many other types have too. They only count for a function with
/// an attribute such as `#[handler]`.
pub fn can_get_a_handler(name: &str) -> bool {
    matches!(name, "at" | "goal" | "handle")
}

/// Whether a method of a filter of warp gets the code that answers, as in
/// `warp::path("a").map(load)`.
pub fn maps_a_filter(method: &str) -> bool {
    matches!(method, "and_then" | "map" | "then")
}

/// Whether a type around an input only passes on what it has. Nobody can send that, and somebody
/// has to put it there first, as a layer does for an `Extension`. Anybody can send a
/// `Json<User>`.
pub fn only_holds_an_input(ty: &str) -> bool {
    matches!(ty, "Arc" | "Box" | "Extension" | "Rc" | "ReqData")
}

/// Whether a value does a job and is not data by itself, such as a client, a pool or a connection.
/// What it gives is made with it, and is not a part of it. A type that we do not know counts as
/// data, because a rule would go quiet otherwise.
pub fn does_a_job(libraries: &Libraries, ty: &Type) -> bool {
    let inner = ty.with_target().last();
    inner.is_some_and(|ty| is_of_a_job(libraries, &ty.name))
}

/// The same for the full name of a type.
pub fn is_of_a_job(libraries: &Libraries, ty: &str) -> bool {
    let has_the_name = CLIENTS.iter().any(|end| ty.ends_with(end))
        || libraries.type_is(ty, TypeFact::Client)
        || is_a_connection(libraries, ty);
    // Some servers call a request a `Conn`.
    has_the_name && !is_from_a_visitor(libraries, ty) && !libraries.type_is(ty, TypeFact::NoClient)
}

/// Whether a method of something in [`does_a_job`] gives it back or one like it, as in
/// `client.with_timeout(3)` and `pool.get_connection()`. `only_gets_values` is not set for
/// `client.with_transaction(|all| all.load())`, which gives what the closure gives.
///
/// A `client.to_string()` also counts, because the name of a type can be misleading. A
/// `struct Client { name: String }` can be a person who buys something, and then the text has the
/// name in it.
pub fn gives_one_like_it(ty: &Type, method: &str, only_gets_values: bool) -> bool {
    let starts = ["as_", "into", "to_", "try_into"];
    let ends = [
        "acquire",
        "boxed",
        "client",
        "collection",
        "conn",
        "connection",
        "database",
        "get_mut",
        "get_ref",
        "inner",
        "pool",
    ];
    // These only say something about it, as `client.check_connection()` does.
    let others = [
        "check_",
        "close_",
        "count_",
        "drop_",
        "has_",
        "is_",
        "kill_",
        "ping_",
        "reset_",
        "test_",
        "validate_",
        "with_",
    ];
    let is_one_of = |starts: &[&str]| starts.iter().any(|start| method.starts_with(start));
    is_one_of(&starts)
        || method.starts_with("with_") && only_gets_values
        || ends.iter().any(|end| method.ends_with(end)) && !is_one_of(&others)
        || method == "get" && ty.with_target().any(|ty| ty.name.ends_with("Pool"))
}

/// Whether a method of something in [`does_a_job`] only sends what it gets, as in
/// `conn.execute(sql, [name])`. After `client.set_url(url)`, the client has it.
pub fn only_sends(method: &str) -> bool {
    let keeps = ["add_", "default_", "set_", "with_"];
    !keeps.iter().any(|start| method.starts_with(start))
}

/// Whether a method gives an item of a list, as `names.next()` does. Something in [`does_a_job`]
/// is no list. So `client.next()` asks a server for something, and the answer is not a part of the
/// client.
pub fn asks_for_an_item(libraries: &Libraries, method: &str) -> bool {
    libraries
        .named(method)
        .is_any(&[CallFact::Item, CallFact::Next])
}

/// Whether a function of a type makes one out of its input, as `Retry::from(&client)` does, by its
/// full name.
pub fn makes_one_with(function: &str) -> bool {
    let mut parts = function.rsplit("::");
    let name = parts.next().unwrap_or_default();
    let is_it = matches!(name, "from" | "new") || name.starts_with("with_");
    is_it && parts.next().is_some_and(is_type_name)
}

/// Whether nobody gets a value of the project out of a type that names it. A `Json<User>` is made
/// from a request, and a `Sender<Job>` only takes one.
pub fn hides_what_it_holds(libraries: &Libraries, ty: &Type) -> bool {
    let last = last_of(&ty.name);
    // Many packages have a `ValidatedJson`. A `Json` alone can also be from a database.
    let checked = last
        .strip_prefix("Validated")
        .or(last.strip_prefix("Valid"));
    let is_sent = is_from_a_visitor(libraries, &ty.name)
        || checked.is_some_and(|name| libraries.type_is(name, TypeFact::OneValue))
        || libraries.type_is(&ty.name, TypeFact::Sent);
    // A game asks for its own things with a `Query<&Player>`. Nobody can send a reference.
    let mut inside = ty.args.iter().flat_map(Type::with_parts);
    let has_a_reference = inside.any(|ty| ty.is_borrowed() == Some(true));
    only_names_a_type(libraries, &ty.name) || is_sent && !has_a_reference
}

/// Whether a type names another one that it only gets, or that is somewhere else.
pub fn only_names_a_type(libraries: &Libraries, ty: &str) -> bool {
    libraries.type_is(ty, TypeFact::OnlyNames) && !libraries.type_is(ty, TypeFact::ShowsLast)
}

/// What a method does with the router that it is called on, or with one that it gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouterMethod {
    /// `route("/a", x)` puts something at an address.
    Route,
    /// `nest("/a", x)` puts something below an address. There, `/` is the address itself.
    Nest,
    /// `fallback_service(x)` puts something at all addresses that are left.
    Rest,
    /// `merge(x)` adds something, and changes no address.
    Adds,
    /// `one.or(other)` has both, and neither is in the other.
    Beside,
    /// `layer(x)` puts something around the router.
    Layer(Around),
    /// `clone()` gives the same router.
    Keeps,
}

/// What is inside of a layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Around {
    /// What was added before it.
    Before,
    /// The same, but not what answers all addresses that are left.
    Routes,
    /// Everything in the router, also what comes after it.
    All,
    /// The same, but only sometimes.
    Sometimes,
}

/// Knows the methods of all web frameworks together, by their name. `None` for others.
pub fn router_method(name: &str) -> Option<RouterMethod> {
    Some(match name {
        "api_route" | "at" | "route" | "route_service" | "route_with_tsr" => RouterMethod::Route,
        "mount" | "nest" | "nest_api_service" | "nest_no_strip" | "nest_service" => {
            RouterMethod::Nest
        }
        "default_service" | "fallback" | "fallback_service" | "method_not_allowed_fallback" => {
            RouterMethod::Rest
        }
        "add_service" | "append" | "chain" | "configure" | "extend" | "merge" | "push"
        | "register" | "routes" | "service" | "services" | "unshift" => RouterMethod::Adds,
        _ if is_router(name) || name.strip_suffix("_service").is_some_and(is_router) => {
            RouterMethod::Adds
        }
        "or" => RouterMethod::Beside,
        "add_extension" | "after" | "and" | "around" | "before" | "data" | "layer" | "with"
        | "with_state" => RouterMethod::Layer(Around::Before),
        "route_layer" => RouterMethod::Layer(Around::Routes),
        "app_data" | "attach" | "guard" | "hoop" | "manage" | "wrap" | "wrap_fn" => {
            RouterMethod::Layer(Around::All)
        }
        "hoop_when" => RouterMethod::Layer(Around::Sometimes),
        "as_mut"
        | "as_ref"
        | "boxed"
        | "boxed_clone"
        | "by_ref"
        | "clone"
        | "cloned"
        | "collect"
        | "context"
        | "drain"
        | "expect"
        | "finish"
        | "finish_api"
        | "finish_api_with"
        | "flatten"
        | "ignite"
        | "insert"
        | "inspect_err"
        | "into"
        | "into_boxed"
        | "into_app"
        | "into_endpoint"
        | "into_inner"
        | "into_iter"
        | "into_make_service"
        | "into_make_service_with_connect_info"
        | "into_router"
        | "into_service"
        | "into_utoipa_app"
        | "iter"
        | "map_err"
        | "name"
        | "ok"
        | "ok_or"
        | "ok_or_else"
        | "openapi"
        | "path"
        | "recover"
        | "split_for_parts"
        | "to_owned"
        | "to_vec"
        | "unify"
        | "unwrap"
        | "unwrap_or"
        | "unwrap_or_default"
        | "unwrap_or_else"
        | "with_context" => RouterMethod::Keeps,
        _ => return None,
    })
}

/// What some code makes that a router is built from, by the full name of a function.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RouterPart {
    /// Something else.
    #[default]
    Other,
    /// A router, or a part of one.
    Router,
    /// What answers the methods of one address, as `get(load)` does in axum.
    Methods,
    /// Only layers, as `ServiceBuilder::new()`.
    Layers,
    /// A filter of `warp`.
    Filter,
}

/// Knows the functions that make routers.
pub fn router_part(function: &str) -> RouterPart {
    let mut parts = function.rsplit("::");
    let name = parts.next().unwrap_or_default();
    let owner = parts.next().unwrap_or_default();
    let is_routing =
        matches!(owner, "method_routing" | "routing" | "web") || function.starts_with("aide::axum");
    match (owner, name) {
        _ if function.starts_with("warp::") => RouterPart::Filter,
        ("ServiceBuilder", _) => RouterPart::Layers,
        (
            "ApiRouter" | "App" | "OpenApiRouter" | "Resource" | "Rocket" | "Route" | "Router"
            | "Scope" | "ServiceConfig",
            _,
        )
        | ("rocket", "build" | "custom" | "ignite")
        | ("web" | "utoipa_actix_web", "resource" | "scope") => RouterPart::Router,
        // A `macro_rules` can get the name, as in `axum::routing::$verb(load)`.
        (_, name) if is_routing && (router_method(name).is_some() || name.starts_with('$')) => {
            RouterPart::Methods
        }
        _ => RouterPart::Other,
    }
}

/// Whether the routers of a library have no address of their own, so that only `nest` or
/// `mount` gives them one.
pub fn has_plain_routers(package: &str) -> bool {
    package.contains("axum") || matches!(package, "aide" | "poem" | "rocket")
}

/// Whether a router with this type can have an address of its own, as a `Scope` of actix has.
/// Also for a type that we do not know.
pub fn can_have_an_address(ty: &str) -> bool {
    let package = ty.split("::").next().unwrap_or_default();
    let last = ty.rsplit("::").next().unwrap_or(ty);
    let has_none = ["alloc", "core", "std", "tower", "tower_http"].contains(&package);
    match has_plain_routers(package) || has_none {
        true => false,
        // The standard library has no package here.
        false if package == last => matches!(last, "Resource" | "Router" | "Routes" | "Scope"),
        false => !matches!(last, "App" | "Rocket" | "Route" | "ServiceConfig"),
    }
}

/// The address of `warp::fs::dir("public")`, by the full name of the function. `Some(None)` if
/// it answers all addresses with the same file.
pub fn gives_files(function: &str) -> Option<Option<&'static str>> {
    match function {
        "warp::fs::dir" => Some(Some("/*")),
        "warp::fs::file" => Some(None),
        _ => None,
    }
}

/// Whether a method of a router gives something else, as the answer in `app.oneshot(request)`.
pub fn leaves_the_router(method: &str) -> bool {
    matches!(
        method,
        "body"
            | "call"
            | "dispatch"
            | "extensions"
            | "headers"
            | "into_body"
            | "oneshot"
            | "poll_ready"
            | "ready_oneshot"
            | "status"
    )
}

/// Whether a router only keeps what this method gets for the code that answers. That keeps
/// nobody out.
pub fn router_gets_data(method: &str) -> bool {
    matches!(
        method,
        "add_extension" | "app_data" | "data" | "manage" | "with_state"
    )
}

/// Whether a method gives the same layer that it is called on.
pub fn gives_the_same_layer(method: &str) -> bool {
    let gives = zeroday_ast::gives(method);
    matches!(method, "build" | "finish") || gives.is_some_and(|gives| gives != Gives::InsideOr)
}

/// Which arguments of a function every request goes through, if the function makes a layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PassesOn {
    All,
    AllButTheFirst,
    Nothing,
}

/// For a function by its name in the code and how many arguments it gets. For one that we do
/// not know, only a single argument counts, because `Unless::new("/open", auth)` has a rule in
/// the others.
pub fn passes_on(function: &str, args: usize) -> PassesOn {
    let name = function.rsplit("::").next().unwrap_or_default();
    if name.ends_with("_with_state") {
        return PassesOn::AllButTheFirst;
    }
    let is_known = matches!(name, "from_fn" | "map_request") || function.ends_with("Stack::new");
    let is_data = has_word(function, &["data", "extension", "state"]);
    match is_known || args == 1 && !is_data && !can_leave_out(function) {
        true => PassesOn::All,
        false => PassesOn::Nothing,
    }
}

/// Whether the name of a function says that it does not always use what it gets, as in
/// `option_layer(auth)` and `Auth::optional()`.
pub fn can_leave_out(function: &str) -> bool {
    has_word(
        function,
        &[
            "allow",
            "condition",
            "conditional",
            "either",
            "except",
            "filter",
            "if",
            "ignore",
            "maybe",
            "option",
            "optional",
            "or",
            "public",
            "skip",
            "sometimes",
            "then",
            "unless",
            "when",
        ],
    )
}

/// Whether one of the words in a name such as `AddExtensionLayer::new` is one of these.
fn has_word(name: &str, wanted: &[&str]) -> bool {
    let is_start = |(at, letter): (usize, char)| {
        (letter.is_uppercase() || !letter.is_alphanumeric()).then_some(at)
    };
    let mut starts: Vec<usize> = name.char_indices().filter_map(is_start).collect();
    starts.push(name.len());
    let mut from = 0;
    starts.into_iter().any(|to| {
        let word = name[from..to].trim_matches(|letter: char| !letter.is_alphanumeric());
        from = to;
        wanted
            .iter()
            .any(|wanted| wanted.eq_ignore_ascii_case(word))
    })
}

/// Whether a method gives what it is called on to a closure, and has the answer of that.
pub fn gives_to_a_closure(method: &str) -> bool {
    matches!(
        method,
        "and_then" | "flat_map" | "fold" | "map" | "map_or" | "map_or_else" | "pipe" | "then"
    )
}

/// The address that a value of a library has by itself, if its first argument says so. By the
/// full name of the function that makes it. It also answers everything below that with `true`.
pub fn has_an_address(function: &str) -> Option<bool> {
    let mut parts = function.rsplit("::");
    let name = parts.next()?;
    match (parts.next()?, name) {
        ("Files" | "SwaggerUi", "new") => Some(true),
        ("Redirect", "new") | ("web", "redirect") | ("RapiDoc" | "Redoc" | "Scalar", _) => {
            Some(false)
        }
        _ => None,
    }
}

/// Whether a function or method starts a server with the router that it gets.
pub fn starts_a_server(name: &str) -> bool {
    matches!(
        name,
        "launch"
            | "run"
            | "run_with_graceful_shutdown"
            | "serve"
            | "serve_connection"
            | "serve_with_incoming"
            | "serve_with_incoming_shutdown"
            | "serve_with_shutdown"
            | "try_serve"
    )
}

/// Whether an attribute makes a function that gives the router to a server.
pub fn gives_to_a_server(attribute: &str) -> bool {
    matches!(attribute, "launch" | "main")
}

/// Macros that list functions with an attribute such as `#[get("/a")]`.
pub fn lists_routes(name: &str) -> bool {
    matches!(
        name,
        "openapi_get_routes" | "openapi_get_routes_spec" | "openapi_routes" | "routes" | "services"
    )
}

/// Types that hold what a visitor sent if they are an input of a function that
/// answers requests. Its other inputs can be anything.
pub fn is_a_body(name: &str) -> bool {
    matches!(
        name,
        "Body" | "Bytes" | "HashMap" | "PathBuf" | "String" | "Vec"
    )
}

/// Traits of types that are made from a request.
pub fn reads_a_request(name: &str) -> bool {
    matches!(
        name,
        "ApiRequest"
            | "ExclusiveExtractor"
            | "Extractible"
            | "FromConn"
            | "FromData"
            | "FromRequest"
            | "FromRequestParts"
            | "Multipart"
            | "OptionalFromRequest"
            | "OptionalFromRequestParts"
            | "SharedExtractor"
            | "ToParameters"
            | "TryFromConn"
            | "TypedPath"
    )
}

/// Whether a method makes a value from a request, by its name in one of those traits.
pub fn makes_a_value(method: &str) -> bool {
    matches!(method, "from_data" | "from_request" | "from_request_parts")
}

/// Whether a type cannot hold any text, such as a number. With `is_about_urls`, the
/// address of a computer is not harmless. With `with_errors`, the error in a `Result` counts
/// like all other data.
pub fn is_harmless(project: &Project, ty: &Type, is_about_urls: bool, with_errors: bool) -> bool {
    /// How many types to look at. Some contain themselves.
    const MAX_TYPES: usize = 100;

    let look = Look {
        project,
        is_about_urls,
        with_errors,
        left: Cell::new(MAX_TYPES),
    };
    look.holds_no_text(ty, false)
}

/// See [`is_harmless`].
struct Look<'a> {
    project: &'a Project,
    is_about_urls: bool,
    with_errors: bool,
    /// How many more types to look at.
    left: Cell<usize>,
}

impl Look<'_> {
    /// `is_in_list` is set for the `u8` in a `Vec<u8>`, which is often text.
    fn holds_no_text(&self, ty: &Type, is_in_list: bool) -> bool {
        let Some(fewer) = self.left.get().checked_sub(1) else {
            return false;
        };
        self.left.set(fewer);
        let last = ty.name.rsplit("::").next().unwrap_or(&ty.name);
        let is_harmless =
            |ty: &Type| self.holds_no_text(ty, is_in_list || matches!(last, "Vec" | LIST));
        if ty.name == TUPLE {
            return ty.args.iter().all(is_harmless);
        }
        // A `Page<String>` can still have a text in it.
        if is_harmless_for_you(self.project, &ty.name) {
            return ty.args.iter().all(is_harmless);
        }
        if !self.project.is_own(&ty.name) {
            let libraries = self.project.libraries();
            if self.is_about_urls && libraries.type_is(&ty.name, TypeFact::Address) {
                return false;
            }
            // The error in a `Result<u32, String>` can have the text.
            let has_text = |ty: &Type| {
                matches!(ty.name.as_str(), "str" | UNKNOWN_ERROR) || ty.name.ends_with("String")
            };
            // The one of `anyhow::Result<u8>` can be any text.
            let has_harmless_error = || match ty.args.get(1) {
                Some(error) => is_harmless(error),
                None => ty.name.starts_with("std::"),
            };
            return cannot_hold_text(libraries, &ty.name) && !(is_in_list && is_letter(last))
                || is_a_connection(libraries, &ty.name)
                    // A pool can also lend out a type of yours, which its manager makes.
                    && !ty.args.iter().any(|arg| self.project.is_own(&arg.name))
                || libraries.type_is(&ty.name, TypeFact::NoTextIfInside)
                    && ty.args.first().is_some_and(is_harmless)
                    && !ty.args.get(1).is_some_and(has_text)
                    && (!self.with_errors || last != "Result" || has_harmless_error());
        }
        // Such as `struct UserId(Uuid)`, or an enum that only has numbers.
        let [place] = self.project.defined(&ty.name)[..] else {
            return false;
        };
        let tree = &self.project.file(place.file).tree;
        let is_field = |&node: &NodeId| {
            let ty = self.project.type_of(Place { node, ..place });
            ty.is_some_and(|ty| is_harmless(&ty))
        };
        let is_part = |part: &NodeId| match tree.kind(*part) {
            Kind::Variant { parts, .. } => parts.iter().all(is_field),
            _ => is_field(part),
        };
        match tree.kind(place.node) {
            Kind::TypeDef { parts, .. } => !parts.is_empty() && parts.iter().all(is_part),
            _ => false,
        }
    }
}

/// Whether a library file of the user says that a type cannot hold anything that does harm. It can
/// also be one of the project.
fn is_harmless_for_you(project: &Project, ty: &str) -> bool {
    let libraries = project.libraries();
    libraries.is_harmless_for_you(ty)
        || project.is_own(ty) && {
            let all = libraries.yours().iter();
            let mut all = all.flat_map(|file| file.harmless());
            all.any(|name| project.is_exactly(ty, name))
        }
}

/// Whether a type is a number or something else that never holds text, such as a
/// `bool` or a `Uuid`.
pub fn cannot_hold_text(libraries: &Libraries, ty: &str) -> bool {
    // The `Id` of a type parameter `T` can be anything.
    !ty.starts_with('<')
        && (libraries.type_is(ty, TypeFact::NoText)
            || libraries.is_harmless_for_you(ty)
            || last_of(ty).starts_with("NonZero")
            || is_of_a_hash(libraries, ty))
}

/// Whether a type or module is only for hashes, by its full name. Nobody can choose what comes
/// out of one, and it is mostly written as hex.
pub fn is_of_a_hash(libraries: &Libraries, name: &str) -> bool {
    // `rustc_hash::FxHashMap` holds anything.
    // So does the `GenericArray` that these libraries pass on.
    let is_container = |part: &str| {
        part.ends_with("Map") || part.ends_with("Set") || matches!(part, "array" | "generic_array")
    };
    libraries.package_is(name, PackageFact::Hashes) && !name.split("::").any(is_container)
}

/// Whether something such as `BASE64_STANDARD` writes anything as letters and digits.
pub fn is_an_encoding(libraries: &Libraries, name: &str) -> bool {
    let is_constant = !last_of(name).contains(|c: char| c.is_ascii_lowercase());
    is_constant && libraries.package_is(name, PackageFact::Encodes)
}

/// Whether a type is one of the numbers of the language, or a `bool`.
pub fn is_a_number(ty: &str) -> bool {
    matches!(
        ty,
        "bool"
            | "f32"
            | "f64"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "isize"
            | "u8"
            | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "usize"
    )
}

/// Whether this number can also be a letter, so that a list of them is text.
pub fn is_letter(ty: &str) -> bool {
    matches!(ty, "u8" | "u16")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_sorted() {
        assert!(COMMON_WORDS.is_sorted());
    }
}
