//! What we know about well known libraries.
//!
//! The sinks were compared with the Rust models of [CodeQL][1], which are free
//! to use under the MIT licence.
//!
//! [1]: https://github.com/github/codeql/tree/main/rust/ql/lib/codeql/rust/frameworks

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
        | "find_position"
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
        "map" | "and_then" | "then" | "then_some" | "flat_map" | "filter_map" | "map_while"
        | "map_or_else" | "scan" | "fold" | "try_fold" | "spawn" | "spawn_blocking" | "from_fn"
        | "call_once" => Effect::Closure,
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
    },
    Sinks {
        kind: "sql",
        owners: &["sqlx::QueryBuilder"],
        names: &["new", "push", "with_arguments"],
        args: &[0],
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
    },
    Sinks {
        kind: "sql",
        owners: &["diesel", "diesel::dsl", "diesel_async"],
        names: &["sql", "sql_query"],
        args: &[0],
    },
    Sinks {
        kind: "sql",
        owners: &["sea_orm::Statement"],
        names: &["from_sql_and_values", "from_string"],
        args: &[1],
    },
    Sinks {
        kind: "sql",
        owners: &[
            "sea_orm::DatabaseConnection",
            "sea_orm::DatabaseTransaction",
        ],
        names: &["execute_unprepared"],
        args: &[0],
    },
    Sinks {
        kind: "path",
        owners: &["async_std::fs", "fs_err", "std::fs", "tokio::fs"],
        names: &[
            "create_dir",
            "create_dir_all",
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
    },
    Sinks {
        kind: "path",
        owners: &["actix_files::NamedFile", "rocket::fs::NamedFile"],
        names: &["open", "open_async"],
        args: &[0],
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
    },
];

/// Types where every method gives the same value back, so that
/// `Command::new("ls").arg("-l")` is still a `Command`.
pub const BUILDERS: &[&str] = &["Command", "DirBuilder", "OpenOptions", "QueryBuilder"];

/// Web frameworks, by the first part of their names.
const FRAMEWORKS: &[&str] = &[
    "actix_multipart",
    "actix_web",
    "actix_web_lab",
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
    "Path",
    "Payload",
    "Protobuf",
    "Query",
    "RawForm",
    "RawPathParams",
    "RawQuery",
    "Request",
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
    REQUESTS.contains(&name) && framework.is_none_or(|first| FRAMEWORKS.contains(&first))
}

/// Whether the last name of an input's type says that its data is from the server
/// itself, whatever is in it.
pub fn is_from_the_server(name: &str) -> bool {
    matches!(name, "State" | "Extension" | "Data")
}

/// Types that cannot hold any text somebody wants.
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

/// Whether a type cannot hold any text, by its last name. The second one says
/// if that depends on the first type in its brackets.
pub fn is_harmless(name: &str) -> (bool, bool) {
    let is_number = HARMLESS.contains(&name) || name.starts_with("NonZero");
    (is_number, HOLDERS.contains(&name))
}
