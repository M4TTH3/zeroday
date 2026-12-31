//! What we know about the types of the standard library, and of a few that work like them.
//!
//! This only knows common ones. For the rest the answer is `None`. The search for the type of a
//! value is in [`types`](crate::types).

use crate::same::{Gives, gives};
use crate::ty::{FUTURE, LIST, POINTER, TUPLE, Type, UNKNOWN_ERROR};
use crate::{Kind, Literal, NodeId, Tree, std_io};

/// Anything that a `for` can go through, as `list.iter()` gives. It holds the type of one item.
pub const ITERATOR: &str = "Iterator";

/// Types that every file can use. A library that has its own `Vec` or `Result` means
/// something very similar with it, and nobody makes another `u8`.
pub(crate) const USUAL: &[&str] = &[
    "Box", "Option", "Result", "String", "Vec", "bool", "char", "f32", "f64", "i128", "i16", "i32",
    "i64", "i8", "isize", "str", "u128", "u16", "u32", "u64", "u8", "usize",
];

/// Names that every file can use for a value. Nobody calls something else like that.
const CASES: &[&str] = &["Err", "None", "Ok", "Some"];

/// Types that hold one value, and give it away with `x.0` or `x.into_inner()`.
const WRAPPERS: &[&str] = &[
    "Data",
    "Extension",
    "Form",
    "Json",
    "Path",
    "Query",
    "State",
];

/// Types that stand for the value they hold, as in `store.save()` for an `Arc<Store>`.
const POINTERS: &[&str] = &[
    "Arc", "Box", "Deref", "DerefMut", "Lazy", "LazyCell", "LazyLock", "Pin", "Rc",
];

/// Types that hold one value and lend it out, as in `list.lock()`.
const LOCKS: &[&str] = &["Mutex", "RefCell", "RwLock"];

/// What the locks give.
const GUARDS: &[&str] = &[
    "MutexGuard",
    "OwnedMutexGuard",
    "OwnedRwLockReadGuard",
    "OwnedRwLockWriteGuard",
    "Ref",
    "RefMut",
    "RwLockReadGuard",
    "RwLockWriteGuard",
];

const MAPS: &[&str] = &["BTreeMap", "HashMap", "IndexMap"];
const LISTS: &[&str] = &[
    "BTreeSet",
    "BinaryHeap",
    "HashSet",
    "IndexSet",
    "Vec",
    "VecDeque",
    LIST,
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

/// Whether a type never has the methods of what is in it, as an `Arc<Store>` has. That is so for
/// everything in the standard library that is no pointer.
pub fn stands_for_itself(ty: &Type) -> bool {
    /// These are pointers too, but we do not look through them.
    const OTHERS: &[&str] = &["AssertUnwindSafe", "Cow", "ManuallyDrop", "PeekMut"];

    let is_known = [LISTS, MAPS, MAYBE, NUMBERS, TEXTS]
        .iter()
        .any(|all| ty.is_one_of(all))
        || BUILDERS.iter().any(|(builder, _)| ty.is_one_of(&[builder]));
    let is_std = ty.name.starts_with("std::");
    is_known || is_std && !is_pointer(ty) && !ty.is_one_of(OTHERS)
}

/// Whether a type stands for the value it holds, as an `Arc` does.
pub fn is_pointer(ty: &Type) -> bool {
    ty.is_one_of(POINTERS) || is_guard(ty)
}

fn is_guard(ty: &Type) -> bool {
    // The `Ref<K, V>` of a `DashMap` is another one.
    ty.is_one_of(GUARDS) && ty.args.len() < 2 || ty.name == SWAP_GUARD
}

/// What an `ArcSwap` lends out. It stands for the `Arc` in there.
const SWAP_GUARD: &str = "arc_swap::Guard";

/// What a type of the library `arc_swap` holds, such as an `Arc<Store>` for an `ArcSwap<Store>`.
fn in_a_swap(ty: &Type) -> Option<Type> {
    let first = || ty.args.first().cloned();
    let arc = || first().map(|ty| Type::new("std::sync::Arc", vec![ty]));
    match () {
        () if ty.is_one_of(&["ArcSwap"]) => arc(),
        () if ty.is_one_of(&["ArcSwapOption"]) => arc().map(option),
        () if ty.is_one_of(&["ArcSwapAny"]) => first(),
        () => None,
    }
}

/// Whether this is what `x.lock()` gives if nobody says where the type of `x` comes from. The
/// standard library gives a `Result` with the guard, and others give the guard itself. So here
/// `x.lock()` and `x.lock().unwrap()` are the same.
pub fn is_unclear_guard(ty: &Type) -> bool {
    is_guard(ty) && !ty.name.contains("::")
}

/// Whether a type is one such as `Json(user)`, which gives its value away with `x.0`.
pub fn is_wrapper(ty: &Type) -> bool {
    // `std::path::Path` is no `Path` of a web framework.
    ty.is_one_of(WRAPPERS) && !ty.name.starts_with("std::")
}

/// Whether a name of the standard library stands for another type, as `std::ffi::c_int` does for
/// an `i32`.
pub fn is_alias(name: &str) -> bool {
    let last = name.rsplit("::").next().unwrap_or(name);
    name.starts_with("std::")
        && (last.starts_with(char::is_lowercase)
            || last.starts_with("NonZero")
            || matches!(last, "RawFd" | "RawHandle" | "RawSocket")
            || last.ends_with("Result"))
}

/// Whether two names of the standard library are one type in two modules, such as
/// `std::ffi::OsStr` and `std::ffi::os_str::OsStr`.
pub fn is_same_elsewhere(one: &str, other: &str) -> bool {
    let (Some((outer, one)), Some((inner, other))) =
        (one.rsplit_once("::"), other.rsplit_once("::"))
    else {
        return false;
    };
    one == other && (inner.starts_with(outer) || outer.starts_with(inner))
}

/// Whether `name(..)` makes a type of a library with this full name, as in `Json(user)`.
pub fn is_made_by_its_name(name: &str) -> bool {
    let Some((module, last)) = name.rsplit_once("::") else {
        return WRAPPERS.contains(&name);
    };
    let package = name.split("::").next().unwrap_or(name);
    // The functions of C and Windows have such names too, as in `CloseHandle(file)`.
    let is_of_c = matches!(
        package,
        "libc" | "ntapi" | "winapi" | "windows" | "windows_sys"
    ) || package.ends_with("_sys")
        || module.split("::").any(|part| matches!(part, "ffi" | "sys"));
    // `either::Left` is a case of `Either`.
    let is_type = last.starts_with(char::is_uppercase)
        && last.contains(char::is_lowercase)
        && !last.contains('_')
        && !matches!(last, "Left" | "Right");
    // `Value::Text(x)` is a case of an enum.
    let around = module.rsplit("::").next().unwrap_or(module);
    is_type && !is_of_c && !around.starts_with(char::is_uppercase)
}

/// Whether we know what a type or a case is by its last name, wherever it comes from. `is_alone` is set
/// if there is nothing in front of the name, as in `Vec<u8>`.
pub fn is_usual(last: &str, is_alone: bool) -> bool {
    WRAPPERS.contains(&last) || is_alone && [USUAL, CASES].iter().any(|all| all.contains(&last))
}

/// Whether the `new` of a type gets the value that is in it later, as `Arc::new(store)` does.
pub fn holds_its_input(ty: &Type) -> bool {
    ty.is_one_of(&["Arc", "Box", "Pin", "Rc"]) || ty.is_one_of(LOCKS) || is_wrapper(ty)
}

/// Whether a type is the `ArcSwap` of `arc_swap`.
pub fn is_swap(owner: &str) -> bool {
    Type::plain(owner).is_one_of(&["ArcSwap"])
}

/// What `ArcSwap::from_pointee(store)` or `ArcSwap::new(arc)` gives, if this is what it gets.
pub fn made_swap(owner: &str, function: &str, given: Type) -> Option<Type> {
    let held = match function {
        "from_pointee" => given,
        "from" | "new" if given.is_one_of(&["Arc"]) => given.args.into_iter().next()?,
        _ => return None,
    };
    Some(Type::new(owner, vec![held]))
}

/// Whether this is a trait that everybody can use to make a value, as with `Default::default()`.
/// Then only the code around it knows the type.
pub fn is_trait_that_makes(owner: &str) -> bool {
    let name = owner
        .strip_prefix("std::")
        .map_or(owner, |inner| inner.rsplit("::").next().unwrap_or(inner));
    matches!(
        name,
        "Default" | "From" | "FromIterator" | "FromStr" | "TryFrom"
    )
}

/// Whether a function of a type that we do not know surely gives that type. `Message::decode(x)`
/// does not, because a trait can have it, and then it gives one of your types.
pub fn makes_its_type(function: &str) -> bool {
    // `Value::Text(x)` is a case of an enum.
    let is_case = function.starts_with(char::is_uppercase);
    let is_usual = matches!(function, "builder" | "connect" | "local" | "new" | "open");
    is_case || is_usual || function.starts_with("with_")
}

pub fn is_number(ty: &Type) -> bool {
    NUMBERS.contains(&ty.name.as_str())
}

pub fn option(value: Type) -> Type {
    Type::new("Option", vec![value])
}

fn iterator(item: Type) -> Type {
    Type::new(ITERATOR, vec![item])
}

/// Both parts of a map, as `for (key, value) in map` gets them.
fn entry_of(map: &Type) -> Option<Type> {
    let [key, value] = map.args.get(..2)? else {
        return None;
    };
    let part = |ty: &Type| ty.clone().out_of(map.is_borrowed());
    Some(Type::new(TUPLE, vec![part(key), part(value)]))
}

/// The `T` of an `Option<T>` or `Result<T, E>`.
pub fn opened(ty: &Type) -> Option<Type> {
    if is_unclear_guard(ty) {
        return Some(ty.clone());
    }
    let value = ty.args.first().filter(|_| ty.is_one_of(MAYBE));
    value.filter(|ty| ty.is_known()).cloned()
}

/// Whether what a method of an `Option` or a `Result` gives still has the value that was in
/// there, as after `unwrap` or `map_err`.
pub fn keeps_the_value(method: &str) -> bool {
    // An iterator has an `inspect` too.
    opens(method) || gives(method) == Some(Gives::OtherError) || method == "inspect_err"
}

fn changes_the_error(method: &str) -> bool {
    gives(method) == Some(Gives::OtherError) && method != "ok"
}

/// Whether a method is told which error to give, and does not only add something to it.
pub fn gets_the_error(method: &str) -> bool {
    matches!(method, "map_err" | "ok_or" | "ok_or_else")
}

/// The error of a `Result`, if we know it.
pub fn error_of(ty: &Type) -> Option<Type> {
    match ty.name.as_str() {
        "std::fmt::Result" => return Some(Type::plain("std::fmt::Error")),
        "std::io::Result" => return Some(Type::plain(std_io::ERROR)),
        _ => {}
    }
    let error = ty.args.get(1).filter(|_| ty.is_one_of(&["Result"]));
    error
        .filter(|ty| ty.is_known() && ty.name != UNKNOWN_ERROR)
        .cloned()
}

/// Whether the error of a method depends on what the code around it wants. The one of
/// `text.parse()` is one of yours if that has to give a type of yours.
pub fn has_error_of_result(method: &str) -> bool {
    matches!(
        method,
        "extract" | "extract_parts" | "from_str" | "parse" | "try_from" | "try_into"
    )
}

/// Whether a method takes the value out of an `Option` or a `Result`.
fn opens(method: &str) -> bool {
    matches!(gives(method), Some(Gives::Inside | Gives::InsideOr))
}

/// What a method gives if somebody has to say the type in it, as in `text.parse::<u8>()`.
pub fn around_a_given_type(method: &str) -> Option<&'static str> {
    match method {
        "downcast" | "json" | "parse" => Some("Result"),
        "app_data" | "downcast_mut" | "downcast_ref" => Some("Option"),
        _ => None,
    }
}

/// Whether this makes an `Option` or a `Result` out of a value.
pub fn is_a_case(name: &str) -> bool {
    CASES.contains(&name) && name != "None"
}

/// What `Some(value)` and such give, by the type of the value.
pub fn of_case(name: &str, value: Type) -> Type {
    match name {
        "Some" => option(value),
        "Ok" => Type::new("Result", vec![value, Type::unknown()]),
        _ => Type::new("Result", vec![Type::unknown(), value]),
    }
}

/// The type of a name such as `None` or `u32::MAX`.
pub fn of_constant(name: &str) -> Option<Type> {
    match name.rsplit_once("::") {
        None => (name == "None").then(|| option(Type::unknown()).open()),
        Some((ty, "MAX" | "MIN")) => Some(Type::plain(ty)).filter(is_number),
        Some(("std::time" | "std::time::SystemTime", "UNIX_EPOCH")) => {
            Some(Type::plain("std::time::SystemTime"))
        }
        _ => None,
    }
}

/// What a function gives that makes a new value of a type, by the full name of the type. For a
/// library this is a guess, as some have a `new` that gives a `Result`.
pub fn made(owner: &str, function: &str) -> Option<Type> {
    /// Types with a `new` that can fail.
    const TRIED: &[&str] = &["CString", "Regex", "RegexSet", "Runtime"];
    /// Types that can only be made with the help of the system, and that can fail.
    const OPENED: &[&str] = &[
        "File",
        "TcpListener",
        "TcpStream",
        "UdpSocket",
        "UnixDatagram",
        "UnixListener",
        "UnixStream",
    ];

    let ty = Type::plain(owner);
    let is_std = owner.starts_with("std::");
    // These have the same types as the standard library.
    let is_async = ["async_std::", "tokio::"]
        .iter()
        .any(|start| owner.starts_with(start));
    let is_type = is_number(&ty)
        || owner == "char"
        || owner.rsplit("::").next()?.starts_with(char::is_uppercase);
    if !is_type || is_trait_that_makes(owner) {
        return None;
    }
    match function {
        "from_utf8_lossy" if owner == "String" => {
            Some(Type::new("std::borrow::Cow", vec![Type::plain("str")]))
        }
        "from_utf16" | "from_utf8" if owner == "String" => Some(can_fail(ty)),
        "from_str_radix" if is_number(&ty) => Some(can_fail(ty)),
        "from_be_bytes" | "from_le_bytes" | "from_ne_bytes" if is_number(&ty) => Some(ty),
        "bind" | "connect" | "create" | "create_new" | "open"
            if (is_std || is_async) && ty.is_one_of(OPENED) =>
        {
            let made = std_io::can_fail(ty);
            Some(if is_async { future(made) } else { made })
        }
        "now" if is_std || is_async => Some(ty),
        "new" if matches!(owner, "std::ffi::OsStr" | "std::path::Path") => Some(ty.lent()),
        "new" | "new_in" | "with_prefix" | "with_prefix_in" | "with_suffix" | "with_suffix_in"
            if ty.is_one_of(&["NamedTempFile", "TempDir"]) =>
        {
            Some(std_io::can_fail(ty))
        }
        "new" if ty.is_one_of(TRIED) => Some(can_fail(ty)),
        "new" if owner.starts_with("std::num::NonZero") => Some(option(ty)),
        // The methods of `FromStr` and `TryFrom`.
        "from_str" | "try_from" => Some(can_fail(ty)),
        "default" | "from" | "from_iter" | "new" | "with_capacity" => Some(ty),
        _ => None,
    }
}

/// The type of a task of `tokio`.
const TASK: &str = "tokio::task::JoinHandle";

/// What an `async fn` gives, if `.await` then gives this.
pub fn future(given: Type) -> Type {
    Type::new(FUTURE, vec![given])
}

/// How a function of `tokio` or such runs the closure or the future that it gets.
#[derive(Clone, Copy)]
pub enum Work {
    /// `spawn(future)`.
    Spawn,
    /// `spawn_blocking(closure)`.
    SpawnBlocking,
    /// `timeout(time, future)`.
    Timeout,
    /// `web::block(closure)` of actix.
    Block,
}

/// See [`Work`]. Others have the functions of `tokio` too, as in `rocket::tokio::spawn`.
pub fn work_of(name: &str) -> Option<Work> {
    let (module, function) = name.rsplit_once("::")?;
    let is_in = |wanted: &[&str]| {
        let is_it = |wanted: &&str| {
            let before = module.strip_suffix(*wanted);
            before.is_some_and(|before| before.is_empty() || before.ends_with("::"))
        };
        wanted.iter().any(is_it)
    };
    let is_runtime = || {
        is_in(&["tokio", "tokio::task", "actix_rt", "actix_rt::task"])
            || is_in(&["actix_web::rt", "actix_web::rt::task"])
    };
    match function {
        "spawn" | "spawn_local" if is_runtime() => Some(Work::Spawn),
        "spawn_blocking" if is_runtime() => Some(Work::SpawnBlocking),
        "timeout" | "timeout_at" if is_in(&["tokio::time"]) => Some(Work::Timeout),
        "block" if is_in(&["actix_web::web"]) => Some(Work::Block),
        _ => None,
    }
}

impl Work {
    /// Which argument the closure or the future is.
    pub fn arg(self) -> usize {
        usize::from(matches!(self, Work::Timeout))
    }

    pub fn is_future(self) -> bool {
        matches!(self, Work::Spawn | Work::Timeout)
    }

    /// The type of the call, if `made` comes out of the closure or the future.
    pub fn gives(self, made: Type) -> Type {
        let or = |error| Type::new("Result", vec![made.clone(), Type::plain(error)]);
        match self {
            Work::Spawn | Work::SpawnBlocking => Type::new(TASK, vec![made]),
            Work::Timeout => future(or(TOO_SLOW)),
            Work::Block => future(or(BLOCK_STOPPED)),
        }
    }
}

const TASK_STOPPED: &str = "tokio::task::JoinError";
const TOO_SLOW: &str = "tokio::time::error::Elapsed";
const BLOCK_STOPPED: &str = "actix_web::error::BlockingError";

/// Whether an error only says that some work stopped before it was done, by its full name. It has
/// nothing that the work gives.
pub fn only_says_that_it_stopped(error: &str) -> bool {
    [TASK_STOPPED, TOO_SLOW, BLOCK_STOPPED].contains(&error)
}

/// What `.await` gives for a task of `tokio`, which can also stop before it is done.
pub fn joined(task: &Type) -> Option<Type> {
    let is_task = task.name == TASK || task.name.ends_with("::tokio::task::JoinHandle");
    let made = task.args.first().filter(|_| is_task)?;
    Some(Type::new(
        "Result",
        vec![made.clone(), Type::plain(TASK_STOPPED)],
    ))
}

/// What a method gives if somebody names it with its type, as in `names.map(str::trim)`.
pub fn of_path(owner: &str, method: &str) -> Option<Type> {
    let is_type = matches!(owner, "char" | "str")
        || NUMBERS.contains(&owner)
        || owner.starts_with(char::is_uppercase);
    let known = || of_method(&Type::plain(owner), method, false).or_else(|| of_any(method));
    is_type.then(known).flatten()
}

/// A list or map with this in it, as `HashSet::from([1_u8])` gives.
pub fn with_items(mut ty: Type, item: Type) -> Type {
    if ty.is_one_of(LISTS) {
        ty.args = vec![item];
    } else if ty.is_one_of(MAPS) && item.name == TUPLE {
        ty.args = item.args;
    }
    ty
}

/// What `collect` gives. `wanted` is what the code says about it, such as `Vec<_>`, and `item`
/// is the type of what goes in.
pub fn collected(mut wanted: Type, item: Type) -> Type {
    if !wanted.is_one_of(MAYBE) || !item.is_one_of(MAYBE) {
        return with_missing_items(wanted, item);
    }
    // A list of `Result<u8, Error>` can turn into a `Result<Vec<u8>, Error>`.
    let mut known = item.args.into_iter();
    for (index, part) in wanted.args.iter_mut().enumerate() {
        let (old, Some(item)) = (std::mem::replace(part, Type::unknown()), known.next()) else {
            break;
        };
        *part = match index {
            0 => with_missing_items(old, item),
            _ if old.is_known() => old,
            _ => item,
        };
    }
    wanted
}

fn with_missing_items(ty: Type, item: Type) -> Type {
    match ty.args.is_empty() || ty.is_complete() {
        true => ty,
        false => with_items(ty, item),
    }
}

/// What something gives that can go wrong.
pub fn can_fail(value: Type) -> Type {
    Type::new("Result", vec![value, Type::plain(UNKNOWN_ERROR)])
}

pub fn is_maybe(ty: &Type) -> bool {
    ty.is_one_of(MAYBE) || is_unclear_guard(ty)
}

/// Whether only an `Option` or a `Result` has a method with this name.
pub fn is_for_a_maybe(method: &str) -> bool {
    keeps_the_value(method) || matches!(method, "is_err" | "is_none" | "is_ok" | "is_some")
}

/// What a method gives for all types that have it.
pub fn of_any(method: &str) -> Option<Type> {
    let bytes = || vec![Type::plain("u8")];
    match method {
        "as_str" => Some(Type::plain("str").lent()),
        "to_string" | "to_lowercase" | "to_uppercase" => Some(Type::plain("String")),
        "as_bytes" => Some(Type::new(LIST, bytes()).lent()),
        "into_bytes" => Some(Type::new("Vec", bytes())),
        _ => None,
    }
}

/// Whether all that we know of a value is what somebody can turn it into, as for an
/// `impl Into<Id>`. That can be each type that `Id` has a `From` for.
pub fn is_turned(ty: &Type) -> bool {
    ty.is_one_of(&["Into", "TryInto"])
}

/// The type of what a `for` gets out of a value.
pub fn item_of(ty: &Type) -> Option<Type> {
    let first = || ty.args.first().cloned();
    match ty {
        _ if ty.is_one_of(MAPS) => entry_of(ty),
        // A `&mut Iterator` still gives its items away.
        _ if ty.is_one_of(&[ITERATOR]) => first(),
        _ if ty.is_one_of(LISTS) || ty.is_one_of(&["Option"]) => {
            first().map(|item| item.out_of(ty.is_borrowed()))
        }
        _ => None,
    }
}

/// The method that says what an operator gives, as with `impl Add for Money`. `None` if it always
/// gives a `bool`.
pub fn binary_operator(op: &str) -> Option<&'static str> {
    match op {
        "%" => Some("rem"),
        "&" => Some("bitand"),
        "*" => Some("mul"),
        "+" => Some("add"),
        "-" => Some("sub"),
        "/" => Some("div"),
        "<<" => Some("shl"),
        ">>" => Some("shr"),
        "^" => Some("bitxor"),
        "|" => Some("bitor"),
        _ => None,
    }
}

/// The same for an operator in front of a value.
pub fn unary_operator(op: &str) -> Option<&'static str> {
    match op {
        "!" => Some("not"),
        "*" => Some("deref"),
        "-" => Some("neg"),
        _ => None,
    }
}

/// The method that an operator stands for, what it is used on, and what is on its right. That is
/// `("add", a, Some(b))` for `a + b`.
pub fn operator(tree: &Tree, node: NodeId) -> Option<(&'static str, NodeId, Option<NodeId>)> {
    match *tree.kind(node) {
        Kind::Binary { op, left, right } => {
            Some((binary_operator(tree.text(op))?, left, Some(right)))
        }
        Kind::Unary { op, value } => Some((unary_operator(tree.text(op))?, value, None)),
        Kind::Index { of, index } => Some(("index", of, Some(index))),
        _ => None,
    }
}

/// Whether this is a number that does not say its type, such as `1`, `-0.5` or `60 * 60`.
pub fn is_plain_number(tree: &Tree, node: NodeId) -> bool {
    plain_number(tree, node).is_some()
}

/// The same for a number that has to be an `f32` or `f64`, such as `0.5` or `2 * 1e3`.
pub fn is_plain_fraction(tree: &Tree, node: NodeId) -> bool {
    plain_number(tree, node) == Some(true)
}

/// Whether a plain number has to be an `f32` or `f64`. `None` if it is something else.
fn plain_number(tree: &Tree, node: NodeId) -> Option<bool> {
    /// Nobody writes a number with more parts.
    const MAX_PARTS: usize = 50;

    let mut has_fraction = false;
    let mut todo = vec![node];
    for _ in 0..MAX_PARTS {
        let Some(node) = todo.pop() else {
            return Some(has_fraction);
        };
        match *tree.kind(node) {
            Kind::Unary { op, value } if tree.text(op) == "-" => todo.push(value),
            Kind::Binary { op, left, right }
                if binary_operator(tree.text(op)).is_some()
                    && !matches!(tree.text(op), "<<" | ">>") =>
            {
                todo.extend([left, right]);
            }
            Kind::Literal(Literal::Number) => {
                let text = tree.text(tree.node(node).span);
                if type_of_number(text).is_some() {
                    return None;
                }
                has_fraction |= is_fraction(text);
            }
            _ => return None,
        }
    }
    None
}

/// The type that a number says itself, such as the `u8` in `1_u8`.
pub fn type_of_number(text: &str) -> Option<Type> {
    let start = text
        .rfind(['f', 'i', 'u'])
        .filter(|_| !text.starts_with("0x"))?;
    Some(Type::plain(&text[start..])).filter(is_number)
}

/// Whether a plain number such as `0.5` or `1e3` has to be an `f32` or `f64`.
pub fn is_fraction(text: &str) -> bool {
    !text.starts_with("0x") && text.contains(['.', 'e', 'E'])
}

/// The trait and the method that a comparison stands for, and what is on both sides. That is
/// `("PartialEq", "eq", a, b)` for `a != b`.
pub fn comparison(
    tree: &Tree,
    node: NodeId,
) -> Option<(&'static str, &'static str, NodeId, NodeId)> {
    let Kind::Binary { op, left, right } = *tree.kind(node) else {
        return None;
    };
    let (interface, method) = match tree.text(op) {
        "==" | "!=" => ("PartialEq", "eq"),
        "<" | "<=" | ">" | ">=" => ("PartialOrd", "partial_cmp"),
        _ => return None,
    };
    Some((interface, method, left, right))
}

/// Whether this is what `1..2` gives, or a type for it that somebody wrote.
pub fn is_range(ty: &Type) -> bool {
    ty.is_one_of(&[
        ITERATOR,
        "Range",
        "RangeFrom",
        "RangeFull",
        "RangeInclusive",
        "RangeTo",
        "RangeToInclusive",
    ])
}

/// The type of a part of a text or list, as in `list[1..]`.
fn range_of(ty: &Type) -> Type {
    match ty {
        _ if ty.is_one_of(&["Vec"]) => Type::new(LIST, ty.args.clone()),
        _ if ty.is_one_of(&["String"]) => Type::plain("str"),
        // Something of a library, such as `Bytes`.
        _ => ty.clone(),
    }
}

/// What `list[index]` gives.
pub fn at_index(ty: &Type, is_range: bool) -> Option<Type> {
    match ty {
        _ if ty.is_one_of(MAPS) => ty.args.get(1).cloned(),
        _ if is_range => Some(range_of(ty)),
        _ if ty.is_one_of(&["Vec", "VecDeque", LIST]) => ty.args.first().cloned(),
        _ => None,
    }
}

/// What `owner.clone()` gives. Nobody can clone a `str`, so of a `&str` it is one more `&str`.
fn cloned(owner: Type) -> Type {
    match owner.name.as_str() {
        "str" | "std::ffi::CStr" | "std::ffi::OsStr" | "std::path::Path" => owner,
        _ => owner.pointed(),
    }
}

/// What a method of a standard type gives. `is_range` is set for `list.get(1..2)`.
pub fn of_method(owner: &Type, method: &str, is_range: bool) -> Option<Type> {
    let is_same = BUILDERS
        .iter()
        .any(|(name, methods)| owner.is_one_of(&[name]) && methods.contains(&method));
    if is_same {
        // The one of `clap` gives itself away, and all others lend themselves.
        let owner = owner.clone();
        return Some(match owner.name.starts_with("clap::") {
            true => owner.owned(),
            false => owner.owned().lent(),
        });
    }
    let first = || owner.args.first().cloned();
    let first_lent = || first().map(Type::lent);
    if matches!(method, "cloned" | "copied")
        && let [item] = &owner.args[..]
    {
        return Some(Type::new(&owner.name, vec![item.clone().pointed()]));
    }
    if method == "clone" && !is_guard(owner) {
        return Some(cloned(owner.clone()));
    }
    if owner.is_one_of(MAYBE) {
        return of_maybe(owner, method);
    }
    if owner.is_one_of(&["Pin"]) {
        return match method {
            "as_mut" | "as_ref" => Some(owner.clone()),
            "get_mut" | "get_ref" | "get_unchecked_mut" => first_lent(),
            _ => None,
        };
    }
    // A guard has no `as_ref`, so there it is the one of what is in it.
    if owner.is_one_of(&["Arc", "Box", "Rc"]) && matches!(method, "as_mut" | "as_ref") {
        return first_lent();
    }
    if is_unclear_guard(owner) && opens(method) {
        return opened(owner);
    }
    if owner.is_one_of(LOCKS) {
        return of_lock(owner, method);
    }
    if owner.is_one_of(&["OnceCell", "OnceLock"]) {
        return of_once(first_lent()?, method);
    }
    if let Some(held) = in_a_swap(owner) {
        return of_swap(held, method);
    }
    if owner.name == FUTURE {
        return (gives(method) == Some(Gives::Around)).then(|| owner.clone());
    }
    if is_wrapper(owner) {
        return (method == "into_inner").then(first).flatten();
    }
    if owner.is_one_of(&[ITERATOR]) {
        return of_iterator(first()?, method);
    }
    let has_items = owner.is_one_of(MAPS) || owner.is_one_of(LISTS);
    if has_items || owner.is_one_of(TEXTS) {
        match method {
            "capacity" | "len" => return Some(Type::plain("usize")),
            "contains" | "contains_key" | "ends_with" | "is_empty" | "starts_with" => {
                return Some(Type::plain("bool"));
            }
            _ => {}
        }
    }
    if has_items {
        return of_collection(owner, method, is_range);
    }
    if owner.is_one_of(&["Entry"]) {
        let is_value = matches!(method, "or_default" | "or_insert" | "or_insert_with");
        let value = owner.args.get(1).filter(|_| is_value);
        return value.map(|ty| ty.clone().lent());
    }
    if owner.is_one_of(TEXTS) {
        return of_text(method);
    }
    if owner.name == "char" {
        return of_letter(method);
    }
    if owner.name == "std::path::Path" {
        return match method {
            "strip_prefix" => Some(can_fail(owner.clone().owned().lent())),
            "to_owned" | "to_path_buf" => Some(Type::plain("std::path::PathBuf")),
            _ => None,
        };
    }
    if is_any_value(owner) {
        return of_any_value(owner, method);
    }
    if is_number(owner) {
        return of_number(owner, method);
    }
    if owner.name == POINTER {
        return of_pointer(owner, method);
    }
    std_io::of_method(owner, method)
}

/// The same for a list or a map.
fn of_collection(owner: &Type, method: &str, is_range: bool) -> Option<Type> {
    let first = || owner.args.first().cloned();
    let first_lent = || first().map(Type::lent);
    match method {
        "drain" => return item_of(&owner.clone().owned()).map(iterator),
        "split_off" => return Some(owner.clone().owned()),
        "into_iter" => return item_of(owner).map(iterator),
        "iter" | "iter_mut" => return item_of(&owner.clone().lent()).map(iterator),
        "to_vec" => return Some(Type::new("Vec", owner.args.clone())),
        "to_owned" if owner.name != LIST => return Some(owner.clone()),
        "to_owned" => return Some(Type::new("Vec", owner.args.clone())),
        _ => {}
    }
    if owner.is_one_of(MAPS) {
        let value = || owner.args.get(1).cloned();
        let value_lent = || value().map(Type::lent);
        return match method {
            "get" | "get_mut" => value_lent().map(option),
            "insert" | "remove" => value().map(option),
            "into_keys" => first().map(iterator),
            "keys" => first_lent().map(iterator),
            "into_values" => value().map(iterator),
            "values" | "values_mut" => value_lent().map(iterator),
            "entry" => Some(Type::new("Entry", owner.args.clone())),
            _ => None,
        };
    }
    let part = || range_of(owner).lent();
    match method {
        "as_mut_slice" | "as_slice" if owner.is_one_of(&["Vec"]) => Some(part()),
        "chunks" | "chunks_exact" | "chunks_mut" | "rchunks" | "windows" => Some(iterator(part())),
        "split_at" | "split_at_mut" => Some(Type::new(TUPLE, vec![part(), part()])),
        "split_first" | "split_last" => Some(option(Type::new(TUPLE, vec![first_lent()?, part()]))),
        "get" | "get_mut" if is_range => Some(option(part())),
        "back" | "back_mut" | "first" | "first_mut" | "front" | "front_mut" | "get" | "get_mut"
        | "last" | "last_mut" | "peek" => first_lent().map(option),
        "pop" | "pop_back" | "pop_first" | "pop_front" | "pop_last" => first().map(option),
        "remove" | "swap_remove" if owner.is_one_of(&["Vec"]) => first(),
        "remove" if owner.is_one_of(&["VecDeque"]) => first().map(option),
        "insert" | "remove" if owner.is_one_of(&["BTreeSet", "HashSet"]) => {
            Some(Type::plain("bool"))
        }
        _ => None,
    }
}

/// What a method of a `OnceLock` gives, if this is what it lends out.
fn of_once(lent: Type, method: &str) -> Option<Type> {
    match method {
        "get_or_init" => Some(lent),
        "get" => Some(option(lent)),
        "get_or_try_init" => Some(can_fail(lent)),
        _ => None,
    }
}

/// What a method of an `ArcSwap` gives, see [`in_a_swap`].
fn of_swap(held: Type, method: &str) -> Option<Type> {
    match method {
        "load" => Some(Type::new(SWAP_GUARD, vec![held])),
        "into_inner" | "load_full" | "swap" => Some(held),
        _ => None,
    }
}

/// What a method of a lock such as `Mutex` gives.
fn of_lock(owner: &Type, method: &str) -> Option<Type> {
    let (module, lock) = owner.name.rsplit_once("::").unwrap_or(("", &owner.name));
    let is_try = method.starts_with("try_");
    let is_blocking = method.starts_with("blocking_");
    let action = method.trim_start_matches("try_");
    let action = action.trim_start_matches("blocking_");
    let guard = match (lock, action) {
        ("Mutex", "lock") => "MutexGuard",
        ("Mutex", "lock_owned") => "OwnedMutexGuard",
        ("RefCell", "borrow") => "Ref",
        ("RefCell", "borrow_mut") => "RefMut",
        ("RwLock", "read") => "RwLockReadGuard",
        ("RwLock", "read_owned") => "OwnedRwLockReadGuard",
        ("RwLock", "write") => "RwLockWriteGuard",
        ("RwLock", "write_owned") => "OwnedRwLockWriteGuard",
        // There is no guard if nobody else can have the lock.
        (_, "get_mut" | "into_inner") => "",
        _ => return None,
    };
    let made = match guard {
        "" if method == "get_mut" => owner.args.first()?.clone().lent(),
        "" => owner.args.first()?.clone(),
        _ if module.is_empty() => Type::new(guard, owner.args.clone()),
        _ => Type::new(format!("{module}::{guard}"), owner.args.clone()),
    };
    match module.split("::").next().unwrap_or_default() {
        "" | "std" if lock == "RefCell" => Some(if is_try { can_fail(made) } else { made }),
        "std" => Some(can_fail(made)),
        "tokio" if is_try => Some(can_fail(made)),
        "async_lock" | "async_std" | "futures" | "futures_util" | "parking_lot" | "spin"
            if is_try =>
        {
            Some(option(made))
        }
        "parking_lot" | "spin" => Some(made),
        "async_lock" | "async_std" | "futures" | "futures_util" | "tokio" => {
            let is_future = !is_blocking && !guard.is_empty();
            Some(if is_future { future(made) } else { made })
        }
        // Another one can give a `Result` or not.
        _ => (!guard.is_empty()).then(|| Type::new(guard, owner.args.clone())),
    }
}

fn of_text(method: &str) -> Option<Type> {
    let text = || Type::plain("str").lent();
    match method {
        "eq_ignore_ascii_case" | "is_ascii" | "is_char_boundary" => Some(Type::plain("bool")),
        "trim" | "trim_end" | "trim_end_matches" | "trim_matches" | "trim_start"
        | "trim_start_matches" => Some(text()),
        "into_owned" | "repeat" | "replace" | "replacen" | "split_off" | "to_ascii_lowercase"
        | "to_ascii_uppercase" | "to_owned" => Some(Type::plain("String")),
        "strip_prefix" | "strip_suffix" => Some(option(text())),
        "rsplit_once" | "split_once" => Some(option(Type::new(TUPLE, vec![text(), text()]))),
        "find" | "rfind" => Some(option(Type::plain("usize"))),
        "bytes" => Some(iterator(Type::plain("u8"))),
        "chars" => Some(iterator(Type::plain("char"))),
        "char_indices" => Some(iterator(Type::new(
            TUPLE,
            vec![Type::plain("usize"), Type::plain("char")],
        ))),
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

/// The same for a number. The whole numbers and the others do not have the same methods.
fn of_number(owner: &Type, method: &str) -> Option<Type> {
    let same = || Some(owner.clone().owned());
    let name = owner.name.as_str();
    match method {
        "clamp" | "div_euclid" | "max" | "midpoint" | "min" | "rem_euclid" | "signum" => {
            return same();
        }
        "abs" if !name.starts_with('u') => return same(),
        "to_be_bytes" | "to_le_bytes" | "to_ne_bytes" => {
            return Some(Type::new(LIST, vec![Type::plain("u8")]));
        }
        "is_negative" | "is_positive" | "is_power_of_two" => return Some(Type::plain("bool")),
        _ => {}
    }
    match name {
        "f32" | "f64" => of_float(owner, method),
        _ => of_whole_number(owner, method),
    }
}

fn of_float(owner: &Type, method: &str) -> Option<Type> {
    let same = || owner.clone().owned();
    match method {
        "acos" | "acosh" | "asin" | "asinh" | "atan" | "atan2" | "atanh" | "cbrt" | "ceil"
        | "copysign" | "cos" | "cosh" | "exp" | "exp2" | "exp_m1" | "floor" | "fract" | "hypot"
        | "ln" | "ln_1p" | "log" | "log10" | "log2" | "mul_add" | "powf" | "powi" | "recip"
        | "round" | "round_ties_even" | "sin" | "sinh" | "sqrt" | "tan" | "tanh" | "to_degrees"
        | "to_radians" | "trunc" => Some(same()),
        "sin_cos" => Some(Type::new(TUPLE, vec![same(), same()])),
        // `0.5` can still be both.
        "to_bits" if owner.is_open() => None,
        "to_bits" if owner.name == "f32" => Some(Type::plain("u32")),
        "to_bits" => Some(Type::plain("u64")),
        "is_finite" | "is_infinite" | "is_nan" | "is_normal" | "is_sign_negative"
        | "is_sign_positive" => Some(Type::plain("bool")),
        _ => None,
    }
}

fn of_whole_number(owner: &Type, method: &str) -> Option<Type> {
    let same = || owner.clone().owned();
    // These say something about its digits.
    let digits = method.strip_prefix("checked_").unwrap_or(method);
    if matches!(
        digits,
        "count_ones"
            | "count_zeros"
            | "ilog"
            | "ilog10"
            | "ilog2"
            | "leading_ones"
            | "leading_zeros"
            | "trailing_ones"
            | "trailing_zeros"
    ) {
        let count = Type::plain("u32");
        return Some(if digits == method {
            count
        } else {
            option(count)
        });
    }
    match method {
        "abs_diff" | "unsigned_abs" => Some(Type::plain(&format!(
            "u{}",
            owner.name.trim_start_matches(['i', 'u'])
        ))),
        "div_ceil" | "isqrt" | "next_multiple_of" | "next_power_of_two" | "pow"
        | "reverse_bits" | "rotate_left" | "rotate_right" | "swap_bytes" | "to_be" | "to_le" => {
            Some(same())
        }
        "checked_signed_diff" => None,
        _ if method.starts_with("checked_") => Some(option(same())),
        _ if method.starts_with("overflowing_") => {
            Some(Type::new(TUPLE, vec![same(), Type::plain("bool")]))
        }
        _ if method.starts_with("saturating_") || method.starts_with("wrapping_") => Some(same()),
        _ => None,
    }
}

/// The same for a `*const T`.
fn of_pointer(owner: &Type, method: &str) -> Option<Type> {
    match method {
        "add" | "byte_add" | "byte_sub" | "offset" | "sub" | "wrapping_add" | "wrapping_offset"
        | "wrapping_sub" => Some(owner.clone().owned()),
        "is_null" => Some(Type::plain("bool")),
        _ => None,
    }
}

/// The same for a `char`.
fn of_letter(method: &str) -> Option<Type> {
    let letter = Type::plain("char");
    match method {
        // One letter can turn into several, as `ß` does.
        "to_lowercase" | "to_uppercase" => Some(iterator(letter)),
        "to_ascii_lowercase" | "to_ascii_uppercase" => Some(letter),
        "to_digit" => Some(option(Type::plain("u32"))),
        "len_utf16" | "len_utf8" => Some(Type::plain("usize")),
        _ => None,
    }
}

/// Whether this is a `serde_json::Value` or the like, which can be a text, a number or more.
fn is_any_value(ty: &Type) -> bool {
    let package = ty.name.split("::").next().unwrap_or_default();
    ty.is_one_of(&["Value"]) && matches!(package, "serde_json" | "serde_yaml" | "toml")
}

/// So `value.as_str()` only gives something if it is a text.
fn of_any_value(owner: &Type, method: &str) -> Option<Type> {
    let given = match method {
        "as_str" => Type::plain("str").lent(),
        "as_array" => Type::new("Vec", vec![owner.clone().owned()]).lent(),
        "as_bool" => Type::plain("bool"),
        "as_f64" | "as_float" => Type::plain("f64"),
        "as_i64" | "as_integer" => Type::plain("i64"),
        "as_u64" => Type::plain("u64"),
        "get" | "get_mut" | "pointer" => owner.clone().owned().lent(),
        _ => return None,
    };
    Some(option(given))
}

/// What the `Deref` of a type gives. If we do not know that, it is still the same type, because
/// that finds the methods it has through its `Deref`.
pub fn deref_of(ty: Type) -> Type {
    match ty {
        // For an `Option<&mut Vec<u8>>`, that is the `Vec` behind the `&mut`.
        _ if ty.is_borrowed() != Some(false) => ty.pointed(),
        _ if ty.is_one_of(&["Vec"]) => Type::new(LIST, ty.args),
        _ if ty.is_one_of(&["String"]) => Type::plain("str"),
        _ if ty.is_one_of(&["PathBuf"]) => Type::plain("std::path::Path"),
        _ if is_pointer(&ty) => ty.args.into_iter().next().unwrap_or_else(Type::unknown),
        _ => ty,
    }
}

fn of_maybe(owner: &Type, method: &str) -> Option<Type> {
    let is_option = owner.is_one_of(&["Option"]);
    match method {
        _ if opens(method) => opened(owner),
        _ if changes_the_error(method) => Some(can_fail(owner.args.first()?.clone())),
        "ok" => owner.args.first().cloned().map(option),
        "expect_err" | "unwrap_err" => error_of(owner),
        "err" => error_of(owner).map(option),
        "inspect" | "inspect_err" => Some(owner.clone()),
        "as_deref" | "as_deref_mut" => {
            let mut args = owner.args.iter().cloned();
            let value = deref_of(args.next()?).lent();
            let error = args.map(Type::lent);
            Some(Type::new(
                &owner.name,
                std::iter::once(value).chain(error).collect(),
            ))
        }
        "as_mut" | "as_ref" => {
            let args = owner.args.iter().map(|ty| ty.clone().lent());
            Some(Type::new(&owner.name, args.collect()))
        }
        "is_err" | "is_err_and" | "is_none" | "is_none_or" | "is_ok" | "is_ok_and" | "is_some"
        | "is_some_and" => Some(Type::plain("bool")),
        "filter" | "or" | "or_else" | "replace" | "take" if is_option => {
            Some(owner.clone().owned())
        }
        // Both errors of a `Result` in a `Result` are the same.
        "flatten" => {
            let inner = owner.args.first().filter(|ty| ty.is_known()).cloned();
            match error_of(owner) {
                Some(error) if inner.as_ref().is_none_or(|ty| error_of(ty).is_none()) => {
                    let inner = inner.filter(|ty| ty.is_one_of(&["Result"]));
                    let value = inner.and_then(|ty| ty.args.into_iter().next());
                    Some(Type::new(
                        &owner.name,
                        vec![value.unwrap_or_else(Type::unknown), error],
                    ))
                }
                _ => inner,
            }
        }
        "into_iter" => owner.args.first().cloned().map(iterator),
        "iter" | "iter_mut" => Some(iterator(owner.args.first()?.clone().lent())),
        _ => None,
    }
}

fn of_iterator(item: Type, method: &str) -> Option<Type> {
    match method {
        "by_ref" | "chain" | "cycle" | "filter" | "fuse" | "inspect" | "into_iter" | "peekable"
        | "rev" | "skip" | "skip_while" | "step_by" | "take" | "take_while" => Some(iterator(item)),
        "enumerate" => Some(iterator(Type::new(TUPLE, vec![Type::plain("usize"), item]))),
        "find" | "last" | "max" | "max_by" | "max_by_key" | "min" | "min_by" | "min_by_key"
        | "next" | "next_back" | "next_if" | "nth" | "reduce" | "rfind" => Some(option(item)),
        "peek" | "peek_mut" => Some(option(item.lent())),
        "count" => Some(Type::plain("usize")),
        "position" | "rposition" => Some(option(Type::plain("usize"))),
        "all" | "any" => Some(Type::plain("bool")),
        "flatten" => item_of(&item).map(iterator),
        _ => None,
    }
}

/// Whether [`of_closure`] knows what a method does with the closure it gets.
pub fn uses_closure(owner: &Type, method: &str) -> bool {
    match method {
        "map" => owner.is_one_of(&[ITERATOR]) || owner.is_one_of(MAYBE) || owner.name == FUTURE,
        "filter_map" | "find_map" | "flat_map" => owner.is_one_of(&[ITERATOR]),
        "and_then" => owner.is_one_of(MAYBE),
        _ => false,
    }
}

/// What a method such as `map` gives, if the closure in it gives `made`.
pub fn of_closure(owner: &Type, method: &str, made: Type) -> Option<Type> {
    let is_iterator = owner.is_one_of(&[ITERATOR]);
    match method {
        "map" if is_iterator => Some(iterator(made)),
        "map" if owner.name == FUTURE => Some(future(made)),
        "filter_map" | "flat_map" => item_of(&made).map(iterator),
        "and_then" | "find_map" => Some(made),
        "map" => {
            // The error stays as it is.
            let others = owner.args.iter().skip(1).cloned();
            let args = std::iter::once(made).chain(others);
            Some(Type::new(&owner.name, args.collect()))
        }
        _ => None,
    }
}

/// The type of an input of a closure, as in `list.iter().map(|item| ..)`. `arg` is which
/// argument of the method the closure is, and `input` which input of the closure we want.
pub fn closure_input(owner: &Type, method: &str, arg: usize, input: usize) -> Option<Type> {
    /// Methods with a closure that only gets to look at an item.
    const LENDS: &[&str] = &[
        "filter",
        "find",
        "inspect",
        "inspect_err",
        "max_by",
        "max_by_key",
        "min_by",
        "min_by_key",
        "partition",
        "skip_while",
        "take_while",
    ];

    let first = || {
        let item = owner.args.first().cloned();
        let is_lent = LENDS.contains(&method) || owner.is_one_of(LISTS);
        item.map(|item| if is_lent { item.lent() } else { item })
    };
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
    if owner.name == FUTURE {
        return (method == "map" && (arg, input) == (0, 0))
            .then(first)
            .flatten();
    }
    if owner.is_one_of(MAYBE) {
        // For an `Option`, these get a closure without an input.
        let is_error = matches!(
            (method, arg),
            ("inspect_err" | "map_err" | "or_else" | "unwrap_or_else", 0) | ("map_or_else", 0)
        );
        if is_error {
            return error_of(owner).filter(|_| input == 0);
        }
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
            .then(|| Some(owner.args.get(input)?.clone().lent()))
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
