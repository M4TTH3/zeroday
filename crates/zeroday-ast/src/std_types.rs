//! The types that methods of the standard library give.
//!
//! This only knows common ones. For the rest the answer is `None`, as for all types that
//! nobody wrote down.

use crate::types::{TUPLE, Type};

/// Anything that a `for` can go through, as `list.iter()` gives. It holds the type of one item.
pub const ITERATOR: &str = "Iterator";

const MAPS: &[&str] = &["BTreeMap", "HashMap", "IndexMap"];
const LISTS: &[&str] = &[
    "BTreeSet",
    "BinaryHeap",
    "HashSet",
    "IndexSet",
    "Vec",
    "VecDeque",
];
const MAYBE: &[&str] = &["Option", "Result"];
const TEXTS: &[&str] = &["String", "str"];
const NUMBERS: &[&str] = &[
    "f32", "f64", "i128", "i16", "i32", "i64", "i8", "isize", "u128", "u16", "u32", "u64", "u8",
    "usize",
];

/// Types with a method for each setting, which gives the same type again.
const BUILDERS: &[(&str, &[&str])] = &[
    (
        "Command",
        &[
            "arg",
            "args",
            "current_dir",
            "env",
            "env_clear",
            "env_remove",
            "envs",
            "kill_on_drop",
            "stderr",
            "stdin",
            "stdout",
        ],
    ),
    (
        "OpenOptions",
        &[
            "append",
            "create",
            "create_new",
            "mode",
            "read",
            "truncate",
            "write",
        ],
    ),
];

/// Whether a type never has the methods of what is in it, as an `Arc<Store>` has.
pub fn stands_for_itself(name: &str) -> bool {
    let is_builder = BUILDERS.iter().any(|(builder, _)| *builder == name);
    is_builder || [LISTS, MAPS, TEXTS].iter().any(|all| all.contains(&name))
}

pub fn is_number(ty: &Type) -> bool {
    NUMBERS.contains(&ty.name.as_str())
}

fn plain(name: &str) -> Type {
    with(name, Vec::new())
}

fn with(name: &str, args: Vec<Type>) -> Type {
    Type {
        name: name.to_owned(),
        args,
    }
}

fn option(value: Type) -> Type {
    with("Option", vec![value])
}

fn iterator(item: Type) -> Type {
    with(ITERATOR, vec![item])
}

/// Both parts of a map, as `for (key, value) in map` gets them.
fn entry_of(map: &Type) -> Option<Type> {
    let [key, value] = map.args.get(..2)? else {
        return None;
    };
    Some(with(TUPLE, vec![key.clone(), value.clone()]))
}

/// The type of what a `for` gets out of a value.
pub fn item_of(ty: &Type) -> Option<Type> {
    if ty.is_one_of(MAPS) {
        return entry_of(ty);
    }
    let has_items = ty.is_one_of(LISTS) || ty.is_one_of(&["Option", ITERATOR]);
    has_items.then(|| ty.args.first().cloned()).flatten()
}

/// What `list[index]` gives.
pub fn at_index(ty: &Type, is_range: bool) -> Option<Type> {
    match ty {
        // A part of a text or list has the same methods.
        _ if is_range => Some(ty.clone()),
        _ if ty.is_one_of(MAPS) => ty.args.get(1).cloned(),
        _ if ty.is_one_of(&["Vec", "VecDeque"]) => ty.args.first().cloned(),
        _ => None,
    }
}

/// What a method of a standard type gives. `is_range` is set for `list.get(1..2)`.
pub fn of_method(owner: &Type, method: &str, is_range: bool) -> Option<Type> {
    let is_same = BUILDERS
        .iter()
        .any(|(name, methods)| owner.is_one_of(&[name]) && methods.contains(&method));
    if is_same {
        return Some(owner.clone());
    }
    let first = || owner.args.first().cloned();
    if owner.is_one_of(MAYBE) {
        return of_maybe(owner, method);
    }
    if owner.is_one_of(&["Pin"]) {
        let opens = matches!(method, "get_mut" | "get_ref" | "get_unchecked_mut");
        return opens.then(first).flatten();
    }
    if owner.is_one_of(&[ITERATOR]) {
        return of_iterator(first()?, method);
    }
    let has_items = owner.is_one_of(MAPS) || owner.is_one_of(LISTS);
    if has_items || owner.is_one_of(TEXTS) {
        match method {
            "capacity" | "len" => return Some(plain("usize")),
            "contains" | "contains_key" | "ends_with" | "is_empty" | "starts_with" => {
                return Some(plain("bool"));
            }
            _ => {}
        }
    }
    if has_items {
        match method {
            "drain" | "into_iter" | "iter" | "iter_mut" => return item_of(owner).map(iterator),
            "to_owned" | "to_vec" => return Some(owner.clone()),
            _ => {}
        }
    }
    if owner.is_one_of(MAPS) {
        let value = || owner.args.get(1).cloned();
        return match method {
            "get" | "get_mut" | "insert" | "remove" => value().map(option),
            "into_keys" | "keys" => first().map(iterator),
            "into_values" | "values" | "values_mut" => value().map(iterator),
            "entry" => Some(with("Entry", owner.args.clone())),
            _ => None,
        };
    }
    if owner.is_one_of(&["Entry"]) {
        let is_value = matches!(method, "or_default" | "or_insert" | "or_insert_with");
        return is_value.then(|| owner.args.get(1).cloned()).flatten();
    }
    if owner.is_one_of(LISTS) {
        return match method {
            "get" | "get_mut" if is_range => Some(option(owner.clone())),
            "back" | "back_mut" | "first" | "first_mut" | "front" | "front_mut" | "get"
            | "get_mut" | "last" | "last_mut" | "peek" | "pop" | "pop_back" | "pop_first"
            | "pop_front" | "pop_last" => first().map(option),
            "remove" | "swap_remove" if owner.is_one_of(&["Vec"]) => first(),
            _ => None,
        };
    }
    if owner.is_one_of(TEXTS) {
        return of_text(method);
    }
    if is_number(owner) {
        let is_checked = method.starts_with("checked_");
        let is_same = matches!(
            method,
            "abs" | "clamp" | "max" | "min" | "pow" | "rem_euclid"
        ) || method.starts_with("saturating_")
            || method.starts_with("wrapping_");
        return match (is_checked, is_same) {
            (true, _) => Some(option(owner.clone())),
            (_, true) => Some(owner.clone()),
            _ => None,
        };
    }
    None
}

fn of_text(method: &str) -> Option<Type> {
    let text = || plain("str");
    match method {
        "eq_ignore_ascii_case" | "is_ascii" | "is_char_boundary" => Some(plain("bool")),
        "trim" | "trim_end" | "trim_end_matches" | "trim_matches" | "trim_start"
        | "trim_start_matches" => Some(text()),
        "into_owned" | "repeat" | "replace" | "replacen" | "to_ascii_lowercase"
        | "to_ascii_uppercase" | "to_owned" => Some(plain("String")),
        "strip_prefix" | "strip_suffix" => Some(option(text())),
        "rsplit_once" | "split_once" => Some(option(with(TUPLE, vec![text(), text()]))),
        "find" | "rfind" => Some(option(plain("usize"))),
        "bytes" => Some(iterator(plain("u8"))),
        "chars" => Some(iterator(plain("char"))),
        "char_indices" => Some(iterator(with(TUPLE, vec![plain("usize"), plain("char")]))),
        "lines"
        | "rsplit"
        | "rsplitn"
        | "split"
        | "split_ascii_whitespace"
        | "split_inclusive"
        | "split_terminator"
        | "split_whitespace"
        | "splitn" => Some(iterator(text())),
        _ => None,
    }
}

fn of_maybe(owner: &Type, method: &str) -> Option<Type> {
    let is_option = owner.is_one_of(&["Option"]);
    match method {
        "is_err" | "is_err_and" | "is_none" | "is_none_or" | "is_ok" | "is_ok_and" | "is_some"
        | "is_some_and" => Some(plain("bool")),
        "unwrap_or_else" => owner.args.first().cloned(),
        "filter" | "or" | "or_else" | "take" if is_option => Some(owner.clone()),
        "flatten" if is_option => owner.args.first().cloned(),
        "into_iter" | "iter" | "iter_mut" => owner.args.first().cloned().map(iterator),
        _ => None,
    }
}

fn of_iterator(item: Type, method: &str) -> Option<Type> {
    match method {
        "by_ref" | "chain" | "cloned" | "copied" | "cycle" | "filter" | "fuse" | "inspect"
        | "into_iter" | "peekable" | "rev" | "skip" | "skip_while" | "step_by" | "take"
        | "take_while" => Some(iterator(item)),
        "enumerate" => Some(iterator(with(TUPLE, vec![plain("usize"), item]))),
        "find" | "last" | "max" | "max_by" | "max_by_key" | "min" | "min_by" | "min_by_key"
        | "next" | "next_back" | "next_if" | "nth" | "peek" | "reduce" | "rfind" => {
            Some(option(item))
        }
        "count" => Some(plain("usize")),
        "position" | "rposition" => Some(option(plain("usize"))),
        "all" | "any" => Some(plain("bool")),
        "flatten" => item_of(&item).map(iterator),
        _ => None,
    }
}

/// What a method such as `map` gives, if the closure in it gives `made`.
pub fn of_closure(owner: &Type, method: &str, made: Type) -> Option<Type> {
    let is_iterator = owner.is_one_of(&[ITERATOR]);
    if !is_iterator && !owner.is_one_of(MAYBE) {
        return None;
    }
    match method {
        "map" if is_iterator => Some(iterator(made)),
        "filter_map" if is_iterator => item_of(&made).map(iterator),
        "flat_map" if is_iterator => item_of(&made).map(iterator),
        "find_map" if is_iterator => Some(made),
        "and_then" if !is_iterator => Some(made),
        "map" => {
            // The error stays as it is.
            let others = owner.args.iter().skip(1).cloned();
            let args = std::iter::once(made).chain(others);
            Some(with(&owner.name, args.collect()))
        }
        _ => None,
    }
}

/// The type of an input of a closure, as in `list.iter().map(|item| ..)`. `arg` is which
/// argument of the method the closure is, and `input` which input of the closure we want.
pub fn closure_input(owner: &Type, method: &str, arg: usize, input: usize) -> Option<Type> {
    let first = || owner.args.first().cloned();
    if owner.is_one_of(&[ITERATOR]) {
        let is_item = match method {
            "all" | "any" | "filter" | "filter_map" | "find" | "find_map" | "flat_map"
            | "for_each" | "inspect" | "map" | "map_while" | "max_by_key" | "min_by_key"
            | "partition" | "position" | "skip_while" | "take_while" | "try_for_each" => {
                (arg, input) == (0, 0)
            }
            "max_by" | "min_by" | "reduce" => arg == 0 && input < 2,
            "fold" | "try_fold" => (arg, input) == (1, 1),
            _ => false,
        };
        return is_item.then(first).flatten();
    }
    if owner.is_one_of(MAYBE) {
        let is_value = match method {
            "and_then" | "filter" | "inspect" | "is_none_or" | "is_ok_and" | "is_some_and"
            | "map" => arg == 0,
            "map_or" | "map_or_else" => arg == 1,
            _ => false,
        };
        return (is_value && input == 0).then(first).flatten();
    }
    if owner.is_one_of(MAPS) {
        return (method == "retain" && arg == 0)
            .then(|| owner.args.get(input).cloned())
            .flatten();
    }
    let is_item = match method {
        "dedup_by_key"
        | "retain"
        | "retain_mut"
        | "sort_by_cached_key"
        | "sort_by_key"
        | "sort_unstable_by_key" => (arg, input) == (0, 0),
        "dedup_by" | "sort_by" | "sort_unstable_by" => arg == 0 && input < 2,
        _ => false,
    };
    (is_item && owner.is_one_of(LISTS)).then(first).flatten()
}
