//! The types of Rust itself, by their last names.

use zeroday_ast::{Facts, LIST, Library, PackageFact, TypeFact};

pub fn add(library: Library) -> Library {
    library
        .types(
            &[
                "Duration",
                "Instant",
                "IpAddr",
                "Ipv4Addr",
                "Ipv6Addr",
                "NonZero",
                "Ordering",
                "SocketAddr",
                "SocketAddrV4",
                "SocketAddrV6",
                "SystemTime",
                "bool",
                "f32",
                "f64",
                "i128",
                "i16",
                "i32",
                "i64",
                "i8",
                "isize",
                "u128",
                "u16",
                "u32",
                "u64",
                "u8",
                "usize",
            ],
            TypeFact::NoText,
        )
        .types(
            &[
                "Arc", "BTreeSet", "Box", "HashSet", "Option", "Rc", "Result", "Vec",
            ],
            TypeFact::NoTextIfInside,
        )
        .types(
            &[
                "AtomicBool",
                "BTreeMap",
                "BinaryHeap",
                "Cell",
                "Cow",
                "HashMap",
                "LinkedList",
                "Mutex",
                "MutexGuard",
                "OnceCell",
                "OnceLock",
                "OsStr",
                "OsString",
                "PathBuf",
                "Ref",
                "RefCell",
                "RefMut",
                "RwLock",
                "RwLockReadGuard",
                "RwLockWriteGuard",
                "String",
                "VecDeque",
                "str",
            ],
            TypeFact::LikeStd,
        )
        .types(
            &[
                "BTreeMap",
                "BTreeSet",
                "BinaryHeap",
                "HashMap",
                "HashSet",
                "LinkedList",
                "OsString",
                "PathBuf",
                "String",
                "Vec",
                "VecDeque",
            ],
            TypeFact::OnlyItsOwn,
        )
        .types(
            &["Cell", "OnceCell", "OnceLock", "RefCell"],
            TypeFact::Shares,
        )
        .types(&["Mutex", "RwLock"], TypeFact::Locks)
        .types(
            &[
                "*BTreeSet",
                "*HashSet",
                "LinkedList",
                "Pin",
                "Vec",
                "VecDeque",
            ],
            TypeFact::List,
        )
        .types(
            &["Command", "DirBuilder", "OpenOptions", "QueryBuilder"],
            TypeFact::Builder,
        )
        .types(
            &[
                "Discriminant",
                "Extend",
                "Fn",
                "FnMut",
                "FnOnce",
                "From",
                "FromIterator",
                "Handle",
                "Id",
                "Idx",
                "PartialEq",
                "PartialOrd",
                "PhantomData",
                "Sink",
            ],
            TypeFact::OnlyNames,
        )
        .types(
            &[
                "IpAddr",
                "Ipv4Addr",
                "Ipv6Addr",
                "SocketAddr",
                "SocketAddrV4",
                "SocketAddrV6",
            ],
            TypeFact::Address,
        )
        .types(&[LIST], TypeFact::NoTextIfInside)
        .types(&["*BTreeMap", "*HashMap"], TypeFact::Map)
        .opened_by(&["Reverse", "Saturating", "Wrapping"], &["0"])
        .opened_by(&["BufReader", "BufWriter", "Cursor"], &["get_ref"])
        .packages(&["std"], PackageFact::Runtime)
}
