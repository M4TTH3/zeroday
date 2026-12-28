//! What we know about well known libraries.
//!
//! The sinks were compared with the Rust models of [CodeQL][1], which are free
//! to use under the MIT licence.
//!
//! [1]: https://github.com/github/codeql/tree/main/rust/ql/lib/codeql/rust/frameworks

use std::cell::Cell;

use zeroday_ast::{File, Kind, NodeId, Place, Project, TUPLE, Type};

/// What comes out of a function.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effect {
    /// Every argument can be in the result.
    Passes,
    /// Nothing of its arguments is in the result.
    Clean,
    /// Only the first one is in it, which is `x` for `x.name()`.
    First,
    /// What its closure gives back.
    Closure,
}

/// The effect of a function or method of the standard library, by its last name.
/// These names mean the same almost everywhere.
pub fn function(name: &str) -> Option<Effect> {
    Some(match name {
        // An error is a message, and not data to work with.
        "Err" => Effect::Clean,
        // In actix, `request.app_data()` gives what the server keeps.
        "app_data" => Effect::Clean,
        "len"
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

/// Methods that do something else on other types. `map.get(key)` gives something
/// from the map, but `client.get(url)` can give anything.
pub fn has_many_meanings(method: &str) -> bool {
    matches!(
        method,
        "filter"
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
pub fn can_be_own(method: &str, file: &File, args: &[NodeId]) -> bool {
    function(method).is_none()
        || is_another(method, file, args)
        || has_many_meanings(method) && args.iter().any(|&arg| is_data(file, arg))
}

/// Whether a value is made by another package, so its methods are not the
/// project's own. That is so for `Client::new().post(url).json(&form)`.
pub fn is_foreign(project: &Project, file: &File, value: NodeId) -> bool {
    /// No real chain is longer.
    const MAX_STEPS: usize = 100;

    let mut node = value;
    for _ in 0..MAX_STEPS {
        node = match file.tree.kind(node) {
            Kind::Borrow { value, .. } | Kind::OrReturn { value } => *value,
            // What comes out of a request can be anything.
            Kind::Await { value } if matches!(file.tree.kind(*value), Kind::Call { .. }) => *value,
            Kind::MethodCall {
                receiver,
                method,
                args,
                types,
            } => {
                let name = file.tree.text(*method);
                let is_same = matches!(name, "build" | "expect" | "unwrap");
                // `x.json(&form)` adds something, and `x.json()` gives something.
                if !is_same && (args.is_empty() || !types.is_empty()) {
                    return false;
                }
                *receiver
            }
            Kind::Call { callee, .. } => return is_made_elsewhere(project, file, *callee),
            Kind::Path { .. } => {
                let Some(variable) = file.names.variable(node) else {
                    return false;
                };
                let created = file.names.created_at(variable);
                let mut around = file.tree.around(created);
                match around.next().map(|id| file.tree.kind(id)) {
                    Some(&Kind::Let {
                        value: Some(value), ..
                    }) => value,
                    // After `let (tx, rx) = channel()`, a `tx` has its own methods.
                    Some(Kind::Pattern { path: None, .. }) => {
                        return around.next().is_some_and(|id| match file.tree.kind(id) {
                            Kind::Let {
                                value: Some(value), ..
                            } => is_channel(project, file, *value),
                            _ => false,
                        });
                    }
                    _ => return false,
                }
            }
            _ => return false,
        };
    }
    false
}

fn is_channel(project: &Project, file: &File, value: NodeId) -> bool {
    let Kind::Call { callee, .. } = file.tree.kind(value) else {
        return false;
    };
    let mut names = file.names.globals(*callee).iter();
    names.any(|name| !project.is_own(name) && name.rsplit("::").next().is_some_and(is_shared))
}

/// Whether a function is one of a type in another package, and that type holds
/// nothing of ours. A `Mutex` or a list does.
fn is_made_elsewhere(project: &Project, file: &File, callee: NodeId) -> bool {
    /// Those in the standard library.
    const MODULES: &[&str] = &["env", "fs", "io", "net", "path", "process", "time"];

    let Kind::Path { types, .. } = file.tree.kind(callee) else {
        return false;
    };
    let names = file.names.globals(callee);
    types.is_empty()
        && !names.is_empty()
        && names.iter().all(|name| {
            let mut parts = name.rsplit("::").skip(1);
            let ty = parts.next().unwrap_or("");
            let mut from_start = name.split("::");
            let is_ours = project.is_own(name) || !name.contains("::");
            let is_plain = match from_start.next() {
                Some("std" | "core" | "alloc") => from_start
                    .next()
                    .is_some_and(|name| MODULES.contains(&name)),
                _ => true,
            };
            let holds_others = CONTAINERS.contains(&ty) || HOLDERS.contains(&ty) || is_shared(ty);
            ty.starts_with(char::is_uppercase) && !is_ours && is_plain && !holds_others
        })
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

/// Whether these methods do what they do in the standard library, by the full
/// name of their type.
pub fn is_well_known(ty: &str) -> bool {
    let first = ty.split("::").next().unwrap_or(ty);
    let last = ty.rsplit("::").next().unwrap_or(ty);
    matches!(first, "std" | "core" | "alloc")
        || CONTAINERS.contains(&last)
        || is_from_a_visitor(ty)
        || cannot_hold_text(last)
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
        | "try_join" | "join" | "try" | "ready" | "pin" => Effect::Passes,
        "print" | "println" | "eprint" | "eprintln" | "panic" | "unreachable" | "todo"
        | "unimplemented" | "assert" | "assert_eq" | "assert_ne" | "debug_assert"
        | "debug_assert_eq" | "debug_assert_ne" | "matches" | "trace" | "debug" | "info"
        | "warn" | "error" | "log" | "event" | "span" | "anyhow" | "eyre" | "bail" | "ensure"
        | "env" | "option_env" | "include_str" | "include_bytes" | "line" | "file" | "column"
        | "module_path" | "stringify" | "cfg" => Effect::Clean,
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
    let is_from_std = matches!(
        name,
        "assert" | "panic" | "todo" | "unimplemented" | "unreachable"
    );
    (project.macros(name).is_empty()
        && names.iter().all(is_same)
        && (!is_from_std || matches!(owner, "" | "core" | "std")))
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
            | "try_borrow_mut"
            | "try_lock"
            | "try_write"
            | "write"
    )
}

/// Whether a function may run the closure it gets later, as `spawn` does.
pub fn may_run_later(name: &str) -> bool {
    name.starts_with("spawn") || function(name).is_none()
}

/// Methods that give a part of what they are called on, and not a copy. After
/// `let mut first = list.get_mut(0)`, writing to `first` changes `list`.
pub fn gives_a_part(method: &str) -> bool {
    opens(method)
        || method.ends_with("_mut")
        || matches!(
            method,
            "by_ref" | "drain" | "entry" | "or_default" | "or_insert" | "or_insert_with"
        )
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
        used_by: &["duckdb", "libsql", "rusqlite", "r2d2_sqlite"],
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
        owners: &["async_std::fs", "fs_err", "std::fs", "tokio::fs"],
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
];

/// Packages that lend out connections of others.
const POOLS: &[&str] = &[
    "bb8",
    "deadpool",
    "deadpool_postgres",
    "mobc",
    "r2d2",
    "rocket_db_pools",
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
    POOLS.contains(&first) || packages.iter().any(|package| first.contains(package))
}

/// Packages with a `client.query(..)` that has nothing to do with SQL.
const OTHER_CLIENTS: &[&str] = &["awc", "hyper", "isahc", "redis", "reqwest", "surf", "ureq"];

/// Whether something is from one of those, by its full name.
pub fn is_other_client(name: &str) -> bool {
    let first = name.split("::").next();
    first.is_some_and(|first| OTHER_CLIENTS.contains(&first))
}

/// Functions that only put a value into something else, by their full names.
pub fn is_wrapper(name: &str) -> bool {
    let mut parts = name.rsplit("::");
    match (parts.next(), parts.next()) {
        (Some("Some" | "Ok"), None) => true,
        (Some("new"), Some(ty)) => {
            matches!(ty, "Arc" | "Box" | "Mutex" | "Rc" | "RefCell" | "RwLock")
        }
        _ => false,
    }
}

/// Functions and methods that give a statement and not a connection.
pub fn makes_a_statement(name: &str) -> bool {
    let mut starts = ["bind", "from_s", "prep", "query", "raw_sql", "sql"].iter();
    starts.any(|start| name.starts_with(start))
}

/// Types of a statement and not of a connection, by their full name.
pub fn is_a_statement(ty: &str) -> bool {
    let last = ty.rsplit("::").next().unwrap_or(ty);
    let mut parts = ["Map", "Query", "Row", "Statement"].iter();
    parts.any(|part| last.contains(part)) && last != "Queryable"
}

/// Methods that run something in a database. They do not put it into the
/// connection.
pub fn runs_a_statement(name: &str) -> bool {
    let mut starts = [
        "batch_execute",
        "exec",
        "fetch",
        "get_result",
        "prep",
        "query",
    ]
    .iter();
    starts.any(|start| name.starts_with(start))
}

/// Types where every method gives the same value back, so that
/// `Command::new("ls").arg("-l")` is still a `Command`.
pub const BUILDERS: &[&str] = &["Command", "DirBuilder", "OpenOptions", "QueryBuilder"];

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

/// Whether the last name of an input's type says that its data is from the server
/// itself, whatever is in it.
pub fn is_from_the_server(name: &str) -> bool {
    matches!(name, "State" | "Extension" | "Data")
}

/// Attributes that make a function answer a request, by their last name.
pub fn is_route(attribute: &str) -> bool {
    matches!(
        attribute,
        "connect" | "delete" | "get" | "head" | "options" | "patch" | "post" | "put" | "route"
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
        "FromData" | "FromRequest" | "FromRequestParts" | "OptionalFromRequestParts"
    )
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
    "SystemTime",
    "Ulid",
    "Uuid",
];

/// Types that are as harmless as what is in them.
const HOLDERS: &[&str] = &[
    "Arc", "BTreeSet", "Box", "Form", "HashSet", "Json", "Option", "Path", "Query", "Rc", "Result",
    "Vec",
];

/// Whether a type cannot hold any text, such as a number.
pub fn is_harmless(project: &Project, ty: &Type) -> bool {
    /// How many types to look at. Some contain themselves.
    const MAX_TYPES: usize = 100;

    holds_no_text(project, ty, &Cell::new(MAX_TYPES))
}

fn holds_no_text(project: &Project, ty: &Type, left: &Cell<usize>) -> bool {
    let Some(fewer) = left.get().checked_sub(1) else {
        return false;
    };
    left.set(fewer);
    let last = ty.name.rsplit("::").next().unwrap_or(&ty.name);
    let is_harmless = |ty: &Type| holds_no_text(project, ty, left);
    if ty.name == TUPLE {
        return ty.args.iter().all(is_harmless);
    }
    if !project.is_own(&ty.name) {
        let is_in = |ty: &Type| match last {
            // A list of these is often text.
            "Vec" => !is_letter(&ty.name) && is_harmless(ty),
            _ => is_harmless(ty),
        };
        // The error in a `Result<u32, String>` can have the text.
        let has_text = |ty: &Type| matches!(ty.name.as_str(), "str") || ty.name.ends_with("String");
        return cannot_hold_text(last)
            || HOLDERS.contains(&last)
                && ty.args.first().is_some_and(is_in)
                && !ty.args.get(1).is_some_and(has_text);
    }
    // Such as `struct UserId(Uuid)`, or an enum that only has numbers.
    let [place] = project.defined(&ty.name)[..] else {
        return false;
    };
    let tree = &project.file(place.file).tree;
    let is_field = |&node: &NodeId| {
        let ty = project.type_of(Place { node, ..place });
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

/// Whether a type is a number or something else that never holds text, such as a
/// `bool` or a `Uuid`.
pub fn cannot_hold_text(ty: &str) -> bool {
    let name = ty.rsplit("::").next().unwrap_or(ty);
    HARMLESS.contains(&name) || name.starts_with("NonZero")
}

/// Whether this number can also be a letter, so that a list of them is text.
pub fn is_letter(ty: &str) -> bool {
    matches!(ty, "u8" | "u16")
}

#[cfg(test)]
mod tests {
    use zeroday_ast::Project;

    use super::*;
    use crate::{Taint, call, find_routes, web_request_params};

    /// Calls every dangerous function we know, with untrusted data in the
    /// argument that matters.
    #[test]
    fn every_sink_is_found() {
        let kinds = [
            ("sql", "sqlx::query"),
            ("path", "std::fs::File::open"),
            ("shell", "std::process::Command::new"),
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
                            let code =
                                format!("fn f(Query(p): Query<P>, x: {owner}) {{ {code}; }}");
                            let file = ("src/lib.rs".to_owned(), zeroday_rust::read(code.clone()));
                            let project = Project::new(vec![file], Vec::new());
                            let found = find_routes(&project, &taint, false).routes.len();
                            assert_eq!(found, 1, "{code}");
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
