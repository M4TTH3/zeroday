//! Other ways to name something of the standard library.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

/// What every file can use without an import.
const ALWAYS_THERE: &[&str] = &[
    "std::borrow::ToOwned",
    "std::boxed::Box",
    "std::clone::Clone",
    "std::cmp::Eq",
    "std::cmp::Ord",
    "std::cmp::PartialEq",
    "std::cmp::PartialOrd",
    "std::convert::AsMut",
    "std::convert::AsRef",
    "std::convert::From",
    "std::convert::Into",
    "std::convert::TryFrom",
    "std::convert::TryInto",
    "std::default::Default",
    "std::iter::DoubleEndedIterator",
    "std::iter::ExactSizeIterator",
    "std::iter::Extend",
    "std::iter::FromIterator",
    "std::iter::IntoIterator",
    "std::iter::Iterator",
    "std::marker::Copy",
    "std::marker::Send",
    "std::marker::Sized",
    "std::marker::Sync",
    "std::marker::Unpin",
    "std::mem::align_of",
    "std::mem::align_of_val",
    "std::mem::drop",
    "std::mem::size_of",
    "std::mem::size_of_val",
    "std::ops::Drop",
    "std::ops::Fn",
    "std::ops::FnMut",
    "std::ops::FnOnce",
    "std::option::Option",
    "std::option::Option::None",
    "std::option::Option::Some",
    "std::result::Result",
    "std::result::Result::Err",
    "std::result::Result::Ok",
    "std::string::String",
    "std::string::ToString",
    "std::vec::Vec",
];

/// Macros that every file can use. A few have the name of a module too.
const MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "cfg",
    "column",
    "compile_error",
    "concat",
    "dbg",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "env",
    "eprint",
    "eprintln",
    "file",
    "format",
    "format_args",
    "include",
    "include_bytes",
    "include_str",
    "line",
    "matches",
    "module_path",
    "option_env",
    "panic",
    "print",
    "println",
    "stringify",
    "thread_local",
    "todo",
    "unimplemented",
    "unreachable",
    "vec",
    "write",
    "writeln",
];

static BY_NAME: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| {
    let names = ALWAYS_THERE.iter();
    names
        .map(|&full| (full.rsplit("::").next().unwrap_or(full), full))
        .collect()
});

/// What `use std::time::*` and such bring, by the module or the enum. It does not have what is
/// deprecated or rare.
const IN_MODULES: &[(&str, &str)] = &[
    (
        "std::alloc",
        "GlobalAlloc Layout LayoutError System alloc alloc_zeroed dealloc realloc",
    ),
    ("std::any", "Any TypeId type_name type_name_of_val"),
    ("std::borrow", "Borrow BorrowMut Cow ToOwned"),
    ("std::borrow::Cow", "Borrowed Owned"),
    (
        "std::cell",
        "BorrowError BorrowMutError Cell LazyCell OnceCell Ref RefCell RefMut UnsafeCell",
    ),
    ("std::char", "from_digit from_u32 from_u32_unchecked"),
    (
        "std::cmp",
        "Eq Ord Ordering PartialEq PartialOrd Reverse max min",
    ),
    ("std::cmp::Ordering", "Equal Greater Less"),
    (
        "std::collections",
        "BTreeMap BTreeSet BinaryHeap Bound HashMap HashSet LinkedList TryReserveError VecDeque \
         binary_heap btree_map btree_set hash_map hash_set linked_list vec_deque",
    ),
    (
        "std::collections::btree_map",
        "BTreeMap Entry OccupiedEntry VacantEntry",
    ),
    (
        "std::collections::hash_map",
        "DefaultHasher Entry HashMap OccupiedEntry RandomState VacantEntry",
    ),
    (
        "std::convert",
        "AsMut AsRef From Infallible Into TryFrom TryInto identity",
    ),
    (
        "std::env",
        "Args ArgsOs Vars VarsOs VarError args args_os current_dir current_exe home_dir \
         join_paths remove_var set_current_dir set_var split_paths temp_dir var var_os vars \
         vars_os",
    ),
    ("std::error", "Error"),
    (
        "std::ffi",
        "CStr CString OsStr OsString c_char c_int c_long c_uint c_ulong c_void",
    ),
    (
        "std::fmt",
        "Alignment Arguments Binary Debug DebugList DebugMap DebugSet DebugStruct DebugTuple \
         Display Error Formatter LowerExp LowerHex Octal Pointer Result UpperExp UpperHex Write \
         format write",
    ),
    (
        "std::fs",
        "DirBuilder DirEntry File FileTimes FileType Metadata OpenOptions Permissions ReadDir \
         canonicalize copy create_dir create_dir_all exists hard_link metadata read read_dir \
         read_link read_to_string remove_dir remove_dir_all remove_file rename set_permissions \
         symlink_metadata write",
    ),
    (
        "std::future",
        "Future IntoFuture Pending PollFn Ready pending poll_fn ready",
    ),
    (
        "std::hash",
        "BuildHasher BuildHasherDefault DefaultHasher Hash Hasher RandomState",
    ),
    (
        "std::io",
        "BufRead BufReader BufWriter Bytes Chain Cursor Empty Error ErrorKind IntoInnerError \
         IoSlice IoSliceMut IsTerminal LineWriter Lines PipeReader PipeWriter Read Repeat Result \
         Seek SeekFrom Sink Split Stderr StderrLock Stdin StdinLock Stdout StdoutLock Take Write \
         copy empty pipe prelude read_to_string repeat sink stderr stdin stdout",
    ),
    (
        "std::iter",
        "Chain Cloned Copied Cycle DoubleEndedIterator Empty Enumerate ExactSizeIterator Extend \
         Filter FilterMap FlatMap Flatten FromFn FromIterator Fuse FusedIterator Inspect \
         IntoIterator Iterator Map MapWhile Once OnceWith Peekable Product Repeat RepeatN \
         RepeatWith Rev Scan Skip SkipWhile StepBy Successors Sum Take TakeWhile Zip empty \
         from_fn once once_with repeat repeat_n repeat_with successors zip",
    ),
    (
        "std::marker",
        "Copy PhantomData PhantomPinned Send Sized Sync Unpin",
    ),
    (
        "std::mem",
        "ManuallyDrop MaybeUninit align_of align_of_val discriminant drop forget needs_drop \
         offset_of replace size_of size_of_val swap take transmute transmute_copy zeroed",
    ),
    (
        "std::net",
        "AddrParseError Incoming IpAddr Ipv4Addr Ipv6Addr Shutdown SocketAddr SocketAddrV4 \
         SocketAddrV6 TcpListener TcpStream ToSocketAddrs UdpSocket",
    ),
    ("std::net::IpAddr", "V4 V6"),
    ("std::net::SocketAddr", "V4 V6"),
    (
        "std::num",
        "FpCategory IntErrorKind NonZero NonZeroI128 NonZeroI16 NonZeroI32 NonZeroI64 NonZeroI8 \
         NonZeroIsize NonZeroU128 NonZeroU16 NonZeroU32 NonZeroU64 NonZeroU8 NonZeroUsize \
         ParseFloatError ParseIntError Saturating TryFromIntError Wrapping",
    ),
    (
        "std::ops",
        "Add AddAssign BitAnd BitAndAssign BitOr BitOrAssign BitXor BitXorAssign Bound \
         ControlFlow Deref DerefMut Div DivAssign Drop Fn FnMut FnOnce Index IndexMut Mul \
         MulAssign Neg Not Range RangeBounds RangeFrom RangeFull RangeInclusive RangeTo \
         RangeToInclusive Rem RemAssign Shl ShlAssign Shr ShrAssign Sub SubAssign",
    ),
    ("std::ops::Bound", "Excluded Included Unbounded"),
    ("std::ops::ControlFlow", "Break Continue"),
    (
        "std::os::fd",
        "AsFd AsRawFd BorrowedFd FromRawFd IntoRawFd OwnedFd RawFd",
    ),
    (
        "std::os::unix::net",
        "SocketAddr UnixDatagram UnixListener UnixStream",
    ),
    (
        "std::path",
        "Ancestors Component Components Display Path PathBuf Prefix StripPrefixError \
         is_separator MAIN_SEPARATOR MAIN_SEPARATOR_STR",
    ),
    (
        "std::path::Component",
        "CurDir Normal ParentDir Prefix RootDir",
    ),
    ("std::pin", "Pin pin"),
    (
        "std::process",
        "Child ChildStderr ChildStdin ChildStdout Command CommandArgs ExitCode ExitStatus Output \
         Stdio Termination abort exit id",
    ),
    (
        "std::ptr",
        "NonNull addr_eq addr_of addr_of_mut copy copy_nonoverlapping drop_in_place eq from_mut \
         from_ref null null_mut read read_unaligned read_volatile replace slice_from_raw_parts \
         slice_from_raw_parts_mut swap write write_bytes write_unaligned write_volatile",
    ),
    ("std::rc", "Rc Weak"),
    (
        "std::slice",
        "Chunks ChunksExact Iter IterMut Windows from_raw_parts from_raw_parts_mut",
    ),
    (
        "std::str",
        "Bytes CharIndices Chars FromStr Lines ParseBoolError Split SplitWhitespace Utf8Error \
         from_utf8 from_utf8_mut from_utf8_unchecked",
    ),
    (
        "std::string",
        "Drain FromUtf16Error FromUtf8Error ParseError String ToString",
    ),
    (
        "std::sync",
        "Arc Barrier BarrierWaitResult Condvar LazyLock LockResult Mutex MutexGuard Once \
         OnceLock OnceState PoisonError RwLock RwLockReadGuard RwLockWriteGuard TryLockError \
         TryLockResult WaitTimeoutResult Weak atomic mpsc",
    ),
    (
        "std::sync::atomic",
        "AtomicBool AtomicI16 AtomicI32 AtomicI64 AtomicI8 AtomicIsize AtomicPtr AtomicU16 \
         AtomicU32 AtomicU64 AtomicU8 AtomicUsize Ordering compiler_fence fence",
    ),
    (
        "std::sync::atomic::Ordering",
        "AcqRel Acquire Relaxed Release SeqCst",
    ),
    (
        "std::sync::mpsc",
        "Receiver RecvError RecvTimeoutError SendError Sender SyncSender TryRecvError \
         TrySendError channel sync_channel",
    ),
    (
        "std::task",
        "Context Poll RawWaker RawWakerVTable Wake Waker ready",
    ),
    ("std::task::Poll", "Pending Ready"),
    (
        "std::thread",
        "AccessError Builder JoinHandle LocalKey Scope ScopedJoinHandle Thread ThreadId \
         available_parallelism current panicking park park_timeout scope sleep spawn yield_now",
    ),
    (
        "std::time",
        "Duration Instant SystemTime SystemTimeError TryFromFloatSecsError UNIX_EPOCH",
    ),
    ("std::vec", "Drain IntoIter Splice Vec"),
];

/// Each of those by its module and its own name.
static ALL_IN_MODULES: LazyLock<HashSet<(&str, &str)>> = LazyLock::new(|| {
    let modules = IN_MODULES.iter();
    let names = modules.flat_map(|&(module, names)| {
        let names = names.split_whitespace();
        names.map(move |name| (module, name))
    });
    let prelude = ["BufRead", "Read", "Seek", "Write"];
    names
        .chain(prelude.map(|name| ("std::io::prelude", name)))
        .collect()
});

/// Whether a full name is for something that we know to be in the standard library, or for
/// something in it, such as `std::time::Instant::now`.
pub fn is_known(full_name: &str) -> bool {
    let name = without_core(full_name);
    let ends = name.match_indices("::").map(|(end, _)| end);
    // Most names are not from there, and they stop at the first one.
    name.starts_with("std::")
        && ends.skip(1).any(|end| {
            let rest = &name[end + 2..];
            let item = rest.split("::").next().unwrap_or(rest);
            ALL_IN_MODULES.contains(&(&name[..end], item))
        })
}

/// The usual name of something, such as `std::mem::swap` for `core::mem::swap`
/// and `std::boxed::Box::new` for `Box::new`.
pub fn usual(full_name: &str) -> Cow<'_, str> {
    let end = full_name.find("::").unwrap_or(full_name.len());
    let (first, rest) = full_name.split_at(end);
    match BY_NAME.get(first) {
        Some(name) => format!("{name}{rest}").into(),
        None => without_core(full_name),
    }
}

/// Whether every file can use this without an import, such as `Some` or `assert!`.
pub fn is_always_there(name: &str) -> bool {
    match name.strip_suffix('!') {
        Some(name) => MACROS.contains(&name),
        None => BY_NAME.contains_key(name),
    }
}

/// Whether a name is `wanted`, which starts with `std::`.
pub fn is_same(full_name: &str, wanted: &str) -> bool {
    let is_macro =
        || MACROS.contains(&full_name) && wanted.strip_prefix("std::") == Some(full_name);
    usual(full_name) == wanted || is_macro()
}

/// Writes `std` in place of `core` and `alloc`, which have a part of it.
pub fn without_core(name: &str) -> Cow<'_, str> {
    let rest = name.strip_prefix("core::");
    match rest.or_else(|| name.strip_prefix("alloc::")) {
        Some(rest) => format!("std::{rest}").into(),
        None => name.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_the_standard_library_are_the_same() {
        for (name, expected) in [
            ("core::mem::swap", "std::mem::swap"),
            ("alloc::rc::Rc", "std::rc::Rc"),
            ("Box::leak", "std::boxed::Box::leak"),
            ("drop", "std::mem::drop"),
            ("my_app::Box", "my_app::Box"),
            ("std::fs::read", "std::fs::read"),
        ] {
            assert_eq!(usual(name), expected);
        }
        let known = [
            "std::time::Instant::now",
            "core::cmp::Ordering::Less",
            "std::fs::read",
        ];
        assert!(known.into_iter().all(is_known));
        let others = [
            "std::time::Lib",
            "my_app::time::Instant",
            "Instant",
            "std::time",
        ];
        assert!(!others.into_iter().any(is_known));
        assert!(is_same("println", "std::println"));
        assert!(!is_same("println", "std::print"));
    }
}
