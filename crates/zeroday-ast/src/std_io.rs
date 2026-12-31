//! What the methods of `std::fmt`, `std::io` and `std::process` give, and the same for `tokio`.

use crate::std_types::{future, option};
use crate::ty::{LIST, TUPLE, Type};

/// Where something is that somebody can read or write.
const MODULES: &[&str] = &[
    "std::fs",
    "std::io",
    "std::net",
    "std::os::unix::net",
    "std::process",
    "tokio::fs",
    "tokio::io",
    "tokio::net",
    "tokio::process",
];

/// What has the methods of `Read`, `Write`, `BufRead` or `Seek`. Code that compiles only uses
/// those that a type has, so this does not tell them apart.
const STREAMS: &[&str] = &[
    "AsyncBufRead",
    "AsyncBufReadExt",
    "AsyncRead",
    "AsyncReadExt",
    "AsyncSeek",
    "AsyncSeekExt",
    "AsyncWrite",
    "AsyncWriteExt",
    "BufRead",
    "BufReader",
    "BufWriter",
    "Chain",
    "ChildStderr",
    "ChildStdin",
    "ChildStdout",
    "Cursor",
    "Empty",
    "File",
    "LineWriter",
    "Read",
    "Repeat",
    "Seek",
    "Sink",
    "Stderr",
    "StderrLock",
    "Stdin",
    "StdinLock",
    "Stdout",
    "StdoutLock",
    "Take",
    "TcpStream",
    "UnixStream",
    "Write",
];

/// The usual name of what `use std::io::prelude::*` brings, such as `std::io::Read`.
pub fn from_prelude(name: &str) -> Option<String> {
    let last = name.strip_prefix("std::io::prelude::")?;
    matches!(last, "BufRead" | "Read" | "Seek" | "Write").then(|| format!("std::io::{last}"))
}

/// The error of everything in `std::fs`, `std::io`, `std::net` and `std::process`.
pub const ERROR: &str = "std::io::Error";

pub fn can_fail(value: Type) -> Type {
    Type::new("Result", vec![value, Type::plain(ERROR)])
}

fn unit() -> Type {
    Type::new(TUPLE, Vec::new())
}

fn number(name: &str) -> Type {
    Type::plain(name)
}

/// What a method of one of these types gives.
pub fn of_method(owner: &Type, method: &str) -> Option<Type> {
    of_trait(&owner.name, owner, method)
}

/// The same for a method of the trait `name`, which `owner` has. That is `std::io::Read` for the
/// `R` in `fn f<R: Read>(from: R)`.
pub fn of_trait(name: &str, owner: &Type, method: &str) -> Option<Type> {
    let usual = from_prelude(name);
    let (module, last) = usual.as_deref().unwrap_or(name).rsplit_once("::")?;
    if module == "std::fmt" {
        return of_format(last, method);
    }
    if !MODULES.contains(&module) {
        return None;
    }
    let is_async = module.starts_with("tokio::");
    match last {
        "Child" | "Command" | "ExitStatus" => of_process(last, method, is_async),
        "Metadata" => of_metadata(method),
        "OpenOptions" if method == "open" => {
            let file = can_fail(Type::plain(&format!("{module}::File")));
            Some(if is_async { future(file) } else { file })
        }
        _ if STREAMS.contains(&last) => of_stream(last, owner, method, is_async),
        _ => None,
    }
}

fn of_format(last: &str, method: &str) -> Option<Type> {
    let helper = match method {
        "debug_list" => "DebugList",
        "debug_map" => "DebugMap",
        "debug_set" => "DebugSet",
        "debug_struct" => "DebugStruct",
        "debug_tuple" => "DebugTuple",
        _ => "",
    };
    let done = || {
        let error = Type::plain("std::fmt::Error");
        Some(Type::new("Result", vec![unit(), error]))
    };
    match (last, method) {
        ("Formatter", _) if !helper.is_empty() => Some(Type::plain(&format!("std::fmt::{helper}"))),
        ("Formatter", "pad" | "pad_integral" | "write_fmt" | "write_str") => done(),
        ("Formatter", "alternate" | "sign_minus" | "sign_plus") => Some(Type::plain("bool")),
        ("Formatter", "precision" | "width") => Some(option(number("usize"))),
        ("Write", "write_char" | "write_fmt" | "write_str") => done(),
        ("DebugList" | "DebugMap" | "DebugSet" | "DebugStruct" | "DebugTuple", _) => match method {
            "finish" | "finish_non_exhaustive" => done(),
            "entries" | "entry" | "field" | "key" | "value" => {
                Some(Type::plain(&format!("std::fmt::{last}")).lent())
            }
            _ => None,
        },
        _ => None,
    }
}

fn of_process(last: &str, method: &str, is_async: bool) -> Option<Type> {
    let module = if is_async { "tokio" } else { "std" };
    let status = || Type::plain("std::process::ExitStatus");
    let output = || Type::plain("std::process::Output");
    let (given, is_now) = match (last, method) {
        ("Command", "spawn") => (Type::plain(&format!("{module}::process::Child")), true),
        ("Command", "output") | ("Child", "wait_with_output") => (output(), false),
        ("Command", "status") | ("Child", "wait") => (status(), false),
        ("Child", "try_wait") => (option(status()), true),
        ("Child", "kill") => (unit(), false),
        ("Child", "start_kill") => (unit(), true),
        // A task of `tokio` forgets the number when the program is done.
        ("Child", "id") if is_async => return Some(option(number("u32"))),
        ("Child", "id") => return Some(number("u32")),
        ("ExitStatus", "success") => return Some(Type::plain("bool")),
        ("ExitStatus", "code") => return Some(option(number("i32"))),
        _ => return None,
    };
    let given = can_fail(given);
    Some(if is_async && !is_now {
        future(given)
    } else {
        given
    })
}

fn of_metadata(method: &str) -> Option<Type> {
    match method {
        "len" => Some(number("u64")),
        "is_dir" | "is_file" | "is_symlink" => Some(Type::plain("bool")),
        "accessed" | "created" | "modified" => Some(can_fail(Type::plain("std::time::SystemTime"))),
        _ => None,
    }
}

fn of_stream(last: &str, owner: &Type, method: &str, is_async: bool) -> Option<Type> {
    let bytes = || vec![number("u8")];
    let given = match method {
        "read" | "read_line" | "read_to_end" | "read_to_string" | "read_until"
        | "read_vectored" | "skip_until" | "write" | "write_vectored" => number("usize"),
        "read_buf" | "read_exact" | "write_buf" if is_async => number("usize"),
        "rewind" if is_async => number("u64"),
        "flush" | "read_exact" | "rewind" | "seek_relative" | "shutdown" | "write_all"
        | "write_all_buf" | "write_fmt" => unit(),
        "seek" | "stream_position" => number("u64"),
        "fill_buf" => Type::new(LIST, bytes()).lent(),
        "set_len" | "set_permissions" | "sync_all" | "sync_data" if last == "File" => unit(),
        "metadata" if last == "File" => Type::plain("std::fs::Metadata"),
        "try_clone" if last == "File" || !is_async => owner.clone().owned(),
        _ => return of_part(last, owner, method, is_async),
    };
    let given = can_fail(given);
    Some(if is_async { future(given) } else { given })
}

/// What a method gives that does not read or write yet.
fn of_part(last: &str, owner: &Type, method: &str, is_async: bool) -> Option<Type> {
    let inner = || owner.args.first().cloned();
    let library = if is_async { "tokio" } else { "std" };
    let each = |item| Some(Type::new("Iterator", vec![can_fail(item)]));
    match (last, method) {
        ("Cursor", "position") | ("Take", "limit") => Some(number("u64")),
        ("BufReader" | "Take", "into_inner") => inner(),
        ("BufReader" | "Take", "get_mut" | "get_ref") => inner().map(Type::lent),
        ("Stderr" | "Stdin" | "Stdout", "lock") => {
            Some(Type::plain(&format!("std::io::{last}Lock")))
        }
        (_, "take") => Some(Type::new(
            format!("{library}::io::Take"),
            vec![owner.clone()],
        )),
        (_, "by_ref") => Some(owner.clone().owned().lent()),
        (_, "bytes") if !is_async => each(number("u8")),
        (_, "lines") if !is_async => each(Type::plain("String")),
        (_, "split") if !is_async => each(Type::new("Vec", vec![number("u8")])),
        _ => None,
    }
}

/// What a function of `std::fs` or `tokio::fs` gives. They have the same names.
fn of_files(name: &str) -> Option<Type> {
    let (library, function) = name.split_once("::fs::")?;
    let given = match function {
        "canonicalize" | "read_link" => Type::plain("std::path::PathBuf"),
        "copy" => number("u64"),
        "create_dir" | "create_dir_all" | "hard_link" | "remove_dir" | "remove_dir_all"
        | "remove_file" | "rename" | "set_permissions" | "write" => unit(),
        "metadata" | "symlink_metadata" => Type::plain("std::fs::Metadata"),
        "read" => Type::new("Vec", vec![number("u8")]),
        "read_dir" => Type::plain(&format!("{library}::fs::ReadDir")),
        "read_to_string" => Type::plain("String"),
        _ => return None,
    };
    match library {
        "std" => Some(can_fail(given)),
        "tokio" => Some(future(can_fail(given))),
        _ => None,
    }
}

/// What a function such as `std::io::stdin` or `std::fs::read` gives.
pub fn of_function(name: &str) -> Option<Type> {
    let ty = match name {
        "std::io::empty" => "std::io::Empty",
        "std::io::repeat" => "std::io::Repeat",
        "std::io::sink" => "std::io::Sink",
        "std::io::stderr" => "std::io::Stderr",
        "std::io::stdin" => "std::io::Stdin",
        "std::io::stdout" => "std::io::Stdout",
        _ => return of_files(name),
    };
    Some(Type::plain(ty))
}

/// The type of a field, such as `child.stdin`.
pub fn of_field(owner: &Type, name: &str) -> Option<Type> {
    let (library, last) = owner.name.split_once("::process::")?;
    match (library, last, name) {
        ("std" | "tokio", "Child", "stderr" | "stdin" | "stdout") => {
            let end = match name {
                "stderr" => "ChildStderr",
                "stdin" => "ChildStdin",
                _ => "ChildStdout",
            };
            Some(option(Type::plain(&format!("{library}::process::{end}"))))
        }
        ("std", "Output", "status") => Some(Type::plain("std::process::ExitStatus")),
        ("std", "Output", "stderr" | "stdout") => Some(Type::new("Vec", vec![number("u8")])),
        _ => None,
    }
}
