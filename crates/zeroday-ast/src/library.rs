//! What the functions and methods of often used libraries give: channels, `tempfile`,
//! `serde_json`, `reqwest`, `sqlx` and other databases.
//!
//! This only knows common ones. For the rest the answer is `None`.

use crate::std_types::{future, option};
use crate::ty::{TUPLE, Type};

mod databases;

pub use databases::{behind_alias, from_prelude};

const JSON_ERROR: &str = "serde_json::Error";
const REQWEST_ERROR: &str = "reqwest::Error";
const SQLX_ERROR: &str = "sqlx::Error";
const IO_ERROR: &str = crate::std_io::ERROR;

/// The queries of sqlx that already know the type of a row.
const QUERIES: &[&str] = &["Map", "Query", "QueryAs", "QueryScalar"];

const POOLS: &[&str] = &["AnyPool", "MySqlPool", "PgPool", "Pool", "SqlitePool"];

fn or(value: Type, error: &str) -> Type {
    Type::new("Result", vec![value, Type::plain(error)])
}

fn unit() -> Type {
    Type::new(TUPLE, Vec::new())
}

fn bytes() -> Type {
    Type::new("Vec", vec![Type::plain("u8")])
}

/// The name in the library itself. Others have all of `tokio` too, as in `rocket::tokio::sync`.
fn own_name(name: &str) -> &str {
    let inner = name.find("::tokio::");
    inner.map_or(name, |start| &name[start + 2..])
}

/// What a function of a library gives. `given` are the types that somebody wrote for it, as in
/// `from_str::<User>(text)`, and `first` is the type of its first argument.
pub fn of_function(name: &str, given: &[Type], first: impl Fn() -> Option<Type>) -> Option<Type> {
    let name = own_name(name);
    let (module, function) = name.rsplit_once("::")?;
    let wanted = |at: usize| given.get(at).cloned().unwrap_or_else(Type::unknown);
    if let Some((sender, receiver)) = channel(module, function) {
        // Only this one gets its first value here. The others get a number, or nothing.
        let item = match module {
            "tokio::sync::watch" if given.is_empty() => first().unwrap_or_else(Type::unknown),
            _ => wanted(0),
        };
        let end = |last: &str| Type::new(format!("{module}::{last}"), vec![item.clone()]);
        return Some(Type::new(TUPLE, vec![end(sender), end(receiver)]));
    }
    let ty = match module {
        "tempfile" => {
            let made = match function {
                "tempdir" | "tempdir_in" => "tempfile::TempDir",
                "tempfile" | "tempfile_in" => "std::fs::File",
                _ => return None,
            };
            or(Type::plain(made), IO_ERROR)
        }
        "serde_json" => {
            let made = match function {
                "from_reader" | "from_slice" | "from_str" | "from_value" => {
                    // The ones before it are for the text and the reader.
                    given.last().cloned().unwrap_or_else(Type::unknown)
                }
                "to_string" | "to_string_pretty" => Type::plain("String"),
                "to_value" => Type::plain("serde_json::Value"),
                "to_vec" | "to_vec_pretty" => bytes(),
                "to_writer" | "to_writer_pretty" => unit(),
                _ => return None,
            };
            or(made, JSON_ERROR)
        }
        "reqwest::Client" | "reqwest::blocking::Client" if function == "builder" => {
            Type::plain(&format!("{module}Builder"))
        }
        "reqwest" if function == "get" => {
            future(or(Type::plain("reqwest::Response"), REQWEST_ERROR))
        }
        "reqwest::blocking" if function == "get" => {
            or(Type::plain("reqwest::blocking::Response"), REQWEST_ERROR)
        }
        "sqlx" => match function {
            "query" | "query_with" => Type::plain("sqlx::query::Query"),
            "query_as" | "query_as_with" => Type::new("sqlx::query::QueryAs", vec![wanted(1)]),
            "query_scalar" | "query_scalar_with" => {
                Type::new("sqlx::query::QueryScalar", vec![wanted(1)])
            }
            _ => return None,
        },
        _ => return databases::of_function(module, function),
    };
    Some(ty)
}

/// The names of both ends of a channel that a function makes.
fn channel(module: &str, function: &str) -> Option<(&'static str, &'static str)> {
    match (module, function) {
        ("std::sync::mpsc", "sync_channel") => Some(("SyncSender", "Receiver")),
        ("tokio::sync::mpsc", "unbounded_channel") => {
            Some(("UnboundedSender", "UnboundedReceiver"))
        }
        ("futures::channel::mpsc" | "futures_channel::mpsc", "unbounded") => {
            Some(("UnboundedSender", "UnboundedReceiver"))
        }
        (
            "futures::channel::mpsc"
            | "futures::channel::oneshot"
            | "futures_channel::mpsc"
            | "futures_channel::oneshot"
            | "std::sync::mpsc"
            | "tokio::sync::broadcast"
            | "tokio::sync::mpsc"
            | "tokio::sync::oneshot"
            | "tokio::sync::watch",
            "channel",
        )
        | ("async_channel" | "crossbeam_channel" | "flume", "bounded" | "unbounded") => {
            Some(("Sender", "Receiver"))
        }
        _ => None,
    }
}

/// What the macro `query_as!(User, "..")` of sqlx and such give, with the type that is in it.
pub fn of_macro(name: &str, row: impl Fn() -> Option<Type>) -> Option<Type> {
    let row = match name {
        "sqlx::query_as" | "sqlx::query_file_as" => row(),
        "sqlx::query" | "sqlx::query_file" | "sqlx::query_file_scalar" | "sqlx::query_scalar" => {
            None
        }
        _ => return None,
    };
    let row = row.unwrap_or_else(Type::unknown);
    Some(Type::new("sqlx::query::Map", vec![row]))
}

/// What a method of a type of one of these libraries gives. `given` is the type that somebody
/// wrote for it, as in `response.json::<User>()`.
pub fn of_method(owner: &Type, method: &str, given: impl Fn() -> Option<Type>) -> Option<Type> {
    if let Some(ty) = databases::of_method(owner, method, &given) {
        return Some(ty);
    }
    let (module, last) = owner.name.rsplit_once("::")?;
    match module {
        "tempfile" => of_tempfile(owner, last, method),
        "reqwest" | "reqwest::blocking" => {
            let ty = of_reqwest(owner, module, last, method, given)?;
            let is_waiting = matches!(
                (last, method),
                ("Client", "execute")
                    | ("RequestBuilder", "send")
                    | (
                        "Response",
                        "bytes" | "chunk" | "json" | "text" | "text_with_charset"
                    )
            );
            Some(match is_waiting && module == "reqwest" {
                true => future(ty),
                false => ty,
            })
        }
        "sqlx::query" if QUERIES.contains(&last) => of_query(owner, last, method),
        _ if module == "sqlx" || module.starts_with("sqlx::") => {
            let given = match (last, method) {
                (_, "begin") if POOLS.contains(&last) || last == "Transaction" => {
                    Type::plain("sqlx::Transaction")
                }
                (_, "acquire") if POOLS.contains(&last) => {
                    Type::plain("sqlx::pool::PoolConnection")
                }
                ("Transaction", "commit" | "rollback") => unit(),
                _ => return None,
            };
            Some(future(or(given, SQLX_ERROR)))
        }
        _ => None,
    }
}

fn of_tempfile(owner: &Type, last: &str, method: &str) -> Option<Type> {
    let path = || Type::plain("std::path::Path").lent();
    let given = match (last, method) {
        ("Builder", "tempdir" | "tempdir_in") => Type::plain("tempfile::TempDir"),
        ("Builder", "tempfile" | "tempfile_in") => Type::plain("tempfile::NamedTempFile"),
        ("Builder", "append" | "permissions" | "prefix" | "rand_bytes" | "suffix") => {
            return Some(owner.clone());
        }
        ("NamedTempFile" | "TempDir", "path") => return Some(path()),
        ("NamedTempFile", "as_file" | "as_file_mut") => {
            return Some(Type::plain("std::fs::File").lent());
        }
        ("NamedTempFile", "reopen") => Type::plain("std::fs::File"),
        ("TempDir", "close") => unit(),
        _ => return None,
    };
    Some(or(given, IO_ERROR))
}

/// The same for `reqwest` with and without `blocking`, before it is known if somebody has to
/// wait for it.
fn of_reqwest(
    owner: &Type,
    module: &str,
    last: &str,
    method: &str,
    given: impl Fn() -> Option<Type>,
) -> Option<Type> {
    let named = |last: &str| Type::plain(&format!("{module}::{last}"));
    let ty = match (last, method) {
        ("Client", "delete" | "get" | "head" | "patch" | "post" | "put" | "request") => {
            return Some(named("RequestBuilder"));
        }
        ("ClientBuilder", "build") => named("Client"),
        ("ClientBuilder", _) => return Some(owner.clone().owned()),
        ("Client", "execute") | ("RequestBuilder", "send") => named("Response"),
        ("RequestBuilder", "build") => named("Request"),
        ("RequestBuilder", "try_clone") => return Some(option(owner.clone().owned())),
        (
            "RequestBuilder",
            "basic_auth" | "bearer_auth" | "body" | "form" | "header" | "headers" | "json"
            | "multipart" | "query" | "timeout" | "version",
        ) => return Some(owner.clone().owned()),
        ("Response", "status") => return Some(Type::plain("reqwest::StatusCode")),
        ("Response", "headers") => return Some(Type::plain("reqwest::header::HeaderMap").lent()),
        ("Response", "url") => return Some(Type::plain("reqwest::Url").lent()),
        ("Response", "content_length") => return Some(option(Type::plain("u64"))),
        ("Response", "bytes") => Type::plain("bytes::Bytes"),
        ("Response", "chunk") => option(Type::plain("bytes::Bytes")),
        ("Response", "error_for_status") => owner.clone().owned(),
        ("Response", "error_for_status_ref") => owner.clone().owned().lent(),
        ("Response", "json") => given().unwrap_or_else(Type::unknown),
        ("Response", "text" | "text_with_charset") => Type::plain("String"),
        _ => return None,
    };
    Some(or(ty, REQWEST_ERROR))
}

fn of_query(owner: &Type, last: &str, method: &str) -> Option<Type> {
    // For a plain `query` the row depends on the database.
    let row = || owner.args.first().cloned().unwrap_or_else(Type::unknown);
    let given = match method {
        "bind" | "persistent" if last != "Map" => return Some(owner.clone().owned()),
        "execute" if last != "QueryAs" && last != "QueryScalar" => Type::unknown(),
        "fetch_all" => Type::new("Vec", vec![row()]),
        "fetch_one" => row(),
        "fetch_optional" => option(row()),
        _ => return None,
    };
    Some(future(or(given, SQLX_ERROR)))
}
