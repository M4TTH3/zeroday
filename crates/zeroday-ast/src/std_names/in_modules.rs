//! The names in the modules of the standard library, for an import with a `*`.

/// What `use std::time::*` and such bring, by the module or the enum. It does not have what is
/// deprecated or rare, and no macros.
pub(super) const IN_MODULES: &[(&str, &str)] = &[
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
        "std::io::ErrorKind",
        "AddrInUse AddrNotAvailable AlreadyExists ArgumentListTooLong BrokenPipe \
         ConnectionAborted ConnectionRefused ConnectionReset CrossesDevices Deadlock \
         DirectoryNotEmpty ExecutableFileBusy FileTooLarge HostUnreachable Interrupted InvalidData \
         InvalidFilename InvalidInput IsADirectory NetworkDown NetworkUnreachable NotADirectory NotConnected NotFound \
         NotSeekable Other OutOfMemory PermissionDenied QuotaExceeded ReadOnlyFilesystem \
         ResourceBusy StaleNetworkFileHandle StorageFull TimedOut TooManyLinks UnexpectedEof \
         Unsupported WouldBlock WriteZero",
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
        "std::os::unix::fs",
        "DirBuilderExt DirEntryExt FileExt FileTypeExt MetadataExt OpenOptionsExt PermissionsExt \
         chown chroot fchown lchown symlink",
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
    ("std::pin", "Pin"),
    (
        "std::process",
        "Child ChildStderr ChildStdin ChildStdout Command CommandArgs ExitCode ExitStatus Output \
         Stdio Termination abort exit id",
    ),
    (
        "std::ptr",
        "NonNull addr_eq copy copy_nonoverlapping drop_in_place eq from_mut \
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
        "Context Poll RawWaker RawWakerVTable Wake Waker",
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
