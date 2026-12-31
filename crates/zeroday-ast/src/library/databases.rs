//! What the usual functions and methods of `rusqlite`, `tokio_postgres` and `diesel` give, mostly
//! to know their errors.
//!
//! In `diesel`, only a query that starts with a function has a type here, such as
//! `diesel::insert_into(users)`. A table is made by a macro, so nobody knows what `users` is.

use super::{or, unit};
use crate::std_types::{ITERATOR, future, option};
use crate::ty::{TUPLE, Type};

const RUSQLITE: &str = "rusqlite::Error";
const POSTGRES: &str = "tokio_postgres::Error";
const DIESEL: &str = "diesel::result::Error";

/// The usual name of the result that `use diesel::prelude::*` brings.
pub fn from_prelude(name: &str) -> Option<String> {
    (name == "diesel::prelude::QueryResult").then(|| "diesel::QueryResult".to_owned())
}

/// The `Result<User, rusqlite::Error>` that `rusqlite::Result<User>` stands for. In
/// `rusqlite::Result<User, Bad>`, somebody chose the error.
pub fn behind_alias(name: &str, args: &[Type]) -> Option<Type> {
    let error = match name {
        "diesel::QueryResult" | "diesel::prelude::QueryResult" | "diesel::result::QueryResult" => {
            DIESEL
        }
        "rusqlite::Result" => RUSQLITE,
        _ => return None,
    };
    let (value, chosen) = args.split_first()?;
    let error = chosen
        .first()
        .cloned()
        .unwrap_or_else(|| Type::plain(error));
    let ty = Type::new("Result", vec![value.clone(), error]);
    Some(ty.also_called(name.to_owned()))
}

pub fn of_function(module: &str, function: &str) -> Option<Type> {
    match module {
        "rusqlite::Connection" if function.starts_with("open") => {
            Some(or(Type::plain(module), RUSQLITE))
        }
        "tokio_postgres" if function == "connect" => Some(connected()),
        "diesel" => {
            let query = match function {
                "delete" => "DeleteStatement",
                "insert_into" | "insert_or_ignore_into" | "replace_into" => {
                    "IncompleteInsertStatement"
                }
                "select" => "SelectStatement",
                "sql_query" => "SqlQuery",
                "update" => "UpdateStatement",
                _ => return None,
            };
            Some(query_of_diesel(query))
        }
        _ => None,
    }
}

/// `given` is the type that somebody wrote for the method, as in `query.load::<User>(db)`.
pub fn of_method(owner: &Type, method: &str, given: &impl Fn() -> Option<Type>) -> Option<Type> {
    let Some((library, _)) = owner.name.split_once("::") else {
        return optional(owner, method);
    };
    let last = owner.name.rsplit("::").next()?;
    match library {
        "diesel" if owner.name.starts_with("diesel::query_builder::") => {
            of_diesel(owner, last, method, given)
        }
        "rusqlite" => of_rusqlite(last, method).map(|given| or(given, RUSQLITE)),
        "tokio_postgres" => of_postgres(last, method),
        _ => None,
    }
}

/// Both `rusqlite` and `diesel` can turn "nothing found" into a `None`.
fn optional(owner: &Type, method: &str) -> Option<Type> {
    let [value, error] = &owner.args[..] else {
        return None;
    };
    let is_it = method == "optional" && matches!(error.name.as_str(), DIESEL | RUSQLITE);
    is_it.then(|| or(option(value.clone()), &error.name))
}

/// What is in the `Ok`. All of these can fail.
fn of_rusqlite(last: &str, method: &str) -> Option<Type> {
    let named = |last: &str| Some(Type::plain(&format!("rusqlite::{last}")));
    match (last, method) {
        // The other two can do all that a connection can.
        ("Connection" | "Savepoint" | "Transaction", _) => match method {
            "execute" => Some(Type::plain("usize")),
            "busy_timeout" | "execute_batch" | "pragma_update" => Some(unit()),
            "pragma_query_value" | "query_row" => Some(Type::unknown()),
            "prepare" => named("Statement"),
            "prepare_cached" => named("CachedStatement"),
            "savepoint" => named("Savepoint"),
            "transaction" | "transaction_with_behavior" | "unchecked_transaction" => {
                named("Transaction")
            }
            "commit" | "finish" | "rollback" if last != "Connection" => Some(unit()),
            _ => None,
        },
        ("CachedStatement" | "Statement", _) => match method {
            "execute" => Some(Type::plain("usize")),
            "exists" => Some(Type::plain("bool")),
            "insert" => Some(Type::plain("i64")),
            "query" => named("Rows"),
            "query_map" => Some(Type::new(ITERATOR, vec![or(Type::unknown(), RUSQLITE)])),
            "query_row" => Some(Type::unknown()),
            _ => None,
        },
        // Many write `row.get::<_, String>(0)`, and only the second type is the one of the value.
        ("Row", "get") => Some(Type::unknown()),
        ("Rows", "next") => Some(option(Type::plain("rusqlite::Row").lent())),
        _ => None,
    }
}

fn of_postgres(last: &str, method: &str) -> Option<Type> {
    let named = |last: &str| Type::plain(&format!("tokio_postgres::{last}"));
    let given = match (last, method) {
        ("Config", "connect") => return Some(connected()),
        ("Row", "try_get") => return Some(or(Type::unknown(), POSTGRES)),
        ("Transaction", "commit" | "rollback") => unit(),
        ("Transaction", "savepoint") => named("Transaction"),
        ("Client" | "Transaction", _) => match method {
            "batch_execute" => unit(),
            "execute" | "execute_raw" | "execute_typed" => Type::plain("u64"),
            "prepare" | "prepare_typed" => named("Statement"),
            "query" | "query_typed" => Type::new("Vec", vec![named("Row")]),
            "query_one" => named("Row"),
            "query_opt" => option(named("Row")),
            "query_raw" => named("RowStream"),
            "simple_query" => Type::new("Vec", vec![named("SimpleQueryMessage")]),
            "transaction" => named("Transaction"),
            _ => return None,
        },
        _ => return None,
    };
    Some(future(or(given, POSTGRES)))
}

/// The connection does its work apart from the client, so there are two.
fn connected() -> Type {
    let both = ["Client", "Connection"].map(|last| Type::plain(&format!("tokio_postgres::{last}")));
    future(or(Type::new(TUPLE, both.to_vec()), POSTGRES))
}

fn query_of_diesel(name: &str) -> Type {
    Type::plain(&format!("diesel::query_builder::{name}"))
}

/// With `diesel_async` the same methods give a future. That is no problem, since nobody can wait
/// for a `Result`.
fn of_diesel(
    owner: &Type,
    last: &str,
    method: &str,
    given: &impl Fn() -> Option<Type>,
) -> Option<Type> {
    let row = || given().unwrap_or_else(Type::unknown);
    let given = match method {
        "execute" => Type::plain("usize"),
        "first" | "get_result" => row(),
        "get_results" | "load" => Type::new("Vec", vec![row()]),
        "default_values" | "values" if last == "IncompleteInsertStatement" => {
            return Some(query_of_diesel("InsertStatement"));
        }
        "bind"
        | "filter"
        | "limit"
        | "on_conflict_do_nothing"
        | "order"
        | "order_by"
        | "returning"
        | "set"
        | "sql" => {
            return Some(owner.clone().owned());
        }
        _ => return None,
    };
    Some(or(given, DIESEL))
}
