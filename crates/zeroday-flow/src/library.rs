//! What we know about well known libraries.
//!
//! The sinks were compared with the Rust models of [CodeQL][1], which are free
//! to use under the MIT licence.
//!
//! [1]: https://github.com/github/codeql/tree/main/rust/ql/lib/codeql/rust/frameworks

use std::cell::Cell;

use zeroday_ast::{
    File, Gives, Kind, LIST, NodeId, Place, Project, TUPLE, Type, UNKNOWN_ERROR, is_swap,
};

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
    /// The first and the last one, as in `app.nest("/a", other)`.
    FirstAndLast,
    /// What was in the first one before. The others are in there now.
    Old,
    /// What its closure gives back.
    Closure,
    /// The same, or its second argument, which is the `other` in `x.map_or(other, f)`.
    ClosureOrOther,
}

/// What a method of a map does. The keys have a place of their own in it, because a name that
/// somebody looks up does not end up in what is there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InMap {
    /// `map.insert(key, value)` puts both in there, and gives the old value.
    Puts,
    /// `map.get(key)` and `map.values()` only give values.
    Values,
    /// `map.keys()`
    Keys,
    /// `map.entry(key)`, which also has the key.
    Entry,
    /// `cache.get_or_insert(key, make)` puts both in there if there is none, and gives the value.
    Fills,
    /// `let (key, value) = map.remove("a")?` of a `DashMap`.
    Pair,
    /// `cache.push(key, value)` of an `LruCache`. It puts both in there, and gives an old pair.
    Swaps,
    /// `item.key()` for an `item` of a `DashMap`.
    KeyOfItem,
    /// The same for `item.value()`.
    ValueOfItem,
}

impl InMap {
    /// Whether something new can be in the map after it.
    pub fn puts(self) -> bool {
        matches!(
            self,
            InMap::Puts | InMap::Fills | InMap::Swaps | InMap::Entry
        )
    }
}

/// See [`InMap`]. `ty` is the full name of the map, and `args` is how many arguments the method
/// gets.
fn in_map(ty: &str, method: &str, args: usize) -> Option<InMap> {
    match (method, args) {
        ("remove", 1) if ty == "dashmap::DashMap" => Some(InMap::Pair),
        ("push", 2) => Some(InMap::Swaps),
        ("insert" | "put", 2) => Some(InMap::Puts),
        ("get_or_insert" | "get_or_insert_with" | "get_with" | "try_get_with", 2) => {
            Some(InMap::Fills)
        }
        (
            "get" | "get_mut" | "peek" | "peek_mut" | "pop" | "remove" | "shift_remove"
            | "swap_remove",
            1,
        )
        | ("into_values" | "values" | "values_mut", 0) => Some(InMap::Values),
        ("into_keys" | "keys", 0) => Some(InMap::Keys),
        ("entry", 1) => Some(InMap::Entry),
        _ => None,
    }
}

/// The same for a method of some code, if that surely is a map. Also gives the full name of the map.
pub fn in_map_at(
    project: &Project,
    map: Place,
    method: &str,
    args: usize,
) -> Option<(InMap, String)> {
    // Most methods are none of a map, and it takes time to find a type.
    in_map("", method, args)?;
    let ty = project.type_of(map)?;
    let mut types = ty.with_target();
    let map = types.find(|ty| is_a_map(ty) && !project.is_own(&ty.name))?;
    Some((in_map(&map.name, method, args)?, map.name.clone()))
}

/// Whether a method runs a function of the project with another name, and gives it all it has. So
/// `row.into()` runs a `from`. `zeroday-ast` finds the functions.
pub fn turns_into_another(method: &str) -> bool {
    matches!(method, "into" | "parse" | "try_into")
}

/// See [`InMap::KeyOfItem`]. Nobody writes the type of such an item, and it does no harm for
/// anything else.
pub fn of_an_item(method: &str, args: usize) -> Option<InMap> {
    match (method, args) {
        ("key", 0) => Some(InMap::KeyOfItem),
        ("value" | "value_mut", 0) => Some(InMap::ValueOfItem),
        _ => None,
    }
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

/// The same for one that also gives the rest of its input, as in `Ok((rest, header))`. That is the
/// one of `nom`.
pub fn is_a_result_with_the_rest(ty: &str) -> bool {
    ty.rsplit("::").next() == Some("IResult")
}

/// Whether a type of a library is a map. They all have the same methods.
pub fn is_a_map(ty: &Type) -> bool {
    let last = ty.name.rsplit("::").next().unwrap_or(&ty.name);
    let ends = [
        "BTreeMap", "DashMap", "HashMap", "IndexMap", "LruCache", "OrdMap",
    ];
    // A `Cache<User>` can also be for only one user.
    ends.iter().any(|end| last.ends_with(end))
        || last == "Cache" && ty.args.len() > 1
        || ty.name == "serde_json::Map"
}

/// Whether what a map gives for a key also has that key, as in `map.get("a")?.key()`.
pub fn also_gives_the_key(ty: &str) -> bool {
    ty == "dashmap::DashMap"
}

/// The methods that ask for it. See [`also_gives_the_key`].
pub fn asks_for_the_key(method: &str) -> bool {
    matches!(method, "key" | "pair" | "pair_mut")
}

/// Whether a method of an entry only gives the value, as in `map.entry(key).or_default()`.
pub fn only_gives_the_value(method: &str) -> bool {
    matches!(
        method,
        "and_modify" | "or_default" | "or_insert" | "or_insert_with"
    )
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
        // What a database finds is not what you searched for. This one is from `redis`.
        "query_async" => Effect::Clean,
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
        | "rposition"
        | "partition_point"
        | "binary_search"
        | "binary_search_by"
        | "binary_search_by_key"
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
        name if reads_rows(name) => Effect::Closure,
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
        "bind" | "bind_name" | "bind_names" | "bind_nums" | "binds" | "context" | "downgrade"
        | "with_context" | "wrap_err" | "wrap_err_with" | "map_err" | "expect" | "ok_or"
        | "ok_or_else" | "inspect" | "inspect_err" | "filter" | "find" | "skip" | "take"
        | "skip_while" | "take_while" | "step_by" | "nth" | "get" | "get_full"
        | "get_key_value" | "get_mut" | "split_at" | "truncate" | "remove" | "remove_entry"
        | "shift_remove" | "swap_remove" | "split" | "rsplit" | "splitn" | "rsplitn"
        | "split_once" | "rsplit_once" | "strip_prefix" | "strip_suffix" | "trim_matches"
        | "trim_start_matches" | "trim_end_matches" | "sort_by" | "sort_by_key" | "retain"
        | "max_by_key" | "min_by_key" | "chunks" | "windows" | "with_capacity" => Effect::First,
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
        | "front"
        | "front_mut"
        | "back"
        | "back_mut"
        | "split_first"
        | "split_last"
        | "first_key_value"
        | "last_key_value"
        | "pop_first"
        | "pop_last"
        | "into_sorted_vec"
        | "range"
        | "range_mut"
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
        _ if is_arithmetic(name) || gives_a_number(name) => Effect::Passes,
        _ => return None,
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

/// Whether a function only sets up what is done with each request, by its full name.
pub fn is_middleware(function: &str) -> bool {
    let mut parts = function.rsplit("::");
    let name = parts.next().unwrap_or_default();
    match (parts.next().unwrap_or_default(), name) {
        ("axum", "serve") | ("InterceptedService", "new") | (_, "with_interceptor") => true,
        ("middleware", name) => ["from_extractor", "from_fn", "map_request", "map_response"]
            .iter()
            .any(|start| name.starts_with(start)),
        _ => false,
    }
}

/// Whether a method of a type gives a request to the code that answers it, or a question to a
/// database. The answer is not what the visitor sent.
pub fn answers(ty: &str, method: &str) -> bool {
    match ty.split("::").next() {
        Some("deadpool_postgres" | "postgres" | "tokio_postgres") => matches!(
            method,
            "query" | "query_one" | "query_opt" | "query_typed" | "simple_query"
        ),
        // `find_one_and_update` can give what it has just written.
        Some("mongodb") => {
            let writes = ["_and_replace", "_and_update"];
            method.starts_with("find") && !writes.iter().any(|end| method.contains(end))
                || method == "aggregate"
        }
        _ => ty.ends_with("::Next") && matches!(method, "call" | "run"),
    }
}

/// Whether a method without arguments gives what the server itself keeps, and nothing of the
/// visitor. That is `request.rocket()` in rocket, which leads to `.state::<Pool>()`, and
/// `depot.obtain::<Pool>()` in salvo. `ty` is the type it is called on, if we know it.
pub fn leads_to_state(ty: Option<&str>, method: &str) -> bool {
    let is_depot = || ty.is_some_and(|ty| ty.rsplit("::").next() == Some("Depot"));
    method == "rocket" || matches!(method, "obtain" | "obtain_mut") && is_depot()
}

/// Whether a method without inputs gives something that the server has, by the type in its `<>`,
/// as in `depot.obtain::<App>()` and `request.extensions().get::<App>()`.
pub fn gives_by_type(method: &str) -> bool {
    matches!(
        method,
        "app_data"
            | "data"
            | "data_opt"
            | "data_unchecked"
            | "get"
            | "get_mut"
            | "obtain"
            | "obtain_mut"
            | "state"
            | "try_state"
    )
}

/// Whether a method gives a number, by its name, as `value.as_u64()` does for JSON, and
/// `count.to_usize()` with `num_traits`.
pub fn gives_a_number(method: &str) -> bool {
    let ty = ["as_", "to_"]
        .iter()
        .find_map(|way| method.strip_prefix(way));
    ty.is_some_and(|ty| cannot_hold_text(ty) && ty.starts_with(|c: char| c.is_ascii_lowercase()))
}

/// Whether a method turns a value into the answer of a web server.
pub fn makes_an_answer(method: &str) -> bool {
    matches!(
        method,
        "into_response" | "into_response_parts" | "respond_to"
    )
}

/// Whether we only know a name from servers and a few libraries. Your own method can well have
/// the same one.
pub fn is_a_name_of_servers(method: &str) -> bool {
    matches!(
        method,
        "call"
            | "into_temp_path"
            | "make_service_fn"
            | "oneshot"
            | "serve_connection"
            | "serve_connection_with_upgrades"
            | "service_fn"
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

/// Whether a function keeps its last argument, and gives back what was there before. That is
/// so for `map.insert(key, new)`, and for `replace(&mut old, new)` but not for
/// `text.replace(from, to)`. `count` is how many arguments there are, with the `map`.
pub fn gives_the_old_one(name: &str, count: usize) -> bool {
    matches!((name, count), ("replace", 2) | ("insert", 3))
}

/// For methods such as `enumerate`, which put things next to each other. Gives the place of
/// each argument in the result, and how many places there are.
pub fn puts_side_by_side(method: &str, args: usize) -> Option<(&'static [usize], usize)> {
    match (method, args) {
        // The other one is a number.
        ("char_indices" | "enumerate", 1) => Some((&[1], 2)),
        ("zip", 2) => Some((&[0, 1], 2)),
        _ => None,
    }
}

/// Macros that wait for all arguments and give a tuple with what each gave.
pub fn joins(macro_name: &str) -> bool {
    matches!(macro_name, "join" | "try_join")
}

/// The same for functions, by their full names.
pub fn joins_futures(function: &str) -> bool {
    let is_it = |name| matches!(name, "join" | "join3" | "join4" | "join5");
    of_futures(function).is_some_and(|(module, name)| {
        module == "future" && is_it(name.strip_prefix("try_").unwrap_or(name))
    })
}

/// The module and name of a function of the `futures` crates, such as `future` and `join_all`.
fn of_futures(function: &str) -> Option<(&str, &str)> {
    let (package, path) = function.split_once("::")?;
    let is_it = matches!(package, "futures" | "futures_util" | "futures_lite");
    path.rsplit_once("::").filter(|_| is_it)
}

/// Whether a function moves whole values, by its full name. All fields stay the same.
pub fn moves_a_value(function: &str) -> bool {
    if function == "tokio_stream::iter" {
        return true;
    }
    if let Some((module, name)) = of_futures(function) {
        return match module {
            "future" => matches!(name, "join_all" | "ready" | "try_join_all"),
            "stream" => matches!(name, "iter" | "once"),
            _ => {
                let is_list = |ty: &str| matches!(ty, "FuturesOrdered" | "FuturesUnordered");
                name == "from_iter" && module.rsplit("::").next().is_some_and(is_list)
            }
        };
    }
    if let Some((ty, name)) = function.rsplit_once("::")
        && ty.strip_prefix("arc_swap::").is_some_and(is_swap)
    {
        return matches!(name, "from" | "from_pointee" | "new");
    }
    let name = function.strip_prefix("std::");
    let name = name.or_else(|| function.strip_prefix("core::"));
    let name = name.or_else(|| function.strip_prefix("alloc::"));
    // An example can leave out its imports.
    let (owner, name) = name
        .unwrap_or(function)
        .rsplit_once("::")
        .unwrap_or_default();
    match owner {
        "Box" | "boxed::Box" => matches!(name, "from_raw" | "into_inner" | "into_raw" | "leak"),
        "borrow::Cow" => matches!(name, "Borrowed" | "Owned"),
        "LazyCell" | "LazyLock" | "cell::Cell" | "cell::LazyCell" | "cell::OnceCell"
        | "sync::LazyLock" | "sync::OnceLock" => matches!(name, "force" | "from" | "new"),
        "iter" => name == "once",
        "mem" => matches!(name, "replace" | "swap" | "take"),
        "Arc" | "Rc" | "rc::Rc" | "sync::Arc" => {
            const GET_IT: &[&str] = &[
                "get_mut",
                "into_inner",
                "make_mut",
                "try_unwrap",
                "unwrap_or_clone",
            ];
            is_same_place(name) || GET_IT.contains(&name)
        }
        _ => false,
    }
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

/// Whether a method finds something by its key, and does not give back the key.
pub fn looks_up(method: &str) -> bool {
    matches!(
        method,
        "get"
            | "get_full"
            | "get_key_value"
            | "get_mut"
            | "remove"
            | "remove_entry"
            | "shift_remove"
    )
}

/// Whether a method is not the one of the standard library, because of what it
/// gets. There `count` gets nothing and `filter` gets a closure, so
/// `query.count("id").filter(name)` has other ones.
pub fn is_another(method: &str, file: &File, args: &[NodeId]) -> bool {
    match method {
        "count" | "is_empty" | "len" | "sort" => !args.is_empty(),
        "all" | "any" | "exists" | "filter" | "find" | "is_match" | "partition_point"
        | "position" | "rposition" | "sort_by" | "sort_by_key" => {
            args.iter().any(|&arg| is_data(file, arg))
        }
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

/// Modules with the functions of `std::fs`.
const FILES: &[&str] = &[
    "async_fs",
    "async_std::fs",
    "fs_err",
    "fs_err::tokio",
    "smol::fs",
    "std::fs",
    "tokio::fs",
];

/// Whether a function gets a path and gives back something else, such as `std::fs::read`.
pub fn only_uses_a_path(function: &str) -> bool {
    let (owner, name) = function.rsplit_once("::").unwrap_or_default();
    let (package, ty) = owner.rsplit_once("::").unwrap_or_default();
    let is_files = |owner: &str| FILES.contains(&owner);
    match ty {
        "File" => is_files(package),
        // `read_dir` gives longer paths.
        _ => is_files(owner) && !matches!(name, "canonicalize" | "read_dir" | "read_link"),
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
    "OwnedMutexGuard",
    "OwnedRwLockReadGuard",
    "OwnedRwLockWriteGuard",
    "PathBuf",
    "Ref",
    "RefCell",
    "RefMut",
    "RwLock",
    "RwLockReadGuard",
    "RwLockWriteGuard",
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
            | LIST
    )
}

/// Whether a type is known to hold values of other types, by its last name.
pub fn holds_others(ty: &str) -> bool {
    CONTAINERS.contains(&ty) || HOLDERS.contains(&ty) || is_shared(ty) || is_from_the_server(ty)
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
pub fn only_describes(method: &str) -> bool {
    matches!(method, "capacity" | "count" | "len" | "size_hint")
        || method.starts_with("is_")
        || method.starts_with("has_")
}

/// Whether a method tells if a character is a letter or a digit.
pub fn is_a_kind_of_letter(method: &str) -> bool {
    matches!(
        method,
        "is_alphabetic"
            | "is_alphanumeric"
            | "is_ascii_alphabetic"
            | "is_ascii_alphanumeric"
            | "is_ascii_digit"
            | "is_ascii_hexdigit"
            | "is_ascii_lowercase"
            | "is_ascii_uppercase"
            | "is_digit"
            | "is_lowercase"
            | "is_numeric"
            | "is_uppercase"
    )
}

/// Whether a method gives all characters of a text, as `chars` does.
pub fn gives_all_letters(method: &str) -> bool {
    matches!(
        method,
        "as_bytes"
            | "as_ref"
            | "as_str"
            | "borrow"
            | "bytes"
            | "char_indices"
            | "chars"
            | "cloned"
            | "copied"
            | "enumerate"
            | "into_bytes"
            | "into_iter"
            | "iter"
            | "rev"
    )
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

/// Types with data that a method such as `map.insert(name)` changes without `mut`. A `Mutex` is
/// none of them, because its data only changes after a `lock()`.
pub fn holds_and_shares(name: &str) -> bool {
    let is_known = matches!(
        name,
        "ArrayQueue"
            | "Cache"
            | "Cell"
            | "DashMap"
            | "DashSet"
            | "OnceCell"
            | "OnceLock"
            | "RefCell"
            | "SegQueue"
    );
    is_known || is_swap(name)
}

/// Methods of the types in [`holds_and_shares`] that put their input into it. For those that give
/// a part of it, such as `entry` and `borrow_mut`, see [`gives_a_part`].
pub fn puts_into_a_shared_one(method: &str) -> bool {
    matches!(
        method,
        "alter"
            | "alter_all"
            | "compare_and_swap"
            | "extend"
            | "force_push"
            | "get_or_init"
            | "get_or_try_init"
            | "insert"
            | "push"
            | "rcu"
            | "replace"
            | "replace_with"
            | "set"
            | "store"
            | "swap"
            | "try_insert"
    )
}

/// Types and functions for something that changes without `mut`. That is [`holds_and_shares`] and
/// everything that needs a `lock()` or is a channel.
pub fn is_shared(name: &str) -> bool {
    holds_and_shares(name)
        || matches!(
            name,
            "Mutex"
                | "RwLock"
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

/// Whether a method of `rusqlite` gives each row of a table to its closure. What you search
/// for, as in `query_row(sql, [name], |row| row.get(0))`, is not in the row.
pub fn reads_rows(method: &str) -> bool {
    matches!(
        method,
        "query_and_then" | "query_map" | "query_row" | "query_row_and_then"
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
            | "scope"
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

/// Whether a method runs the function that it gets right there, as in `list.map(show)`.
/// `list.push(show)` keeps it for somebody else.
pub fn runs_it_here(method: &str) -> bool {
    let effect = function(method);
    matches!(
        effect,
        Some(Effect::First | Effect::Closure | Effect::ClosureOrOther)
    ) || matches!(method, "all" | "any" | "for_each" | "position")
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

/// Methods that give another way to the same data, if it can change without
/// `mut`.
pub fn is_same_place(method: &str) -> bool {
    matches!(method, "clone" | "downgrade" | "subscribe" | "upgrade")
}

/// Methods that give a copy, if there is no pointer such as an `Arc` in it.
pub fn copies(method: &str) -> bool {
    matches!(
        method,
        "clone" | "cloned" | "to_owned" | "to_string" | "to_vec"
    )
}

/// Methods that give a part of what they are called on, and not a copy. After
/// `let mut first = list.get_mut(0)`, writing to `first` changes `list`.
pub fn gives_a_part(method: &str) -> bool {
    opens(method)
        || method.ends_with("_mut")
        || method.starts_with("as_mut_")
        || matches!(
            method,
            "by_ref" | "drain" | "entry" | "into_iter" | "or_default" | "try_entry"
        )
        || method.starts_with("or_insert")
        || method.starts_with("get_or_insert")
}

/// Those of them that give all of it, such as `text.as_mut()`.
pub fn gives_all(method: &str) -> bool {
    opens(method)
        || method.starts_with("as_mut_")
        || matches!(method, "as_mut" | "by_ref" | "deref_mut")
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
            | "as_mut_slice"
            | "as_ref"
            | "as_slice"
            | "blocking_lock"
            | "blocking_read"
            | "blocking_write"
            | "borrow"
            | "borrow_and_update"
            | "borrow_mut"
            | "buffer_unordered"
            | "buffered"
            | "by_ref"
            | "chain"
            | "clone"
            | "cloned"
            | "collect"
            | "context"
            | "copied"
            | "downgrade"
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
            | "for_each_concurrent"
            | "fuse"
            | "get_or_init"
            | "get_or_insert"
            | "get_or_insert_with"
            | "get_or_try_init"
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
            | "max"
            | "min"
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
            | "rfind"
            | "select_next_some"
            | "skip"
            | "skip_while"
            | "step_by"
            | "take"
            | "take_while"
            | "then"
            | "to_mut"
            | "to_owned"
            | "to_vec"
            | "try_buffer_unordered"
            | "try_buffered"
            | "try_lock"
            | "unwrap"
            | "unwrap_or"
            | "unwrap_or_default"
            | "unwrap_or_else"
            | "upgrade"
            | "with_context"
            | "wrap_err"
            | "wrap_err_with"
            | "write"
            | "write_owned"
    )
}

/// Methods that give an item of a list as it is. That of a map is only a part of what it holds.
pub fn gives_an_item(method: &str) -> bool {
    matches!(
        method,
        "back"
            | "back_mut"
            | "front"
            | "front_mut"
            | "get"
            | "get_mut"
            | "get_ref"
            | "get_unchecked_mut"
            | "remove"
            | "swap_remove"
            | "swap_remove_back"
    )
}

/// For a method or the number of a field, says which types of a library give the value in them with
/// it, by their last name. The value is still as it was.
fn ways_inside(way: &str) -> Option<fn(&str) -> bool> {
    let has_it: fn(&str) -> bool = match way {
        "0" => |ty| {
            EXTRACTORS.contains(&ty)
                || is_from_the_server(ty)
                || matches!(ty, "Reverse" | "Saturating" | "Wrapping")
        },
        "get_ref" => |ty| {
            matches!(
                ty,
                "BufReader" | "BufWriter" | "Cursor" | "Data" | "Request" | "Response"
            )
        },
        "inner" => |ty| ty == "State",
        // The `store` of an `ArcSwap` puts one in there.
        "load" | "load_full" | "rcu" | "store" | "swap" => is_swap,
        "subscribe" => |ty| ty == "Sender",
        // What a `DashMap` lends out.
        "value" | "value_mut" => |ty| matches!(ty, "Ref" | "RefMut"),
        _ => return None,
    };
    Some(has_it)
}

/// Whether `state.0` or `state.inner()` is the `App` in a type such as `State<App>`, by the full
/// name of the type. `way` is the `0` or the `inner`.
pub fn gives_the_inside(ty: &str, way: &str) -> bool {
    let last = ty.rsplit("::").next().unwrap_or(ty);
    ways_inside(way).is_some_and(|has_it| has_it(last))
}

/// The same for any type. It takes time to find one.
pub fn can_give_the_inside(way: &str) -> bool {
    ways_inside(way).is_some()
}

/// Whether a type is a list, where all items have the same fields, by its last name. A `Pin` has
/// only one.
pub fn is_a_list(ty: &str) -> bool {
    let sets = ["BTreeSet", "DashSet", "HashSet", "IndexSet", "OrdSet"];
    matches!(ty, "LinkedList" | "Pin" | "Vec" | "VecDeque")
        || sets.iter().any(|end| ty.ends_with(end))
}

/// Methods with a closure that gets the error of a `Result` first.
pub fn gives_the_error(method: &str) -> bool {
    matches!(
        of_result(method),
        Some(
            OfResult::Both | OfResult::InsteadOfError | OfResult::OtherError | OfResult::SeesError
        )
    )
}

/// What a method does with the data and the error of a `Result`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OfResult {
    /// It only gives the data, as `unwrap` does.
    Data,
    /// It only gives the error, as `unwrap_err` does.
    Error,
    /// A function gets the data, and the error stays, as in `and_then`.
    WithData,
    /// A function makes something else out of the error, as in `unwrap_or_else`.
    InsteadOfError,
    /// A function makes another error out of it, as in `map_err`.
    OtherError,
    /// A function only looks at the error, as in `inspect_err`.
    SeesError,
    /// One function gets the error, and the other one the data, as in `map_or_else`.
    Both,
    /// The argument is the error, or a part of it, as in `ok_or` and `context`.
    AddsError,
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

/// See [`OfResult`]. `None` for all methods that do not tell the two apart.
pub fn of_result(method: &str) -> Option<OfResult> {
    Some(match method {
        "expect" | "flatten_ok" | "is_ok_and" | "map_or" | "ok" | "unwrap" | "unwrap_or"
        | "unwrap_or_default" | "unwrap_unchecked" => OfResult::Data,
        "err" | "expect_err" | "unwrap_err" => OfResult::Error,
        "and_then" | "map" | "map_ok" => OfResult::WithData,
        "or_else" | "unwrap_or_else" => OfResult::InsteadOfError,
        "map_err" => OfResult::OtherError,
        "inspect_err" => OfResult::SeesError,
        "map_or_else" => OfResult::Both,
        "context" | "ok_or" | "ok_or_else" | "with_context" | "wrap_err" | "wrap_err_with" => {
            OfResult::AddsError
        }
        _ => return None,
    })
}

/// How many arguments the method of an `Option` or a `Result` can have, for those in
/// [`of_result`].
pub fn most_inputs(method: &str) -> usize {
    match method {
        "map_or" | "map_or_else" => 2,
        _ => 1,
    }
}

/// Whether a macro makes an error out of a text, or returns with one.
pub fn makes_an_error(name: &str) -> bool {
    matches!(name, "anyhow" | "bail" | "ensure" | "eyre" | "format_err")
}

/// The arguments of a method that end up in the value or list, if one of them only says how
/// long it is. The first one is the list itself.
pub fn without_its_length(method: &str) -> Option<&'static [usize]> {
    match method {
        "reserve" | "reserve_exact" | "with_capacity" => Some(&[0]),
        "resize" => Some(&[0, 2]),
        _ => None,
    }
}

/// Methods that take out everything that was in a text or list.
pub fn empties(method: &str) -> bool {
    method == "clear"
}

/// Methods that write over all of a list, and the number of the list, where 0 is the `x` in
/// `x.name(y)`. `random.fill(&mut key)` has another one than `key.fill(1)`, so `lends` says
/// whether the argument is a `&mut`. For a [`fills_a_list`], the list needs the type of one.
pub fn writes_over(method: &str, args: usize, lends: bool) -> Option<usize> {
    match (method, args, lends) {
        ("clone_from" | "clone_from_slice" | "copy_from_slice" | "fill", 1, false)
        | ("zeroize", 0, _) => Some(0),
        ("fill" | "fill_bytes" | "read_exact" | "try_fill" | "try_fill_bytes", 1, true) => Some(1),
        _ => None,
    }
}

/// Those of them, and of [`fills_with_random`], that can fail. Then the list can still have what
/// was in it.
pub fn can_leave_the_old(name: &str) -> bool {
    matches!(name, "read_exact" | "try_fill" | "try_fill_bytes") || name.starts_with("getrandom::")
}

/// Methods that other types have too, as in `form.fill(name)`.
pub fn fills_a_list(method: &str) -> bool {
    matches!(method, "fill" | "try_fill")
}

/// The same for functions with nothing but the list, by the full name.
pub fn fills_with_random(function: &str) -> bool {
    matches!(
        function,
        "getrandom::fill" | "getrandom::getrandom" | "rand::fill"
    )
}

/// Functions that put something new in the place of their first argument, by the full name.
pub fn puts_a_new_one(function: &str) -> bool {
    let name = function.strip_prefix("std::mem::");
    let name = name.or_else(|| function.strip_prefix("core::mem::"));
    matches!(name, Some("replace" | "take"))
}

/// The same for the methods of an `Option`. `args` is how many arguments there are.
pub fn puts_a_new_option(method: &str, args: usize) -> bool {
    matches!((method, args), ("take", 0) | ("insert" | "replace", 1))
}

/// The same for methods that put something into a list, a cell or a channel, or take it out
/// again. `map.insert(key, value)` is none of them, because each has a place of its own.
/// `args` is how many arguments there are.
pub fn hands_over(method: &str, args: usize) -> bool {
    match args {
        0 => matches!(
            method,
            "blocking_recv"
                | "get"
                | "into_inner"
                | "into_owned"
                | "join"
                | "join_next"
                | "peek"
                | "peek_mut"
                | "recv"
                | "recv_async"
                | "transpose"
                | "try_recv"
                | "unzip"
        ),
        1 => {
            matches!(
                method,
                "append"
                    | "extend"
                    | "find_map"
                    | "get_or_init"
                    | "get_or_insert"
                    | "get_or_insert_with"
                    | "insert"
                    | "max_by"
                    | "max_by_key"
                    | "min_by"
                    | "min_by_key"
                    | "push"
                    | "push_back"
                    | "push_front"
                    | "recv_timeout"
                    | "replace"
                    | "set"
                    | "xor"
            ) || fills(method, args) && !writes_to_it(method)
        }
        2 => matches!(method, "map_or" | "map_or_else"),
        _ => false,
    }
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

/// Methods that put something into a list or a channel, and do not change it. A channel only
/// gets one thing at a time, so `client.send(name, answer)` can write into the second one.
pub fn fills(method: &str, args: usize) -> bool {
    let sends = matches!(
        method,
        "blocking_send" | "send" | "try_send" | "unbounded_send"
    );
    sends && args == 1 || writes_to_it(method)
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
    /// Those with the same kind are dangerous for the same reason. With `path`, a file or
    /// folder is only read, and with `path-write` it can also change.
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
            "turso::Connection",
            "turso::transaction::Transaction",
        ],
        names: &[
            "execute",
            "execute_batch",
            "execute_transactional_batch",
            "prepare",
            "prepare_cached",
            "prepare_with_flags",
            "query",
            "query_one",
            "query_row",
            "query_row_and_then",
        ],
        args: &[0],
        used_by: &["duckdb", "libsql", "sqlite", "turso"],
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
        kind: "sql",
        owners: &["tiberius::Client"],
        names: &["execute", "query", "simple_query"],
        args: &[0],
        used_by: &["tiberius"],
    },
    Sinks {
        kind: "sql",
        owners: &["tiberius::Query"],
        names: &["new"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "sql",
        owners: &[
            "scylla::LegacySession",
            "scylla::Session",
            "scylla::client::session::Session",
            "scylla::transport::session::Session",
        ],
        names: &[
            "prepare",
            "query",
            "query_iter",
            "query_paged",
            "query_single_page",
            "query_unpaged",
        ],
        args: &[0],
        used_by: &["scylla"],
    },
    // Those of a `Session` get a statement that is prepared.
    Sinks {
        kind: "sql",
        owners: &[
            "scylla::CachingSession",
            "scylla::client::caching_session::CachingSession",
        ],
        names: &[
            "add_prepared_statement",
            "execute",
            "execute_iter",
            "execute_single_page",
            "execute_unpaged",
        ],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "sql",
        owners: &["scylla::batch::Batch", "scylla::statement::batch::Batch"],
        names: &["append_statement"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "sql",
        owners: &["cdrs_tokio::cluster::session::Session"],
        names: &[
            "prepare",
            "prepare_raw",
            "query",
            "query_with_params",
            "query_with_values",
        ],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "sql",
        owners: &["clickhouse::Client"],
        names: &["insert_native", "query", "query_raw"],
        args: &[0],
        used_by: &["clickhouse"],
    },
    Sinks {
        kind: "sql",
        owners: &["clickhouse_rs::ClientHandle", "klickhouse::Client"],
        names: &[
            "execute",
            "insert_native",
            "insert_native_block",
            "query",
            "query_collect",
            "query_one",
            "query_opt",
            "query_raw",
        ],
        args: &[0],
        used_by: &["clickhouse_rs", "klickhouse"],
    },
    Sinks {
        kind: "sql",
        owners: &["odbc_api::Connection", "odbc_api::Preallocated"],
        names: &[
            "execute",
            "execute_polling",
            "into_cursor",
            "into_prepared",
            "prepare",
        ],
        args: &[0],
        used_by: &["odbc_api"],
    },
    Sinks {
        kind: "sql",
        owners: &["oracle::Connection"],
        names: &[
            "batch",
            "execute",
            "execute_named",
            "query",
            "query_as",
            "query_as_named",
            "query_named",
            "query_row",
            "query_row_as",
            "query_row_as_named",
            "query_row_named",
            "statement",
        ],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "sql",
        owners: &["sqlite::Connection"],
        names: &["execute", "iterate", "prepare"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "sql",
        owners: &[
            "rbatis::RBatis",
            "rbatis::RBatisConnExecutor",
            "rbatis::RBatisTxExecutor",
            "rbatis::RBatisTxExecutorGuard",
            "rbatis::executor::RBatisConnExecutor",
            "rbatis::executor::RBatisTxExecutor",
            "rbatis::executor::RBatisTxExecutorGuard",
        ],
        names: &["exec", "exec_decode", "query", "query_decode"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "sql",
        owners: &["neo4rs"],
        names: &["query"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "sql",
        owners: &[
            "gcp_bigquery_client::model::query_request::QueryRequest",
            "neo4rs::Query",
        ],
        names: &["new"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "sql",
        owners: &[
            "surrealdb::Surreal",
            "surrealdb::method::Query",
            "surrealdb::method::Transaction",
        ],
        names: &["query"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "sql",
        owners: &[
            "datafusion::execution::context::SessionContext",
            "datafusion::prelude::SessionContext",
        ],
        names: &["sql", "sql_with_options"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "sql",
        owners: &["polars::sql", "polars_sql"],
        names: &["sql_expr"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "sql",
        owners: &["polars::sql::SQLContext", "polars_sql::SQLContext"],
        names: &["execute"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "sql",
        owners: &[
            "snowflake_api::SnowflakeApi",
            "worker::D1Database",
            "worker::D1DatabaseSession",
            "worker::SqlStorage",
        ],
        names: &["exec", "exec_json", "exec_raw", "prepare"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "sql",
        owners: &[
            "spin_sdk::mysql::Connection",
            "spin_sdk::pg3::Connection",
            "spin_sdk::pg4::Connection",
            "spin_sdk::pg::Connection",
            "spin_sdk::sqlite3::Connection",
            "spin_sdk::sqlite::Connection",
        ],
        names: &["execute", "query"],
        args: &[0],
        used_by: &[],
    },
    // A text in a query that is built.
    Sinks {
        kind: "sql",
        owners: &[
            "sea_orm::entity::prelude::Expr",
            "sea_orm::prelude::Expr",
            "sea_query::Expr",
            "sea_query::SimpleExpr",
        ],
        names: &[
            "Custom",
            "cust",
            "cust_with_expr",
            "cust_with_exprs",
            "cust_with_values",
        ],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: FILES,
        names: &[
            "exists",
            "metadata",
            "read",
            "read_dir",
            "read_link",
            "read_to_string",
            "symlink_metadata",
            "try_exists",
        ],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: FILES,
        names: &[
            "create_dir",
            "create_dir_all",
            "remove_dir",
            "remove_dir_all",
            "remove_file",
            "set_permissions",
            "write",
        ],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: FILES,
        names: &["copy"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: FILES,
        names: &["copy"],
        args: &[1],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &[
            "async_fs",
            "async_fs::unix",
            "async_fs::windows",
            "async_std::fs",
            "fs_err",
            "fs_err::os::unix::fs",
            "fs_err::tokio",
            "smol::fs",
            "std::fs",
            "std::os::unix::fs",
            "std::os::windows::fs",
            "tokio::fs",
        ],
        names: &[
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
            "async_fs::File",
            "async_std::fs::File",
            "fs_err::File",
            "fs_err::tokio::File",
            "smol::fs::File",
            "std::fs::File",
            "tokio::fs::File",
        ],
        names: &["open", "open_buffered"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &[
            "async_fs::File",
            "async_std::fs::File",
            "fs_err::File",
            "fs_err::tokio::File",
            "smol::fs::File",
            "std::fs::File",
            "tokio::fs::File",
        ],
        names: &["create", "create_buffered", "create_new"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &[
            "async_fs::DirBuilder",
            "async_std::fs::DirBuilder",
            "fs_err::tokio::DirBuilder",
            "smol::fs::DirBuilder",
            "std::fs::DirBuilder",
            "tokio::fs::DirBuilder",
        ],
        names: &["create"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &[
            "async_fs::OpenOptions",
            "async_std::fs::OpenOptions",
            "fs_err::OpenOptions",
            "fs_err::tokio::OpenOptions",
            "smol::fs::OpenOptions",
            "std::fs::OpenOptions",
            "tokio::fs::OpenOptions",
        ],
        names: &["open"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &[
            "actix_files::NamedFile",
            "rocket::fs::NamedFile",
            "salvo::fs::NamedFile",
            "salvo_core::fs::NamedFile",
        ],
        names: &["builder", "open", "open_async"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &[
            "tower_http::services::ServeDir",
            "tower_http::services::ServeFile",
        ],
        names: &["new", "new_with_mime"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &["actix_files::Files"],
        names: &["new"],
        args: &[1],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &[
            "gotham::handler::DirHandler",
            "gotham::handler::FileHandler",
            "gotham::handler::FileOptions",
            "gotham::handler::assets::DirHandler",
            "gotham::handler::assets::FileHandler",
            "gotham::handler::assets::FileOptions",
            "poem::endpoint::StaticFileEndpoint",
            "poem::endpoint::StaticFilesEndpoint",
            "rocket::fs::FileServer",
            "salvo::serve_static::StaticDir",
            "salvo::serve_static::StaticFile",
            "salvo_serve_static::StaticDir",
            "salvo_serve_static::StaticFile",
        ],
        names: &["from", "new"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &[
            "salvo::Response",
            "salvo::http::Response",
            "salvo_core::Response",
            "salvo_core::http::Response",
        ],
        names: &["send_file"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &[
            "axum_extra::response::FileStream",
            "axum_extra::response::file_stream::FileStream",
        ],
        names: &["from_path", "try_range_response"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &["http_types::Body", "tide::Body"],
        names: &["from_file"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &["poem::web::StaticFileRequest"],
        names: &["create_response"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &["rocket::fs::TempFile"],
        names: &["copy_to", "move_copy_to", "persist_to"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &["rouille"],
        names: &["match_assets"],
        args: &[1],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &["warp::fs"],
        names: &["dir", "file"],
        args: &[0],
        used_by: &[],
    },
    // This sends the file to another server.
    Sinks {
        kind: "path",
        owners: &[
            "reqwest::blocking::multipart::Part",
            "reqwest::multipart::Part",
        ],
        names: &["file"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &[
            "reqwest::blocking::multipart::Form",
            "reqwest::multipart::Form",
        ],
        names: &["file"],
        args: &[1],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &[
            "async_walkdir::WalkDir",
            "ignore::Walk",
            "ignore::WalkBuilder",
            "jwalk::WalkDir",
            "jwalk::WalkDirGeneric",
            "walkdir::WalkDir",
        ],
        names: &["add", "new"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &["glob"],
        names: &["glob", "glob_with"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &["image"],
        names: &["image_dimensions", "open"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &["image"],
        names: &["save_buffer", "save_buffer_with_format"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &[
            "image::DynamicImage",
            "image::ImageBuffer",
            "image::RgbImage",
            "image::RgbaImage",
        ],
        names: &["save", "save_with_format"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &["csv::Reader", "csv::ReaderBuilder"],
        names: &["from_path"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &["csv::Writer", "csv::WriterBuilder"],
        names: &["from_path"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &["calamine"],
        names: &["open_workbook", "open_workbook_auto"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &["lopdf::Document", "lopdf::IncrementalDocument"],
        names: &["load"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &["lopdf::Document", "lopdf::IncrementalDocument"],
        names: &["save"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &[
            "hound::WavReader",
            "image::ImageReader",
            "image::io::Reader",
        ],
        names: &["open"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &["hound::WavWriter"],
        names: &["append", "create"],
        args: &[0],
        used_by: &[],
    },
    // Not `new_in(folder)`, because that file has a random name and is deleted again.
    Sinks {
        kind: "path-write",
        owners: &[
            "camino_tempfile::NamedUtf8TempFile",
            "camino_tempfile::Utf8TempPath",
            "tempfile::NamedTempFile",
            "tempfile::TempPath",
        ],
        names: &["persist", "persist_noclobber"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &["atomicwrites::AtomicFile"],
        names: &["new"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &["trash"],
        names: &["delete"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &["remove_dir_all"],
        names: &["ensure_empty_dir", "remove_dir_all", "remove_dir_contents"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &["fs_extra::dir", "fs_extra::file"],
        names: &[
            "get_dir_content",
            "get_dir_content2",
            "get_size",
            "ls",
            "read_to_string",
        ],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &["fs_extra::dir", "fs_extra::file"],
        names: &["create", "create_all", "remove", "write_all"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &["fs_extra", "fs_extra::dir", "fs_extra::file"],
        names: &["copy", "copy_items", "copy_with_progress"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &["fs_extra", "fs_extra::dir", "fs_extra::file"],
        names: &["copy", "copy_items", "copy_with_progress"],
        args: &[1],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &["fs_extra", "fs_extra::dir", "fs_extra::file"],
        names: &[
            "move_dir",
            "move_dir_with_progress",
            "move_file",
            "move_file_with_progress",
            "move_items",
        ],
        args: &[0, 1],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &["fs_extra"],
        names: &["remove_items"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &["xshell::Shell"],
        names: &[
            "change_dir",
            "copy_file",
            "path_exists",
            "push_dir",
            "read_binary_file",
            "read_dir",
            "read_file",
        ],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &["xshell::Shell"],
        names: &["create_dir", "remove_path", "write_file"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &["xshell::Shell"],
        names: &["copy_file"],
        args: &[1],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &["xshell::Shell"],
        names: &["hard_link"],
        args: &[0, 1],
        used_by: &[],
    },
    // A database in a file. Most of these make the file if it is not there.
    Sinks {
        kind: "path-write",
        owners: &[
            "duckdb::Connection",
            "rusqlite::Connection",
            "sqlite::Connection",
        ],
        names: &[
            "open",
            "open_thread_safe",
            "open_with_flags",
            "open_with_flags_and_vfs",
        ],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &["sled", "sqlite"],
        names: &["open"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &["sled::Config"],
        names: &["path"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &["libsql::Builder"],
        names: &[
            "new_local",
            "new_local_replica",
            "new_remote_replica",
            "new_synced_database",
        ],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &["heed::EnvOpenOptions", "redb::Builder", "redb::Database"],
        names: &["create", "open"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &["redb::ReadOnlyDatabase"],
        names: &["open"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &["rocksdb::DB"],
        names: &["open_default"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &["rocksdb::DB"],
        names: &["destroy", "open", "open_cf", "repair"],
        args: &[1],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &["rocksdb::DB"],
        names: &["list_cf", "open_for_read_only"],
        args: &[1],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &["tantivy::Index"],
        names: &["create_in_dir", "open_in_dir"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &["sqlx::sqlite::SqliteConnectOptions"],
        names: &["filename"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path",
        owners: &["git2::Repository"],
        names: &["discover", "open", "open_bare", "open_ext"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &["git2::Repository"],
        names: &["init", "init_bare", "init_opts"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "path-write",
        owners: &["git2::Repository", "git2::build::RepoBuilder"],
        names: &["clone", "clone_recurse"],
        args: &[1],
        used_by: &[],
    },
    Sinks {
        kind: "shell",
        owners: &[
            "async_process::Command",
            "async_std::process::Command",
            "smol::process::Command",
            "std::process::Command",
            "tokio::process::Command",
        ],
        names: &["arg", "args", "new", "raw_arg"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "shell",
        owners: &["duct"],
        names: &["cmd"],
        args: &[0, 1],
        used_by: &[],
    },
    Sinks {
        kind: "shell",
        owners: &["subprocess::Exec"],
        names: &["arg", "args", "cmd", "raw_arg", "shell"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "shell",
        owners: &["subprocess::Popen"],
        names: &["create"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "shell",
        owners: &["xshell::Cmd", "xshell::Shell"],
        names: &["arg", "args", "cmd"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "shell",
        owners: &[
            "openssh::OwningCommand",
            "portable_pty::CommandBuilder",
            "pty_process::Command",
            "pty_process::blocking::Command",
        ],
        names: &["arg", "args", "from_argv", "new", "raw_arg", "raw_args"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "shell",
        owners: &[
            "process_wrap::std::CommandWrap",
            "process_wrap::std::StdCommandWrap",
            "process_wrap::tokio::CommandWrap",
            "process_wrap::tokio::TokioCommandWrap",
        ],
        names: &["with_new"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "shell",
        owners: &["expectrl", "rexpect", "rexpect::session"],
        names: &["spawn"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "shell",
        owners: &["run_script"],
        names: &["run", "run_or_exit", "spawn"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "shell",
        owners: &["execute"],
        names: &["command", "shell"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "shell",
        owners: &["nix::unistd"],
        names: &["execv", "execve", "execvp", "execvpe"],
        args: &[0, 1],
        used_by: &[],
    },
    Sinks {
        kind: "shell",
        owners: &["libc"],
        names: &["system"],
        args: &[0],
        used_by: &[],
    },
    // On another computer, or in a container.
    Sinks {
        kind: "shell",
        owners: &["openssh::Session"],
        names: &[
            "arc_command",
            "arc_raw_command",
            "command",
            "raw_command",
            "shell",
        ],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "shell",
        owners: &["openssh::Session"],
        names: &["to_command", "to_raw_command"],
        args: &[1],
        used_by: &[],
    },
    Sinks {
        kind: "shell",
        owners: &["ssh2::Channel"],
        names: &["exec"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "shell",
        owners: &[
            "kube::Api",
            "kube::api::Api",
            "kube_client::Api",
            "russh::Channel",
            "russh::ChannelWriteHalf",
        ],
        names: &["exec"],
        args: &[1],
        used_by: &[],
    },
    Sinks {
        kind: "shell",
        owners: &["bollard::Docker"],
        names: &["create_exec"],
        args: &[1],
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
            "rquest",
            "rquest::Client",
            "surf",
            "surf::Client",
            "ureq",
            "ureq::Agent",
            "ureq::AgentBuilder",
            "wreq",
            "wreq::Client",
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
            "websocket",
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
            "rquest",
            "rquest::Client",
            "surf::Client",
            "ureq",
            "ureq::Agent",
            "ureq::AgentBuilder",
            "wreq",
            "wreq::Client",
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
            "async_net::TcpStream",
            "async_std::net::TcpStream",
            "smol::net::TcpStream",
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
    Sinks {
        kind: "url",
        owners: &["spin_sdk::http::RequestBuilder"],
        names: &["uri"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &[
            "ehttp::Request",
            "rquest::Request",
            "spin_sdk::http::Request",
            "spin_sdk::http::RequestBuilder",
            "wreq::Request",
        ],
        names: &["new"],
        args: &[1],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &["worker::Request"],
        names: &["new", "new_with_init"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &["worker::Fetch"],
        names: &["Url"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &["worker::Fetcher"],
        names: &["fetch"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &["ehttp::Request", "reqwest_eventsource::EventSource"],
        names: &["get", "head", "post"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &["eventsource_client::ClientBuilder"],
        names: &["for_url"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &[
            "rust_socketio::ClientBuilder",
            "rust_socketio::asynchronous::ClientBuilder",
        ],
        names: &["new"],
        args: &[0],
        used_by: &[],
    },
    // A browser on the server.
    Sinks {
        kind: "url",
        owners: &[
            "chromiumoxide::Browser",
            "chromiumoxide::Page",
            "fantoccini::Client",
            "headless_chrome::Tab",
            "headless_chrome::browser::Tab",
            "thirtyfour::WebDriver",
        ],
        names: &["goto", "navigate_to", "new_page"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &["git2::Repository", "git2::build::RepoBuilder"],
        names: &["clone", "clone_recurse", "remote_anonymous"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &["git2::Repository"],
        names: &["remote"],
        args: &[1],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &[
            "ftp::FtpStream",
            "suppaftp::AsyncFtpStream",
            "suppaftp::AsyncNativeTlsFtpStream",
            "suppaftp::AsyncRustlsFtpStream",
            "suppaftp::FtpStream",
            "suppaftp::ImplFtpStream",
            "suppaftp::NativeTlsFtpStream",
            "suppaftp::RustlsFtpStream",
            "suppaftp::smol::AsyncFtpStream",
            "suppaftp::smol::AsyncNativeTlsFtpStream",
            "suppaftp::smol::AsyncRustlsFtpStream",
            "suppaftp::smol::ImplAsyncFtpStream",
            "suppaftp::tokio::AsyncFtpStream",
            "suppaftp::tokio::AsyncNativeTlsFtpStream",
            "suppaftp::tokio::AsyncRustlsFtpStream",
            "suppaftp::tokio::ImplAsyncFtpStream",
        ],
        names: &["connect", "connect_secure_implicit", "connect_timeout"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &[
            "lettre::AsyncSmtpTransport",
            "lettre::SmtpTransport",
            "lettre::transport::smtp::AsyncSmtpTransport",
            "lettre::transport::smtp::SmtpTransport",
        ],
        names: &["builder_dangerous", "from_url", "relay", "starttls_relay"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &["imap"],
        names: &["connect", "connect_starttls"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &["redis::Client"],
        names: &["open"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &["rumqttc::MqttOptions"],
        names: &["parse_url"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &["rumqttc::MqttOptions"],
        names: &["new"],
        args: &[1],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &["openssh::Session", "openssh::SessionBuilder"],
        names: &["connect", "connect_mux"],
        args: &[0],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &["russh::client"],
        names: &["connect"],
        args: &[1],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &[
            "tokio_socks::tcp::Socks4Stream",
            "tokio_socks::tcp::Socks5Stream",
        ],
        names: &["connect"],
        args: &[1],
        used_by: &[],
    },
    Sinks {
        kind: "url",
        owners: &[
            "pingora::prelude::HttpPeer",
            "pingora::upstreams::peer::HttpPeer",
            "pingora_core::prelude::HttpPeer",
            "pingora_core::upstreams::peer::HttpPeer",
        ],
        names: &["new"],
        args: &[0],
        used_by: &[],
    },
];

/// Types with a `Type::get(address)`, but without an `x.get(address)`.
const ONLY_FUNCTIONS: &[&str] = &["http::Request", "hyper::Request", "isahc::Request"];

/// Whether a type does not have a method that we know as a function of it. In
/// `request.headers_ref().get(name)`, the `get` is of something else. And in
/// `AtomicFile::new(path, options)`, the first input is not the file.
pub fn is_no_method(ty: &str, name: &str) -> bool {
    match (ty, name) {
        (_, "connect_secure_implicit" | "connect_timeout" | "create_in_dir") => true,
        (_, "new" | "with_new") => true,
        (_, "new_remote_replica" | "new_synced_database" | "new_with_init" | "new_with_mime") => {
            true
        }
        (_, "open_with_flags" | "open_with_flags_and_vfs" | "try_range_response") => true,
        (_, "cust_with_expr" | "cust_with_exprs" | "cust_with_values") => true,
        ("ehttp::Request" | "worker::Request", _) => true,
        ("git2::Repository", "clone" | "clone_recurse" | "init_opts" | "open_ext") => true,
        ("hound::WavWriter", "create") => true,
        ("openssh::Session", "connect" | "connect_mux") => true,
        _ => ONLY_FUNCTIONS.contains(&ty) && !matches!(name, "uri" | "uri_mut"),
    }
}

/// The type that a function gives, if that is not the one it belongs to.
pub fn gives(function: &str) -> Option<&'static str> {
    match function {
        "image::load_from_memory" | "image::load_from_memory_with_format" | "image::open" => {
            Some("image::DynamicImage")
        }
        "surf::client" => Some("surf::Client"),
        "ureq::agent" => Some("ureq::Agent"),
        "ureq::builder" => Some("ureq::AgentBuilder"),
        _ => None,
    }
}

/// The type that a method gives, if only one library has a method with that name.
pub fn method_gives(method: &str) -> Option<&'static str> {
    match method {
        "channel_open_session" => Some("russh::Channel"),
        "channel_session" => Some("ssh2::Channel"),
        "d1" => Some("worker::D1Database"),
        "new_page" => Some("chromiumoxide::Page"),
        "new_tab" => Some("headless_chrome::Tab"),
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

/// Whether a type is a database connection, by its full name. deadpool calls it an `Object`.
fn is_a_connection(ty: &str) -> bool {
    let others = ["Transaction", "deadpool::Object", "managed::Object"];
    let mut ends = CLIENTS.iter().chain(&others);
    ends.any(|end| ty.ends_with(end)) && is_from(ty, &databases().collect::<Vec<_>>())
}

/// How the name of a client ends.
const CLIENTS: [&str; 4] = ["Client", "Conn", "Connection", "Pool"];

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

/// Whether a function runs a query that diesel built, by its full name. What comes out can have
/// what the query inserted, but the connection stays the same.
pub fn runs_a_query(name: &str) -> bool {
    let is_diesels = matches!(name.split("::").next(), Some("diesel" | "diesel_async"));
    is_diesels && name.contains("::RunQueryDsl::")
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

/// Types where every method gives the same value back. Many others have a name such as
/// `Request` or `Config`.
const BUILDERS: &[&str] = &[
    "csv::ReaderBuilder",
    "csv::WriterBuilder",
    "git2::build::RepoBuilder",
    "heed::EnvOpenOptions",
    "http::Request",
    "http::request::Builder",
    "hyper::Request",
    "ignore::WalkBuilder",
    "image::DynamicImage",
    "isahc::Request",
    "openssh::OwningCommand",
    "openssh::SessionBuilder",
    "portable_pty::CommandBuilder",
    "redb::Builder",
    "sled::Config",
    "sqlx::sqlite::SqliteConnectOptions",
    "subprocess::Exec",
    "xshell::Cmd",
];

/// Whether every method of a type gives the same value back, so that
/// `Command::new("ls").arg("-l")` is still a `Command`.
pub fn is_a_builder(ty: &str) -> bool {
    let last = ty.rsplit("::").next().unwrap_or(ty);
    matches!(
        last,
        "Command" | "DirBuilder" | "OpenOptions" | "QueryBuilder"
    ) || BUILDERS.contains(&ty)
}

/// Whether a method makes what the builder is for, as in
/// `Client::builder().timeout(limit).build()`.
pub fn builds(method: &str) -> bool {
    matches!(method, "build" | "build_http" | "finish" | "new_agent")
}

/// Web frameworks and what they are made of, by the first part of their names.
const FRAMEWORKS: &[&str] = &[
    "actix_http",
    "actix_multipart",
    "actix_web",
    "actix_web_actors",
    "actix_web_httpauth",
    "actix_web_lab",
    "actix_web_validator",
    "actix_ws",
    "aws_lambda_events",
    "axum",
    "axum_core",
    "axum_extra",
    "axum_jsonschema",
    "axum_serde",
    "axum_typed_multipart",
    "dropshot",
    "fastly",
    "garde_actix_web",
    "gotham",
    "http",
    "hyper",
    "iron",
    "jsonrpc_core",
    "jsonrpsee",
    "jsonrpsee_core",
    "jsonrpsee_types",
    "lambda_http",
    "lambda_runtime",
    "multer",
    "multipart",
    "nickel",
    "ntex",
    "pingora",
    "pingora_core",
    "pingora_http",
    "pingora_proxy",
    "poem",
    "poem_grpc",
    "poem_openapi",
    "rocket",
    "rocket_http",
    "rocket_ws",
    "rouille",
    "salvo",
    "salvo_core",
    "salvo_extra",
    "salvo_oapi",
    "serde_qs",
    "socketioxide",
    "spin_sdk",
    "tide",
    "tide_websockets",
    "tiny_http",
    "tonic",
    "tower_cookies",
    "trillium",
    "trillium_api",
    "trillium_http",
    "vercel_runtime",
    "viz",
    "viz_core",
    "warp",
    "web",
    "worker",
];

/// Types of a function input that hold what a visitor sent.
const REQUESTS: &[&str] = &[
    "AlbTargetGroupRequest",
    "ApiGatewayCustomAuthorizerRequest",
    "ApiGatewayCustomAuthorizerRequestTypeRequest",
    "ApiGatewayProxyRequest",
    "ApiGatewayV2CustomAuthorizerV1Request",
    "ApiGatewayV2CustomAuthorizerV2Request",
    "ApiGatewayV2httpRequest",
    "ApiGatewayWebsocketProxyRequest",
    "AppSyncRequest",
    "BaseMultipart",
    "BasicAuth",
    "BearerAuth",
    "BodyStream",
    "Bytes",
    "CookieJar",
    "CookieParam",
    "Cookies",
    "Form",
    "FormBody",
    "FormFile",
    "FormFiles",
    "HeaderMap",
    "HeaderParam",
    "Host",
    "HttpRequest",
    "IncomingRequest",
    "Json",
    "JsonBody",
    "JsonDeserializer",
    "JsonLines",
    "LambdaEvent",
    "LambdaFunctionUrlRequest",
    "Multipart",
    "MultipartBody",
    "MultipartForm",
    "OptionalPath",
    "OptionalQuery",
    "OriginalUri",
    "Parts",
    "Path",
    "PathParam",
    "Payload",
    "Protobuf",
    "QsForm",
    "QsQuery",
    "Query",
    "QueryParam",
    "RawForm",
    "RawPathParams",
    "RawQuery",
    "RawRequest",
    "Request",
    "RequestParts",
    "RouteContext",
    "ServiceRequest",
    "StaticFileRequest",
    "TypedBody",
    "TypedHeader",
    "TypedMultipart",
    "UntypedBody",
    "Uri",
    "UrlEncodedForm",
    "WebSocket",
];

/// More of them. Many programs have a type of their own with such a name, so these only
/// count together with a framework.
const OFTEN_OWN: &[&str] = &[
    "Base64",
    "Binary",
    "Cbor",
    "ConnectionInfo",
    "Message",
    "MsgPack",
    "Params",
    "PlainText",
    "Sonic",
    "Toml",
    "Xml",
    "Yaml",
];

/// Those of only some frameworks. In others, the same name can be something that the server
/// keeps or sends.
const ONLY_THERE: &[&str] = &[
    "actix_web::Header",
    "dropshot::Header",
    "dropshot::StreamingBody",
    "gotham::State",
    "pingora::RequestHeader",
    "pingora::ServerSession",
    "pingora::Session",
    "pingora_core::ServerSession",
    "pingora_http::RequestHeader",
    "pingora_proxy::Session",
    "poem_openapi::Cookie",
    "poem_openapi::Header",
    "rocket::Data",
    "rocket::Origin",
    "rocket_http::Origin",
    "socketioxide::Data",
    "socketioxide::TryData",
    "trillium::Conn",
    "trillium_api::Body",
    "trillium_http::Conn",
    "viz::Header",
    "viz_core::Header",
];

/// Types with one value that a visitor sent, in most frameworks.
const EXTRACTORS: &[&str] = &["Form", "Json", "Path", "Query"];

/// Whether a type holds what a visitor sent. A name with only one part comes
/// from code without its imports, such as an example.
pub fn is_from_a_visitor(ty: &str) -> bool {
    let Some((path, name)) = ty.rsplit_once("::") else {
        return REQUESTS.contains(&ty);
    };
    let framework = path.split("::").next().unwrap_or(path);
    // `http::response::Parts` is what a server answers.
    if path.split("::").any(|module| module == "response") {
        return false;
    }
    let is_it = |only: &&str| only.split_once("::") == Some((framework, name));
    FRAMEWORKS.contains(&framework) && (REQUESTS.contains(&name) || OFTEN_OWN.contains(&name))
        || ONLY_THERE.iter().any(is_it)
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
    "salvo::Router",
    "salvo::prelude::Router",
    "salvo::routing::Router",
    "tonic::service::Routes",
    "tonic::service::RoutesBuilder",
    "tonic::transport::Server",
    "tonic::transport::server::Router",
    "tower::ServiceBuilder",
    "tower_http::trace::TraceLayer",
];

/// Whether a method of axum puts another router into this one, as its last argument.
pub fn takes_a_router(method: &str) -> bool {
    matches!(
        method,
        "fallback_service" | "merge" | "nest" | "nest_service" | "route_service"
    )
}

/// Whether a function gives the state of the server to a function that it gets, such as
/// `from_fn_with_state`. `names` are its full names. See [`is_state`].
pub fn gives_state(names: &[String]) -> bool {
    let is_one = |name: &String| name.contains("middleware::") && name.ends_with("_with_state");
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
    // The type is also known after `type St = State<App>`.
    match project.outer_type_of(param) {
        Some(ty) => ty.name.rsplit("::").next() == Some("State"),
        None => written.is_none_or(|name| name == "State"),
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

/// How a function of the `http` package makes a request.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NewRequest {
    /// It starts a new one, as in `Request::builder()` and `Request::get(url)`.
    Empty,
    /// It has all that is in the first argument, as in `Request::from_parts(parts, body)`.
    OutOfTheFirst,
}

/// See [`NewRequest`]. `name` is the full name of the function.
pub fn new_request(name: &str) -> Option<NewRequest> {
    let (ty, function) = name.rsplit_once("::")?;
    let is_request = ty.ends_with("::Request") || ty.ends_with("::request::Builder");
    if !is_request || !is_of_http(ty) {
        return None;
    }
    match function {
        "builder" | "connect" | "default" | "delete" | "get" | "head" | "new" | "options"
        | "patch" | "post" | "put" | "trace" => Some(NewRequest::Empty),
        "from" | "from_parts" | "try_from" => Some(NewRequest::OutOfTheFirst),
        _ => None,
    }
}

/// Whether a type is one of the package `http`, by its full name. Some others have it under their
/// own name too, as in `axum::http::Request` and `warp::http::Request`.
fn is_of_http(ty: &str) -> bool {
    let package = ty.split("::").next();
    matches!(package, Some("axum" | "http" | "hyper")) || ty.contains("::http::")
}

/// Whether a method only gives a request or an answer another body. The headers and the path are
/// still there after `request.map(|_| ())`.
pub fn only_maps_its_body(ty: &str, method: &str) -> bool {
    let last = ty.rsplit("::").next();
    method == "map"
        && matches!(last, Some("Request" | "Response"))
        && (is_of_http(ty) || ty.starts_with("tonic::"))
}

/// `None` if a client never has the type. `body` is the `T` of a `Request<T>`.
pub fn held_by(ty: &str, body: Option<&str>) -> Option<HeldBy> {
    let ends = |full: &str| {
        let (path, name) = full.rsplit_once("::").unwrap_or(("", full));
        let package = path.split("::").next().unwrap_or_default();
        (package.to_owned(), name.to_owned())
    };
    let (package, name) = ends(ty);
    if name == "Uri" && (is_of_http(ty) || matches!(&*package, "" | "tonic")) {
        return Some(HeldBy::Function);
    }
    if package == "tonic" && name == "Request" {
        return Some(HeldBy::Server);
    }
    if !package.is_empty() && !is_of_http(ty) {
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
        // A `Request<()>` has no body, such as the first one of a websocket.
        TUPLE => Some(HeldBy::Both),
        // As in `fn send<B>(&self, request: Request<B>)`.
        body if body.starts_with('<') => Some(HeldBy::Anybody),
        _ => None,
    }
}

/// Whether the last name of an input's type says that its data is from the server
/// itself, whatever is in it.
pub fn is_from_the_server(name: &str) -> bool {
    matches!(name, "State" | "Extension" | "Data")
}

/// Whether the last name of an input's type says that it is no request, whatever is in it.
/// `impl Service<Request<Body>>` answers them, `Response<Bytes>` is an answer, and only
/// clients have an `impl tonic::IntoRequest<User>`.
pub fn is_no_request(name: &str) -> bool {
    matches!(
        name,
        "Endpoint"
            | "Handler"
            | "HttpService"
            | "IntoRequest"
            | "IntoStreamingRequest"
            | "Layer"
            | "MakeService"
            | "Response"
            | "Service"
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
pub fn does_a_job(ty: &Type) -> bool {
    let inner = ty.with_target().last();
    inner.is_some_and(|ty| is_of_a_job(&ty.name))
}

/// The same for the full name of a type.
pub fn is_of_a_job(ty: &str) -> bool {
    // Some servers call a request a `Conn`, and there is a header `Connection`.
    let is_sent = is_from_a_visitor(ty) || ty.contains("headers::");
    let package = ty.split("::").next().unwrap_or(ty);
    let last = ty.rsplit("::").next().unwrap_or(ty);
    let has_the_name = CLIENTS.iter().any(|end| ty.ends_with(end))
        || matches!(
            (package, last),
            ("kube", "Api")
                | ("mongodb", "Collection" | "Database")
                | ("octocrab", "Octocrab")
                | ("redis", "ConnectionManager")
                | ("reqwest_middleware", "ClientWithMiddleware")
                | ("tonic", "Channel")
                | ("ureq", "Agent")
        );
    !is_sent && (has_the_name || is_a_connection(ty))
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
pub fn asks_for_an_item(method: &str) -> bool {
    gives_an_item(method) || matches!(method, "find" | "first" | "last" | "next" | "pop" | "read")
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
pub fn hides_what_it_holds(ty: &Type) -> bool {
    let last = ty.name.rsplit("::").next().unwrap_or(&ty.name);
    // Many packages have a `ValidatedJson`. A `Json` alone can also be from a database.
    let checked = last
        .strip_prefix("Validated")
        .or(last.strip_prefix("Valid"));
    let is_sent = is_from_a_visitor(&ty.name)
        || checked.is_some_and(|name| EXTRACTORS.contains(&name))
        || ty.name == "jsonwebtoken::TokenData";
    // A game asks for its own things with a `Query<&Player>`. Nobody can send a reference.
    let mut inside = ty.args.iter().flat_map(Type::with_parts);
    let has_a_reference = inside.any(|ty| ty.is_borrowed() == Some(true));
    only_names_a_type(&ty.name) || is_sent && !has_a_reference
}

/// Whether a type names another one that it only gets, or that is somewhere else. This also knows
/// it by the end of its name, such as `mpsc::Sender`.
pub fn only_names_a_type(ty: &str) -> bool {
    let (path, last) = ty.rsplit_once("::").unwrap_or(("", ty));
    match last {
        "Extend" | "Fn" | "FnMut" | "FnOnce" | "From" | "FromIterator" | "PartialEq"
        | "PartialOrd" | "PhantomData" | "Sink" => true,
        "Discriminant" | "Handle" | "Id" | "Idx" => true,
        "Collection" => path.starts_with("mongodb"),
        // These also show the last value, or make a receiver.
        "Sender" => !["broadcast", "watch"].iter().any(|end| path.ends_with(end)),
        _ => last.ends_with("Sender"),
    }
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
pub enum Passes {
    All,
    AllButTheFirst,
    Nothing,
}

/// For a function by its name in the code and how many arguments it gets. For one that we do
/// not know, only a single argument counts, because `Unless::new("/open", auth)` has a rule in
/// the others.
pub fn passes_on(function: &str, args: usize) -> Passes {
    let name = function.rsplit("::").next().unwrap_or_default();
    if name.ends_with("_with_state") {
        return Passes::AllButTheFirst;
    }
    let is_known = matches!(name, "from_fn" | "map_request") || function.ends_with("Stack::new");
    let is_data = has_word(function, &["data", "extension", "state"]);
    match is_known || args == 1 && !is_data && !can_leave_out(function) {
        true => Passes::All,
        false => Passes::Nothing,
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
    "Arc",
    "BTreeSet",
    "Box",
    "CookieParam",
    "Form",
    "FormBody",
    "HashSet",
    "Header",
    "HeaderParam",
    "Json",
    "JsonBody",
    "Option",
    "Params",
    "Path",
    "PathParam",
    "Query",
    "QueryParam",
    "Rc",
    "Result",
    "TypedBody",
    "Vec",
    LIST,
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
        if !self.project.is_own(&ty.name) {
            if self.is_about_urls && is_an_address(&ty.name) {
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
            return cannot_hold_text(&ty.name) && !(is_in_list && is_letter(last))
                || is_a_connection(&ty.name)
                    // A pool can also lend out a type of yours, which its manager makes.
                    && !ty.args.iter().any(|arg| self.project.is_own(&arg.name))
                || HOLDERS.contains(&last)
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

/// Whether a type is a number or something else that never holds text, such as a
/// `bool` or a `Uuid`.
pub fn cannot_hold_text(ty: &str) -> bool {
    let name = ty.rsplit("::").next().unwrap_or(ty);
    // The `Id` of a type parameter `T` can be anything.
    !ty.starts_with('<')
        && (HARMLESS.contains(&name) || name.starts_with("NonZero") || is_of_a_hash(ty))
}

/// Whether a type or module is only for hashes, by its full name. Nobody can choose what comes
/// out of one, and it is mostly written as hex.
pub fn is_of_a_hash(name: &str) -> bool {
    let mut parts = name.split("::");
    let first = parts.next().unwrap_or_default();
    let is_one = HASHES.contains(&first)
        || matches!(
            (first, parts.next()),
            ("openssl", Some("hash" | "sha")) | ("ring", Some("digest" | "hmac"))
        );
    // `rustc_hash::FxHashMap` holds anything.
    // So does the `GenericArray` that these libraries pass on.
    let is_container = |part: &str| {
        part.ends_with("Map") || part.ends_with("Set") || matches!(part, "array" | "generic_array")
    };
    is_one && !name.split("::").any(is_container)
}

/// Whether a function writes anything as letters and digits, so nobody can put a `..`, a quote
/// or a space in there. Base64 also has `+`, `/` and `=`.
pub fn writes_letters(function: &str) -> bool {
    matches!(
        function,
        "base64::encode"
            | "const_hex::encode"
            | "const_hex::encode_prefixed"
            | "const_hex::encode_upper"
            | "faster_hex::hex_string"
            | "hex::encode"
            | "hex::encode_upper"
    )
}

/// The same for the `encode` of something such as `BASE64_STANDARD`.
pub fn is_an_encoding(name: &str) -> bool {
    let is_constant = |last: &str| !last.contains(|c: char| c.is_ascii_lowercase());
    let library = name.split("::").next();
    matches!(library, Some("base64" | "data_encoding"))
        && name.rsplit("::").next().is_some_and(is_constant)
}

/// Libraries that make hashes.
const HASHES: &[&str] = &[
    "ahash",
    "blake2",
    "blake2b_simd",
    "blake3",
    "crc",
    "crc32fast",
    "digest",
    "fnv",
    "fxhash",
    "hmac",
    "md4",
    "md5",
    "md_5",
    "murmur3",
    "ripemd",
    "rustc_hash",
    "seahash",
    "sha1",
    "sha1_smol",
    "sha2",
    "sha3",
    "siphasher",
    "twox_hash",
    "xxhash_rust",
];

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
            ("path-write", "std::fs::File::create"),
            ("shell", "std::process::Command::new"),
            ("url", "reqwest::Client::get"),
        ];
        for sinks in SINKS {
            let (_, function) = kinds.iter().find(|(kind, _)| *kind == sinks.kind).unwrap();
            let taint = Taint::new()
                .source(web_request_params())
                .sink(call(function).arg(0));
            // One function for each, all in one file.
            let (mut file, mut wanted) = (String::new(), Vec::new());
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
                        // The one that the rule itself names also counts as a method.
                        let is_from_rule = *function == format!("{owner}::{name}");
                        if is_type && arg == 0 && !is_from_rule {
                            calls.push(format!("x.{name}(p.name)"));
                        }
                        for code in calls {
                            let is_real = !(code.starts_with("x.") && is_no_method(owner, name));
                            let number = wanted.len();
                            file += &format!(
                                "fn f{number}(Query(p): Query<P>, x: {owner}) {{ {code}; }}\n"
                            );
                            wanted.push(usize::from(is_real));
                        }
                    }
                }
            }
            let tree = zeroday_rust::read(file.clone());
            let project = Project::new(vec![("src/lib.rs".to_owned(), tree)], Vec::new());
            let mut found = vec![0; wanted.len()];
            for route in find_routes(&project, &taint, Options::default()).routes {
                let sink = route.stops.last().unwrap().place;
                let start = project.file(sink.file).tree.node(sink.node).span.start as usize;
                found[file[..start].matches('\n').count()] += 1;
            }
            for (number, code) in file.lines().enumerate() {
                assert_eq!(found[number], wanted[number], "{code}");
            }
        }
    }

    #[test]
    fn lists_are_sorted() {
        for sinks in SINKS {
            assert!(sinks.names.is_sorted(), "{:?}", sinks.names);
            assert!(sinks.owners.is_sorted(), "{:?}", sinks.owners);
        }
        for list in [
            FRAMEWORKS,
            REQUESTS,
            OFTEN_OWN,
            ONLY_THERE,
            BUILDERS,
            COMMON_WORDS,
        ] {
            assert!(list.is_sorted(), "{list:?}");
        }
    }
}
