//! What we know about well known libraries.
//!
//! The sinks were compared with the Rust models of [CodeQL][1], which are free
//! to use under the MIT licence.
//!
//! [1]: https://github.com/github/codeql/tree/main/rust/ql/lib/codeql/rust/frameworks

use std::cell::Cell;

use zeroday_ast::{File, Kind, NodeId, Place, Project, TUPLE, Type, UNKNOWN_ERROR};

/// What comes out of a function.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effect {
    /// Every argument can be in the result.
    Passes,
    /// Nothing of its arguments is in the result.
    Clean,
    /// Only the first one is in it, which is `x` for `x.name()`.
    First,
    /// The first two, which are `x` and `a` in `x.name(a, b)`.
    FirstTwo,
    /// What its closure gives back.
    Closure,
    /// The same, or its second argument, which is the `other` in `x.map_or(other, f)`.
    ClosureOrOther,
}

/// The effect of a function or method of the standard library, by its last name.
/// These names mean the same almost everywhere.
pub fn function(name: &str) -> Option<Effect> {
    Some(match name {
        // An error is a message, and not data to work with.
        "Err" => Effect::Clean,
        // In actix, `request.app_data()` gives what the server keeps. In others, the code
        // that runs before puts it into `request.extensions()`.
        "app_data" | "extensions" | "extensions_mut" => Effect::Clean,
        // The program picks the name of a temporary file.
        "into_temp_path" => Effect::Clean,
        // In tower, these give a request to a client or a server. The answer is not what the
        // visitor sent.
        "call" | "oneshot" => Effect::Clean,
        // These answer requests later. No request comes out of them.
        "make_service_fn"
        | "serve_connection"
        | "serve_connection_with_upgrades"
        | "service_fn" => Effect::Clean,
        "len"
        | "as_bool"
        | "is_empty"
        | "contains"
        | "contains_key"
        | "starts_with"
        | "ends_with"
        | "eq"
        | "ne"
        | "cmp"
        | "partial_cmp"
        | "eq_ignore_ascii_case"
        | "count"
        | "capacity"
        | "any"
        | "all"
        | "position"
        | "is_some"
        | "is_none"
        | "is_ok"
        | "is_err"
        | "is_some_and"
        | "is_none_or"
        | "is_ok_and"
        | "is_match"
        | "exists"
        | "is_file"
        | "is_dir"
        | "is_absolute"
        | "is_relative"
        | "is_ascii"
        | "is_alphanumeric"
        | "is_ascii_alphanumeric"
        | "is_ascii_digit"
        | "is_numeric"
        | "is_alphabetic"
        | "hash"
        | "drop"
        | "clear"
        | "sort"
        | "size_hint"
        | "type_id" => Effect::Clean,
        "map" | "and_then" | "then" | "flat_map" | "filter_map" | "map_while" | "map_or_else"
        | "scan" | "fold" | "try_fold" | "spawn" | "spawn_blocking" | "from_fn" | "call_once" => {
            Effect::Closure
        }
        "map_or" => Effect::ClosureOrOther,
        // From `sql_builder`, which escapes the value, but not the name of the column.
        "and_where_in_quoted"
        | "and_where_like"
        | "and_where_like_any"
        | "and_where_like_left"
        | "and_where_like_right"
        | "and_where_not_in_quoted"
        | "and_where_not_like"
        | "and_where_not_like_any"
        | "and_where_not_like_left"
        | "and_where_not_like_right"
        | "or_where_like"
        | "or_where_like_any"
        | "or_where_like_left"
        | "or_where_like_right"
        | "or_where_not_like"
        | "or_where_not_like_any"
        | "or_where_not_like_left"
        | "or_where_not_like_right"
        | "set_str" => Effect::FirstTwo,
        // The other arguments choose, but are not in the result.
        "bind" | "context" | "with_context" | "wrap_err" | "wrap_err_with" | "map_err"
        | "expect" | "ok_or" | "ok_or_else" | "inspect" | "inspect_err" | "filter" | "find"
        | "skip" | "take" | "skip_while" | "take_while" | "step_by" | "nth" | "get" | "get_mut"
        | "split_at" | "truncate" | "remove" | "swap_remove" | "split" | "rsplit" | "splitn"
        | "rsplitn" | "split_once" | "rsplit_once" | "strip_prefix" | "strip_suffix"
        | "trim_matches" | "trim_start_matches" | "trim_end_matches" | "sort_by"
        | "sort_by_key" | "retain" | "max_by_key" | "min_by_key" | "chunks" | "windows"
        | "with_capacity" => Effect::First,
        "to_string"
        | "find_position"
        | "then_some"
        | "to_owned"
        | "to_vec"
        | "clone"
        | "cloned"
        | "copied"
        | "into"
        | "from"
        | "try_into"
        | "try_from"
        | "from_str"
        | "from_utf8"
        | "from_utf8_lossy"
        | "new"
        | "as_str"
        | "as_ref"
        | "as_mut"
        | "as_deref"
        | "as_deref_mut"
        | "as_bytes"
        | "as_slice"
        | "as_path"
        | "as_os_str"
        | "borrow"
        | "borrow_mut"
        | "deref"
        | "deref_mut"
        | "into_bytes"
        | "into_string"
        | "into_boxed_str"
        | "into_iter"
        | "into_inner"
        | "into_owned"
        | "to_str"
        | "to_string_lossy"
        | "to_path_buf"
        | "to_lowercase"
        | "to_uppercase"
        | "to_ascii_lowercase"
        | "to_ascii_uppercase"
        | "trim"
        | "trim_start"
        | "trim_end"
        | "unwrap"
        | "unwrap_or"
        | "unwrap_or_else"
        | "unwrap_or_default"
        | "ok"
        | "err"
        | "or"
        | "or_else"
        | "iter"
        | "iter_mut"
        | "chars"
        | "char_indices"
        | "bytes"
        | "lines"
        | "split_whitespace"
        | "split_ascii_whitespace"
        | "next"
        | "next_back"
        | "peek"
        | "peekable"
        | "last"
        | "first"
        | "last_mut"
        | "first_mut"
        | "rev"
        | "enumerate"
        | "zip"
        | "chain"
        | "collect"
        | "sum"
        | "join"
        | "concat"
        | "repeat"
        | "replace"
        | "replacen"
        | "extend"
        | "extend_from_slice"
        | "append"
        | "push"
        | "push_str"
        | "push_back"
        | "push_front"
        | "insert"
        | "insert_str"
        | "entry"
        | "or_insert"
        | "or_insert_with"
        | "or_default"
        | "pop"
        | "pop_front"
        | "pop_back"
        | "drain"
        | "keys"
        | "values"
        | "values_mut"
        | "into_keys"
        | "into_values"
        | "flatten"
        | "flatten_ok"
        | "transpose"
        | "unzip"
        | "partition"
        | "swap"
        | "max"
        | "min"
        | "clamp"
        | "write_str"
        | "write_fmt"
        | "by_ref"
        | "lock"
        | "read"
        | "write"
        | "load"
        | "store"
        | "display"
        | "components"
        | "file_name"
        | "file_stem"
        | "extension"
        | "parent"
        | "with_extension"
        | "with_file_name"
        | "parse" => Effect::Passes,
        // `Some(x)`, `Json(x)` or your own `Query(x)`.
        _ if name.starts_with(char::is_uppercase) => Effect::Passes,
        _ => return None,
    })
}

/// Whether a function only sets up what is done with each request, by its full name.
pub fn is_middleware(function: &str) -> bool {
    let mut parts = function.rsplit("::");
    let name = parts.next().unwrap_or_default();
    let makes_it = ["from_extractor", "from_fn", "map_request", "map_response"]
        .iter()
        .any(|start| name.starts_with(start));
    makes_it && parts.next() == Some("middleware")
}

/// Whether a method of a type gives a request to the code that answers it. The answer is
/// not what the visitor sent.
pub fn answers(ty: &str, method: &str) -> bool {
    ty.ends_with("::Next") && matches!(method, "call" | "run")
}

/// Whether a method gives a number, by its name, as `value.as_u64()` does for JSON.
pub fn gives_a_number(method: &str) -> bool {
    let ty = method.strip_prefix("as_");
    ty.is_some_and(|ty| cannot_hold_text(ty) && ty.starts_with(|c: char| c.is_ascii_lowercase()))
}

/// Methods that do something else on other types. `map.get(key)` gives something
/// from the map, but `client.get(url)` can give anything.
pub fn has_many_meanings(method: &str) -> bool {
    matches!(
        method,
        "append"
            | "filter"
            | "find"
            | "get"
            | "get_mut"
            | "insert"
            | "load"
            | "read"
            | "remove"
            | "replace"
            | "store"
            | "take"
            | "write"
    )
}

/// Whether a method is not the one of the standard library, because of what it
/// gets. There `count` gets nothing and `filter` gets a closure, so
/// `query.count("id").filter(name)` has other ones.
pub fn is_another(method: &str, file: &File, args: &[NodeId]) -> bool {
    match method {
        "count" | "is_empty" | "len" | "sort" => !args.is_empty(),
        "all" | "any" | "exists" | "filter" | "find" | "is_match" | "position" | "sort_by"
        | "sort_by_key" => args.iter().any(|&arg| is_data(file, arg)),
        _ => false,
    }
}

/// Whether a method of an unknown type is likely one of the project's own, and not
/// one of the standard library.
pub fn is_likely_own(method: &str, file: &File, args: &[NodeId]) -> bool {
    function(method).is_none()
        || is_another(method, file, args)
        || has_many_meanings(method) && args.iter().any(|&arg| is_data(file, arg))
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

/// Whether a function gets a path and gives back something else, such as `std::fs::read`.
pub fn only_uses_a_path(function: &str) -> bool {
    let (owner, name) = function.rsplit_once("::").unwrap_or_default();
    let (package, ty) = owner.rsplit_once("::").unwrap_or_default();
    let is_files = |owner: &str| {
        matches!(
            owner,
            "async_std::fs" | "fs_err" | "fs_err::tokio" | "std::fs" | "tokio::fs"
        )
    };
    match ty {
        "File" => is_files(package),
        // `read_dir` gives longer paths.
        _ => is_files(owner) && !matches!(name, "canonicalize" | "read_dir" | "read_link"),
    }
}

/// Whether these methods do what they do in the standard library, by the full
/// name of their type.
pub fn is_well_known(ty: &str) -> bool {
    let first = ty.split("::").next().unwrap_or(ty);
    let last = ty.rsplit("::").next().unwrap_or(ty);
    matches!(first, "std" | "core" | "alloc")
        || CONTAINERS.contains(&last)
        || is_from_a_visitor(ty)
        || cannot_hold_text(ty)
        || HOLDERS.contains(&last)
}

/// Types that work like those of the standard library, by their last name.
const CONTAINERS: &[&str] = &[
    "ArrayVec",
    "AtomicBool",
    "BTreeMap",
    "BinaryHeap",
    "BytesMut",
    "Cell",
    "Cow",
    "DashMap",
    "IndexMap",
    "LinkedList",
    "Map",
    "Mutex",
    "MutexGuard",
    "OnceCell",
    "OnceLock",
    "OsStr",
    "OsString",
    "PathBuf",
    "RefCell",
    "RwLock",
    "SmallVec",
    "String",
    "Url",
    "Value",
    "VecDeque",
    "HashMap",
    "str",
];

/// Whether every method of a type is its own, by its last name. A `Mutex` gives you what
/// is in there, but a `Vec` does not.
pub fn is_a_plain_container(ty: &str) -> bool {
    matches!(
        ty,
        "BTreeMap"
            | "BTreeSet"
            | "BinaryHeap"
            | "HashMap"
            | "HashSet"
            | "IndexMap"
            | "IndexSet"
            | "LinkedList"
            | "OsString"
            | "PathBuf"
            | "String"
            | "Vec"
            | "VecDeque"
    )
}

/// Whether a type is known to hold values of other types, by its last name.
pub fn holds_others(ty: &str) -> bool {
    CONTAINERS.contains(&ty) || HOLDERS.contains(&ty) || is_shared(ty) || is_from_the_server(ty)
}

/// What a method says about the result of a check. `None` if it can say
/// anything, and otherwise whether it says the same or the opposite.
pub fn says_the_same(method: &str) -> Option<bool> {
    match method {
        "context" | "expect" | "inspect_err" | "is_ok" | "is_some" | "map_err" | "ok" | "ok_or"
        | "ok_or_else" | "unwrap" | "with_context" | "wrap_err" => Some(true),
        "err" | "is_err" | "is_none" => Some(false),
        _ => None,
    }
}

/// The effect of a macro.
pub fn macro_(name: &str) -> Option<Effect> {
    Some(match name {
        "format" | "format_args" | "concat" | "vec" | "write" | "writeln" | "json" | "dbg"
        | "try_join" | "join" | "try" | "ready" | "pin" | "params" | "named_params" => {
            Effect::Passes
        }
        "print" | "println" | "eprint" | "eprintln" | "panic" | "unreachable" | "todo"
        | "unimplemented" | "assert" | "assert_eq" | "assert_ne" | "debug_assert"
        | "debug_assert_eq" | "debug_assert_ne" | "matches" | "trace" | "debug" | "info"
        | "warn" | "error" | "log" | "event" | "span" | "anyhow" | "eyre" | "bail" | "ensure"
        | "env" | "option_env" | "include_str" | "include_bytes" | "line" | "file" | "column"
        | "module_path" | "stringify" | "cfg" => Effect::Clean,
        // From `sqlx`, where the command has to be a text in the code.
        "query" | "query_as" | "query_scalar" | "query_file" | "query_file_as" => Effect::Clean,
        _ => return None,
    })
}

/// What a macro is called in its library, also after `use log::info as say`.
/// `None` for one of the project's own, because that can do anything.
pub fn macro_name<'a>(project: &'a Project, file: &'a File, path: NodeId) -> Option<&'a str> {
    let written = file.tree.text(file.tree.kind(path).name()?);
    let names = file.names.globals(path);
    let full = names.first().map_or(written, |name| name);
    let (owner, name) = full.rsplit_once("::").unwrap_or(("", full));
    let is_same = |other: &String| other.rsplit("::").next() == Some(name);
    // Another library can have one with that name, and it can do something else.
    let is_from_std = matches!(
        name,
        "assert"
            | "format"
            | "matches"
            | "panic"
            | "todo"
            | "unimplemented"
            | "unreachable"
            | "vec"
    );
    (project.macros(name).is_empty()
        && names.iter().all(is_same)
        && (!is_from_std || matches!(owner, "" | "alloc" | "core" | "std")))
    .then_some(name)
}

/// Types and functions for something that changes without `mut`.
pub fn is_shared(name: &str) -> bool {
    matches!(
        name,
        "ArcSwap"
            | "ArrayQueue"
            | "Cell"
            | "DashMap"
            | "DashSet"
            | "Mutex"
            | "OnceCell"
            | "OnceLock"
            | "RefCell"
            | "RwLock"
            | "SegQueue"
            | "Sender"
            | "SyncSender"
            | "UnboundedSender"
            | "bounded"
            | "channel"
            | "sync_channel"
            | "unbounded"
            | "unbounded_channel"
    )
}

/// Methods that give a way to change something that is not `mut`.
pub fn opens(method: &str) -> bool {
    matches!(
        method,
        "blocking_lock"
            | "blocking_write"
            | "borrow_mut"
            | "lock"
            | "lock_owned"
            | "try_borrow_mut"
            | "try_lock"
            | "try_write"
            | "write"
            | "write_owned"
    )
}

/// Functions and methods that run a closure or a future, or make it easier to do so.
/// They give what comes out of it.
pub fn runs(name: &str) -> bool {
    matches!(
        name,
        "block_in_place"
            | "block_on"
            | "boxed"
            | "boxed_local"
            | "catch_unwind"
            | "in_current_span"
            | "instrument"
            | "spawn"
            | "spawn_blocking"
            | "spawn_local"
            | "timeout"
    )
}

/// Whether something is from a library that runs futures or threads.
pub fn is_a_runtime(name: &str) -> bool {
    matches!(
        name.split("::").next(),
        Some(
            "actix_rt"
                | "actix_web"
                | "async_std"
                | "futures"
                | "futures_executor"
                | "futures_util"
                | "pollster"
                | "rayon"
                | "smol"
                | "std"
                | "tauri"
                | "tokio"
                | "tokio_util"
                | "wasm_bindgen_futures"
        )
    )
}

/// Whether a function runs what it gets at the same time as what comes next.
pub fn spawns(name: &str) -> bool {
    name.starts_with("spawn")
}

/// Whether a function may run the closure it gets later.
pub fn may_run_later(name: &str) -> bool {
    spawns(name) || function(name).is_none()
}

/// Methods that give another way to the same data, if it can change without
/// `mut`.
pub fn is_same_place(method: &str) -> bool {
    matches!(method, "clone" | "downgrade" | "subscribe" | "upgrade")
}

/// Methods that give a part of what they are called on, and not a copy. After
/// `let mut first = list.get_mut(0)`, writing to `first` changes `list`.
pub fn gives_a_part(method: &str) -> bool {
    opens(method)
        || method.ends_with("_mut")
        || matches!(
            method,
            "by_ref" | "drain" | "entry" | "into_iter" | "or_default"
        )
        || method.starts_with("or_insert")
        || method.starts_with("get_or_insert")
}

/// Methods that give the same parts, or some of them.
pub fn keeps_the_parts(method: &str) -> bool {
    matches!(
        method,
        "chain"
            | "context"
            | "enumerate"
            | "expect"
            | "filter"
            | "find"
            | "last"
            | "map"
            | "next"
            | "nth"
            | "ok"
            | "ok_or"
            | "ok_or_else"
            | "peekable"
            | "rev"
            | "skip"
            | "take"
            | "unwrap"
            | "zip"
    )
}

/// Methods that give something with the same fields. The value can also be in a list, a
/// `Box` or an `Option`, because we do not tell those apart from what is in them.
/// `map.get(key)` is none of them, because it only gives the second part of a pair.
pub fn keeps_fields(method: &str) -> bool {
    matches!(
        method,
        "and_then"
            | "as_deref"
            | "as_deref_mut"
            | "as_mut"
            | "as_ref"
            | "as_slice"
            | "blocking_lock"
            | "blocking_read"
            | "blocking_write"
            | "borrow"
            | "borrow_mut"
            | "by_ref"
            | "chain"
            | "clone"
            | "cloned"
            | "collect"
            | "context"
            | "copied"
            | "drain"
            | "expect"
            | "filter"
            | "filter_map"
            | "find"
            | "first"
            | "first_mut"
            | "flat_map"
            | "flatten"
            | "for_each"
            | "inspect"
            | "inspect_err"
            | "into_iter"
            | "iter"
            | "iter_mut"
            | "last"
            | "last_mut"
            | "lock"
            | "lock_owned"
            | "map"
            | "map_err"
            | "map_while"
            | "next"
            | "next_back"
            | "nth"
            | "ok"
            | "ok_or"
            | "ok_or_else"
            | "or"
            | "or_else"
            | "peekable"
            | "pop"
            | "pop_back"
            | "pop_front"
            | "read"
            | "read_owned"
            | "rev"
            | "skip"
            | "skip_while"
            | "step_by"
            | "take"
            | "take_while"
            | "then"
            | "to_owned"
            | "to_vec"
            | "try_lock"
            | "unwrap"
            | "unwrap_or"
            | "unwrap_or_default"
            | "unwrap_or_else"
            | "with_context"
            | "wrap_err"
            | "wrap_err_with"
            | "write"
            | "write_owned"
    )
}

/// Methods that write into a text or list.
pub fn writes_to_it(method: &str) -> bool {
    matches!(
        method,
        "append"
            | "clone_from"
            | "clone_from_slice"
            | "copy_from_slice"
            | "extend"
            | "extend_from_slice"
            | "insert"
            | "insert_str"
            | "push"
            | "push_back"
            | "push_front"
            | "push_str"
            | "replace_range"
            | "write_str"
    )
}

/// Methods that put something into a list or a channel, and do not change it.
pub fn fills(method: &str) -> bool {
    let sends = matches!(
        method,
        "blocking_send" | "send" | "try_send" | "unbounded_send"
    );
    sends || writes_to_it(method)
}

/// Methods that give the same value in another form.
pub fn is_a_view(method: &str) -> bool {
    matches!(
        method,
        "as_str"
            | "as_ref"
            | "as_deref"
            | "as_bytes"
            | "as_path"
            | "as_slice"
            | "borrow"
            | "deref"
            | "to_string"
            | "to_owned"
            | "clone"
            | "into"
    )
}

/// Functions of one or more types or modules that do harm with untrusted data.
pub struct Sinks {
    /// Those with the same kind are dangerous for the same reason.
    pub kind: &'static str,
    pub owners: &'static [&'static str],
    pub names: &'static [&'static str],
    pub args: &'static [usize],
    /// The packages that use these types, if the name of a method is enough. Most
    /// connections come out of a pool, and then nobody writes down their type.
    pub used_by: &'static [&'static str],
}

pub const SINKS: &[Sinks] = &[
    Sinks {
        kind: "sql",
        owners: &["sqlx"],
        names: &[
            "query",
            "query_as",
            "query_as_with",
            "query_scalar",
            "query_scalar_with",
            "query_with",
            "raw_sql",
        ],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "sql",
        owners: &["sqlx::QueryBuilder"],
        names: &["new", "push", "with_arguments"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "sql",
        owners: &[
            "sqlx::AnyConnection",
            "sqlx::AnyPool",
            "sqlx::MySqlConnection",
            "sqlx::MySqlPool",
            "sqlx::PgConnection",
            "sqlx::PgPool",
            "sqlx::Pool",
            "sqlx::SqliteConnection",
            "sqlx::SqlitePool",
            "sqlx::Transaction",
        ],
        names: &[
            "describe",
            "execute",
            "execute_many",
            "fetch",
            "fetch_all",
            "fetch_many",
            "fetch_one",
            "fetch_optional",
            "prepare",
        ],
        args: &[0],
        used_by: &["sqlx"],
    },
    Sinks {
        kind: "sql",
        owners: &[
            "duckdb::Connection",
            "duckdb::Transaction",
            "libsql::Connection",
            "libsql::Transaction",
            "rusqlite::Connection",
            "rusqlite::Transaction",
        ],
        names: &[
            "execute",
            "execute_batch",
            "prepare",
            "prepare_cached",
            "prepare_with_flags",
            "query",
            "query_one",
            "query_row",
            "query_row_and_then",
        ],
        args: &[0],
        used_by: &["duckdb", "libsql", "sqlite"],
    },
    Sinks {
        kind: "sql",
        owners: &[
            "deadpool_postgres::Client",
            "deadpool_postgres::Transaction",
            "postgres::Client",
            "postgres::Transaction",
            "tokio_postgres::Client",
            "tokio_postgres::Transaction",
        ],
        names: &[
            "batch_execute",
            "execute",
            "execute_raw",
            "prepare",
            "prepare_cached",
            "prepare_typed",
            "query",
            "query_one",
            "query_opt",
            "query_raw",
            "query_typed",
            "query_typed_raw",
            "simple_query",
            "simple_query_raw",
        ],
        args: &[0],
        used_by: &["postgres"],
    },
    Sinks {
        kind: "sql",
        owners: &[
            "mysql::Conn",
            "mysql::PooledConn",
            "mysql::Transaction",
            "mysql_async::Conn",
            "mysql_async::Transaction",
        ],
        names: &[
            "exec",
            "exec_drop",
            "exec_first",
            "exec_iter",
            "exec_map",
            "prep",
            "query",
            "query_drop",
            "query_first",
            "query_first_opt",
            "query_fold",
            "query_fold_opt",
            "query_iter",
            "query_map",
            "query_map_opt",
            "query_opt",
        ],
        args: &[0],
        used_by: &["mysql"],
    },
    Sinks {
        kind: "sql",
        owners: &["diesel", "diesel::dsl", "diesel_async"],
        names: &["sql", "sql_query"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "sql",
        owners: &[
            "diesel::MysqlConnection",
            "diesel::PgConnection",
            "diesel::SqliteConnection",
            "diesel_async::AsyncMysqlConnection",
            "diesel_async::AsyncPgConnection",
        ],
        names: &["batch_execute"],
        args: &[0],
        used_by: &["diesel"],
    },
    Sinks {
        kind: "sql",
        owners: &["sea_orm::Statement"],
        names: &["from_sql_and_values", "from_string"],
        args: &[1],
        used_by: &[],
    },
    Sinks {
        kind: "sql",
        owners: &[
            "sea_orm::DatabaseConnection",
            "sea_orm::DatabaseTransaction",
        ],
        names: &["execute_unprepared"],
        args: &[0],
        used_by: &["sea_orm"],
    },
    Sinks {
        kind: "path",
        owners: &["async_std::fs", "fs_err", "std::fs", "tokio::fs"],
        names: &[
            "create_dir",
            "create_dir_all",
            "exists",
            "metadata",
            "read",
            "read_dir",
            "read_link",
            "read_to_string",
            "remove_dir",
            "remove_dir_all",
            "remove_file",
            "set_permissions",
            "symlink_metadata",
            "try_exists",
            "write",
        ],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &[
            "async_std::fs",
            "fs_err",
            "std::fs",
            "std::os::unix::fs",
            "std::os::windows::fs",
            "tokio::fs",
        ],
        names: &[
            "copy",
            "hard_link",
            "rename",
            "soft_link",
            "symlink",
            "symlink_dir",
            "symlink_file",
        ],
        args: &[0, 1],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &[
            "async_std::fs::File",
            "async_std::fs::OpenOptions",
            "fs_err::File",
            "fs_err::OpenOptions",
            "std::fs::DirBuilder",
            "std::fs::File",
            "std::fs::OpenOptions",
            "tokio::fs::DirBuilder",
            "tokio::fs::File",
            "tokio::fs::OpenOptions",
        ],
        names: &[
            "create",
            "create_buffered",
            "create_new",
            "open",
            "open_buffered",
        ],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &["actix_files::NamedFile", "rocket::fs::NamedFile"],
        names: &["open", "open_async"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &[
            "tower_http::services::ServeDir",
            "tower_http::services::ServeFile",
        ],
        names: &["new"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "shell",
        owners: &[
            "async_process::Command",
            "async_std::process::Command",
            "std::process::Command",
            "tokio::process::Command",
        ],
        names: &["arg", "args", "new"],
        args: &[0],
        used_by: &[],
    },
    // Not every client has all of these.
    Sinks {
        kind: "url",
        owners: &[
            "attohttpc",
            "attohttpc::Session",
            "awc::Client",
            "awc::ClientBuilder",
            "hyper::Client",
            "hyper::client::Client",
            "hyper_util::client::legacy::Client",
            "isahc",
            "isahc::HttpClient",
            "isahc::HttpClientBuilder",
            "minreq",
            "reqwest",
            "reqwest::Client",
            "reqwest::ClientBuilder",
            "reqwest::blocking",
            "reqwest::blocking::Client",
            "reqwest::blocking::ClientBuilder",
            "reqwest_middleware::ClientBuilder",
            "reqwest_middleware::ClientWithMiddleware",
            "surf",
            "surf::Client",
            "ureq",
            "ureq::Agent",
            "ureq::AgentBuilder",
        ],
        names: &[
            "connect",
            "delete",
            "delete_async",
            "get",
            "get_async",
            "head",
            "head_async",
            "options",
            "patch",
            "post",
            "post_async",
            "put",
            "put_async",
            "request_from",
            "trace",
            "ws",
        ],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &[
            "awc::Client",
            "reqwest::Client",
            "reqwest::ClientBuilder",
            "reqwest::blocking::Client",
            "reqwest::blocking::ClientBuilder",
            "reqwest_middleware::ClientBuilder",
            "reqwest_middleware::ClientWithMiddleware",
            "surf::Client",
            "ureq",
            "ureq::Agent",
            "ureq::AgentBuilder",
        ],
        names: &["request", "request_url"],
        args: &[1],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &[
            "attohttpc::RequestBuilder",
            "minreq::Request",
            "reqwest::Request",
            "reqwest::blocking::Request",
            "surf::Request",
            "surf::RequestBuilder",
        ],
        names: &["new"],
        args: &[1],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &[
            "http::Request",
            "http::request::Builder",
            "hyper::Request",
            "isahc::Request",
        ],
        names: &["uri"],
        args: &[0],
        used_by: &[],
    },
    // `*request.uri_mut() = address`
    Sinks {
        kind: "url",
        owners: &[
            "axum::extract::Request",
            "http::Request",
            "hyper::Request",
            "reqwest::Request",
        ],
        names: &["uri_mut", "url_mut"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: ONLY_FUNCTIONS,
        names: &[
            "connect", "delete", "get", "head", "options", "patch", "post", "put", "trace",
        ],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &[
            "async_std::net::TcpStream",
            "std::net::TcpStream",
            "tokio::net::TcpSocket",
            "tokio::net::TcpStream",
        ],
        names: &["connect", "connect_timeout"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &["tonic::transport::Channel", "tonic::transport::Endpoint"],
        names: &["from_shared", "new"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &["curl::easy::Easy", "curl::easy::Easy2"],
        names: &["url"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &["tokio_tungstenite", "tungstenite"],
        names: &[
            "connect",
            "connect_async",
            "connect_async_tls_with_config",
            "connect_async_with_config",
            "connect_with_config",
        ],
        args: &[0],
        used_by: &[],
    },
];

/// Types with a `Type::get(address)`, but without an `x.get(address)`.
const ONLY_FUNCTIONS: &[&str] = &["http::Request", "hyper::Request", "isahc::Request"];

/// Whether a type does not have a method that we know as a function of it. In
/// `request.headers_ref().get(name)`, the `get` is of something else.
pub fn is_no_method(ty: &str, name: &str) -> bool {
    ONLY_FUNCTIONS.contains(&ty) && !matches!(name, "uri" | "uri_mut")
}

/// The type that a function gives, if that is not the one it belongs to.
pub fn gives(function: &str) -> Option<&'static str> {
    match function {
        "surf::client" => Some("surf::Client"),
        "ureq::agent" => Some("ureq::Agent"),
        "ureq::builder" => Some("ureq::AgentBuilder"),
        _ => None,
    }
}

/// Packages that lend out connections of others.
const POOLS: &[&str] = &[
    "bb8",
    "deadpool",
    "mobc",
    "r2d2",
    "rocket_db_pools",
    "rocket_sync_db_pools",
];

/// The packages for databases.
pub fn databases() -> impl Iterator<Item = &'static str> {
    let sinks = SINKS.iter().filter(|sinks| sinks.kind == "sql");
    sinks.flat_map(|sinks| sinks.used_by.iter().copied())
}

/// Whether something is from one of these packages, or from one that lends out
/// their connections. That is by its full name.
pub fn is_from(name: &str, packages: &[&str]) -> bool {
    let first = name.split("::").next().unwrap_or(name);
    POOLS.iter().any(|pool| first.starts_with(pool))
        || packages.iter().any(|package| first.contains(package))
}

/// Whether a type is a database connection, by its full name.
fn is_a_connection(ty: &str) -> bool {
    let mut ends = ["Client", "Conn", "Connection", "Pool", "Transaction"].iter();
    ends.any(|end| ty.ends_with(end)) && is_from(ty, &databases().collect::<Vec<_>>())
}

/// Packages with a `client.query(..)` that has nothing to do with SQL.
const OTHER_CLIENTS: &[&str] = &[
    "awc",
    "elasticsearch",
    "hyper",
    "isahc",
    "meilisearch_sdk",
    "octocrab",
    "opensearch",
    "redis",
    "reqwest",
    "surf",
    "ureq",
];

/// Whether something is from one of those, by its full name.
pub fn is_other_client(name: &str) -> bool {
    let first = name.split("::").next().unwrap_or(name);
    name.contains("::") && OTHER_CLIENTS.iter().any(|client| first.starts_with(client))
}

/// Functions that only put a value into something else, by their full names.
pub fn is_wrapper(name: &str) -> bool {
    let mut parts = name.rsplit("::");
    match (parts.next(), parts.next()) {
        (Some("Some" | "Ok"), None) => true,
        (Some("new"), Some(ty)) => {
            matches!(
                ty,
                "Arc" | "Box" | "Mutex" | "Pin" | "Rc" | "RefCell" | "RwLock"
            )
        }
        (Some("pin"), Some(ty)) => matches!(ty, "Arc" | "Box" | "Rc"),
        _ => false,
    }
}

/// Functions and methods that give a statement and not a connection.
pub fn makes_a_statement(name: &str) -> bool {
    let mut starts = ["bind", "from_s", "prep", "query", "raw_sql", "sql"].iter();
    starts.any(|start| name.starts_with(start))
}

/// Of those, the ones that get the whole command. Their other arguments go to
/// the database apart from it, so nothing dangerous comes out.
pub fn takes_a_command(name: &str) -> bool {
    let is_it = matches!(
        name,
        "from_sql_and_values"
            | "from_string"
            | "query"
            | "query_as"
            | "query_as_with"
            | "query_scalar"
            | "query_scalar_with"
            | "query_with"
            | "raw_sql"
            | "sql_query"
    );
    is_it || name == "prep" || name.starts_with("prepare")
}

/// Whether a function starts a query that diesel builds, by its full name. `execute` gets the
/// connection there, as in `update(users).set(..).execute(&mut db)`.
pub fn starts_a_query(name: &str) -> bool {
    let (owner, name) = name.rsplit_once("::").unwrap_or(("", name));
    let is_it = matches!(
        name,
        "delete" | "insert_into" | "insert_or_ignore_into" | "replace_into" | "select" | "update"
    );
    // Without an owner, it is from `use diesel::dsl::*`.
    is_it && (owner.is_empty() || owner.split("::").next() == Some("diesel"))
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

/// Methods in diesel that get only the connection, as in `users.load(&mut db)`.
pub fn runs_on(method: &str) -> bool {
    matches!(
        method,
        "execute" | "first" | "get_result" | "get_results" | "load" | "load_iter"
    )
}

/// Whether every method of a type gives the same value back, so that
/// `Command::new("ls").arg("-l")` is still a `Command`.
pub fn is_a_builder(ty: &str) -> bool {
    let last = ty.rsplit("::").next().unwrap_or(ty);
    matches!(last, "Command" | "DirBuilder" | "OpenOptions" | "QueryBuilder")
        // Many other types are called `Request`.
        || matches!(
            ty,
            "http::Request" | "http::request::Builder" | "hyper::Request" | "isahc::Request"
        )
}

/// Whether a method makes what the builder is for, as in
/// `Client::builder().timeout(limit).build()`.
pub fn builds(method: &str) -> bool {
    matches!(method, "build" | "build_http" | "finish" | "new_agent")
}

/// Web frameworks, by the first part of their names.
const FRAMEWORKS: &[&str] = &[
    "actix_multipart",
    "actix_web",
    "actix_web_actors",
    "actix_web_lab",
    "actix_ws",
    "axum",
    "axum_extra",
    "http",
    "hyper",
    "lambda_http",
    "ntex",
    "poem",
    "rocket",
    "salvo",
    "tide",
    "tonic",
    "warp",
    "web",
];

/// Types of a function input that hold what a visitor sent.
const REQUESTS: &[&str] = &[
    "BodyStream",
    "Bytes",
    "CookieJar",
    "Cookies",
    "Form",
    "HeaderMap",
    "Host",
    "HttpRequest",
    "Json",
    "Multipart",
    "MultipartForm",
    "OriginalUri",
    "Parts",
    "Path",
    "Payload",
    "Protobuf",
    "Query",
    "RawForm",
    "RawPathParams",
    "RawQuery",
    "Request",
    "ServiceRequest",
    "TypedHeader",
    "Uri",
    "WebSocket",
];

/// Whether a type holds what a visitor sent. A name with only one part comes
/// from code without its imports, such as an example.
pub fn is_from_a_visitor(ty: &str) -> bool {
    let (framework, name) = match ty.rsplit_once("::") {
        Some((path, name)) => (path.split("::").next(), name),
        None => (None, ty),
    };
    let is_known = framework.is_some_and(|first| FRAMEWORKS.contains(&first));
    // Many programs have a `Message` of their own.
    REQUESTS.contains(&name) && (is_known || framework.is_none()) || name == "Message" && is_known
}

/// Who has a value of a type from the `http` crate, which servers and clients
/// share.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HeldBy {
    /// Only a client.
    Client,
    /// A server or a client.
    Both,
    /// Anybody, and in a server only a function that answers requests.
    Function,
}

/// Whether a function escapes every letter that means something in an address. It still
/// leaves `..` and the names of hosts as they are.
pub fn escapes(function: &str) -> bool {
    matches!(
        function,
        "form_urlencoded::byte_serialize"
            | "url::form_urlencoded::byte_serialize"
            | "urlencoding::encode"
            | "urlencoding::encode_binary"
    )
}

/// Whether a method gives the same text again, or something about it, and does not
/// change it.
pub fn only_shows(method: &str) -> bool {
    matches!(
        method,
        "as_ref"
            | "as_str"
            | "borrow"
            | "clone"
            | "collect"
            | "deref"
            | "into"
            | "into_owned"
            | "into_string"
            | "is_empty"
            | "len"
            | "to_owned"
            | "to_string"
    )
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
pub fn is_of_a_server(ty: &str) -> bool {
    ty.starts_with("pingora") || ty.split("::").skip(1).any(|part| part == "server")
}

/// Types that hold the code that answers requests. We follow that code by itself, and it does
/// not come out again.
pub const PARTS_OF_A_SERVER: &[&str] = &[
    "actix_web::App",
    "actix_web::Scope",
    "actix_web::web::ServiceConfig",
    "axum::Router",
    "tower::ServiceBuilder",
    "tower_http::trace::TraceLayer",
];

/// `None` if the type is only for servers. `body` is the `T` of a `Request<T>`.
pub fn held_by(ty: &str, body: Option<&str>) -> Option<HeldBy> {
    let ends = |full: &str| {
        let (path, name) = full.rsplit_once("::").unwrap_or(("", full));
        let package = path.split("::").next().unwrap_or_default();
        (package.to_owned(), name.to_owned())
    };
    let (package, name) = ends(ty);
    if name == "Uri" && matches!(&*package, "" | "axum" | "http" | "hyper" | "tonic") {
        return Some(HeldBy::Function);
    }
    if !matches!(&*package, "" | "axum" | "http" | "hyper") {
        return None;
    }
    if name == "HeaderMap" {
        return Some(HeldBy::Both);
    }
    let (from, body) = ends(body.filter(|_| name == "Request")?);
    match &*body {
        "Empty" | "Full" => Some(HeldBy::Client),
        "Body" if from == "reqwest" => Some(HeldBy::Client),
        // The whole body is there. Most servers read it bit by bit.
        "Bytes" | "String" | "Vec" | "str" => Some(HeldBy::Both),
        _ => None,
    }
}

/// Whether the last name of an input's type says that its data is from the server
/// itself, whatever is in it.
pub fn is_from_the_server(name: &str) -> bool {
    matches!(name, "State" | "Extension" | "Data")
}

/// Whether the last name of an input's type says that it answers requests, such as
/// `impl Service<Request<Body>>`. It does not have one itself.
pub fn gets_requests(name: &str) -> bool {
    matches!(
        name,
        "Endpoint" | "Handler" | "HttpService" | "Layer" | "MakeService" | "Service"
    )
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

/// Functions and methods that get another one to answer requests with, such as
/// `axum::routing::get`.
pub fn is_router(name: &str) -> bool {
    is_route(name) || matches!(name, "any" | "on" | "to")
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
        "FromData" | "FromRequest" | "FromRequestParts" | "OptionalFromRequestParts" | "TypedPath"
    )
}

/// Whether a method makes a value from a request, by its name in one of those traits.
pub fn makes_a_value(method: &str) -> bool {
    matches!(method, "from_data" | "from_request" | "from_request_parts")
}

/// Types that cannot hold text a visitor chose.
const HARMLESS: &[&str] = &[
    "bool",
    "f32",
    "f64",
    "i8",
    "i16",
    "i32",
    "i64",
    "i128",
    "isize",
    "u8",
    "u16",
    "u32",
    "u64",
    "u128",
    "usize",
    "BigDecimal",
    "BigInt",
    "BigUint",
    "DateTime",
    "Decimal",
    "Duration",
    "Instant",
    "IpAddr",
    "Ipv4Addr",
    "Ipv6Addr",
    "NaiveDate",
    "NaiveDateTime",
    "NaiveTime",
    "NonZero",
    "ObjectId",
    "Ordering",
    "SocketAddr",
    "SocketAddrV4",
    "SocketAddrV6",
    "SystemTime",
    "Ulid",
    "Uuid",
];

/// Types that are as harmless as what is in them.
const HOLDERS: &[&str] = &[
    "Arc", "BTreeSet", "Box", "Form", "HashSet", "Json", "Option", "Path", "Query", "Rc", "Result",
    "Vec",
];

/// Whether a type is the address of a computer. It has no text, but it can be one that
/// only the server can reach.
pub fn is_an_address(ty: &str) -> bool {
    let name = ty.rsplit("::").next().unwrap_or(ty);
    matches!(
        name,
        "IpAddr" | "Ipv4Addr" | "Ipv6Addr" | "SocketAddr" | "SocketAddrV4" | "SocketAddrV6"
    )
}

/// Whether a type cannot hold any text, such as a number. With `is_about_urls`, the
/// address of a computer is not harmless.
pub fn is_harmless(project: &Project, ty: &Type, is_about_urls: bool) -> bool {
    /// How many types to look at. Some contain themselves.
    const MAX_TYPES: usize = 100;

    let look = Look {
        project,
        is_about_urls,
        left: Cell::new(MAX_TYPES),
    };
    look.holds_no_text(ty, false)
}

/// See [`is_harmless`].
struct Look<'a> {
    project: &'a Project,
    is_about_urls: bool,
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
        let is_harmless = |ty: &Type| self.holds_no_text(ty, is_in_list || last == "Vec");
        if ty.name == TUPLE {
            return ty.args.iter().all(is_harmless);
        }
        if !self.project.is_own(&ty.name) {
            if self.is_about_urls && is_an_address(&ty.name) {
                return false;
            }
            // The error in a `Result<u32, String>` can have the text.
            let has_text = |ty: &Type| {
                matches!(ty.name.as_str(), "str" | UNKNOWN_ERROR) || ty.name.ends_with("String")
            };
            return cannot_hold_text(&ty.name) && !(is_in_list && is_letter(last))
                || is_a_connection(&ty.name)
                || HOLDERS.contains(&last)
                    && ty.args.first().is_some_and(is_harmless)
                    && !ty.args.get(1).is_some_and(has_text);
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

/// Whether a type is a number or something else that never holds text, such as a
/// `bool` or a `Uuid`.
pub fn cannot_hold_text(ty: &str) -> bool {
    let name = ty.rsplit("::").next().unwrap_or(ty);
    // The `Id` of a type parameter `T` can be anything.
    !ty.starts_with('<') && (HARMLESS.contains(&name) || name.starts_with("NonZero"))
}

/// Whether this number can also be a letter, so that a list of them is text.
pub fn is_letter(ty: &str) -> bool {
    matches!(ty, "u8" | "u16")
}

#[cfg(test)]
mod tests {
    use zeroday_ast::Project;

    use super::*;
    use crate::{Options, Taint, call, find_routes, web_request_params};

    /// Calls every dangerous function we know, with untrusted data in the
    /// argument that matters.
    #[test]
    fn every_sink_is_found() {
        let kinds = [
            ("sql", "sqlx::query"),
            ("path", "std::fs::File::open"),
            ("shell", "std::process::Command::new"),
            ("url", "reqwest::Client::get"),
        ];
        for sinks in SINKS {
            let (_, function) = kinds.iter().find(|(kind, _)| *kind == sinks.kind).unwrap();
            let taint = Taint::new()
                .source(web_request_params())
                .sink(call(function).arg(0));
            for owner in sinks.owners {
                let is_type = owner
                    .rsplit("::")
                    .next()
                    .unwrap()
                    .starts_with(char::is_uppercase);
                for name in sinks.names {
                    for &arg in sinks.args {
                        let args = format!("{}p.name, 1", "1, ".repeat(arg));
                        let mut calls = vec![format!("{owner}::{name}({args})")];
                        if is_type && arg == 0 {
                            calls.push(format!("x.{name}(p.name)"));
                        }
                        for code in calls {
                            let is_real = !(code.starts_with("x.") && is_no_method(owner, name));
                            let code =
                                format!("fn f(Query(p): Query<P>, x: {owner}) {{ {code}; }}");
                            let file = ("src/lib.rs".to_owned(), zeroday_rust::read(code.clone()));
                            let project = Project::new(vec![file], Vec::new());
                            let found = find_routes(&project, &taint, Options::default())
                                .routes
                                .len();
                            assert_eq!(found, usize::from(is_real), "{owner}: {code}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn lists_are_sorted() {
        for sinks in SINKS {
            assert!(sinks.names.is_sorted(), "{:?}", sinks.names);
            assert!(sinks.owners.is_sorted(), "{:?}", sinks.owners);
        }
    }
}
