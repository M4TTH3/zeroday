//! Which methods the types of the standard library have themselves.
//!
//! Those always come before the ones of a trait. So with an `impl<T> Storage for T` in the
//! project, `map.get("x")` still goes to the `get` of the `HashMap`. Libraries give their own
//! types the same names, such as the `Sender` of tokio, and then the methods are the same too.
//!
//! For methods that nobody knows, [`can_change_by_name`] guesses.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

/// All types have these from traits that every file can use.
const OF_ALL: &str = "as_mut as_ref clone cmp eq extend ge gt into into_iter le lt max min ne \
    partial_cmp to_owned to_string try_into";

const OF_LISTS: &str = "align_to array_chunks as_mut_ptr as_ptr as_slice binary_search \
    binary_search_by binary_search_by_key capacity chunk_by chunks chunks_exact chunks_mut \
    clear clone_from_slice concat contains copy_from_slice copy_within dedup dedup_by \
    dedup_by_key drain ends_with extend_from_slice extract_if fill fill_with first first_mut \
    get get_mut get_unchecked insert is_empty is_sorted iter iter_mut join last last_mut leak \
    len partition_point pop pop_if push rchunks remove repeat reserve resize resize_with retain \
    retain_mut reverse rotate_left rotate_right rsplit shrink_to_fit sort sort_by \
    sort_by_cached_key sort_by_key sort_unstable sort_unstable_by sort_unstable_by_key splice \
    split split_at split_at_mut split_first split_last split_off starts_with strip_prefix \
    strip_suffix swap swap_remove swap_with_slice to_vec truncate windows";

const OF_MAPS: &str = "capacity clear contains_key drain entry extract_if first_entry \
    first_key_value get get_key_value get_mut insert into_keys into_values is_empty iter \
    iter_mut keys last_entry last_key_value len pop_first pop_last range range_mut remove \
    remove_entry reserve retain shrink_to_fit split_off values values_mut";

const OF_NUMBERS: &str = "abs abs_diff acos asin atan atan2 cbrt ceil checked_add checked_div \
    checked_mul checked_neg checked_pow checked_rem checked_shl checked_shr checked_sub clamp \
    copysign cos count_ones count_zeros div_ceil div_euclid exp floor fract hypot is_finite \
    is_infinite is_nan is_negative is_positive is_power_of_two is_sign_negative \
    is_sign_positive isqrt leading_zeros ln log log10 log2 mul_add next_multiple_of \
    next_power_of_two overflowing_add overflowing_mul overflowing_sub pow powf powi \
    rem_euclid reverse_bits rotate_left rotate_right round saturating_add saturating_mul \
    saturating_pow saturating_sub signum sin sqrt swap_bytes tan to_be_bytes to_bits \
    to_le_bytes to_ne_bytes total_cmp trailing_zeros trunc unsigned_abs wrapping_add \
    wrapping_mul wrapping_neg wrapping_sub";

const OF_PATHS: &str = "ancestors as_mut_os_string as_os_str canonicalize capacity clear \
    components display ends_with exists extension file_name file_prefix file_stem has_root \
    into_boxed_path into_os_string is_absolute is_dir is_file is_relative is_symlink iter join \
    metadata parent pop push read_dir read_link set_extension set_file_name starts_with \
    strip_prefix symlink_metadata to_path_buf to_str to_string_lossy try_exists \
    with_extension with_file_name";

const OF_SETS: &str = "append capacity clear contains difference drain first get insert \
    intersection into_sorted_vec into_vec is_disjoint is_empty is_subset is_superset iter last \
    len peek peek_mut pop pop_first pop_last push range remove replace reserve retain \
    shrink_to_fit split_off symmetric_difference take union";

const OF_TEXTS: &str = "as_bytes as_mut_str as_str bytes capacity char_indices chars clear \
    contains drain ends_with eq_ignore_ascii_case escape_debug escape_default escape_unicode \
    find get insert insert_str into_boxed_str into_bytes into_string is_ascii \
    is_char_boundary is_empty len lines make_ascii_lowercase make_ascii_uppercase match_indices \
    matches parse pop push push_str remove repeat replace replace_range replacen reserve \
    retain rfind rmatches rsplit rsplit_once rsplitn shrink_to_fit split split_ascii_whitespace \
    split_at split_inclusive split_off split_once split_terminator split_whitespace splitn \
    starts_with strip_prefix strip_suffix to_ascii_lowercase to_ascii_uppercase to_lowercase \
    to_uppercase trim trim_end trim_end_matches trim_matches trim_start trim_start_matches \
    truncate";

/// Types by their last name, with their methods.
const TYPES: &[(&str, &str)] = &[
    ("BTreeMap HashMap IndexMap", OF_MAPS),
    ("BTreeSet BinaryHeap HashSet IndexSet", OF_SETS),
    ("Vec", OF_LISTS),
    ("VecDeque", OF_LISTS),
    (
        "VecDeque",
        "back back_mut front front_mut make_contiguous pop_back pop_front push_back push_front",
    ),
    ("String str", OF_TEXTS),
    (
        "OsStr OsString",
        "into_string is_empty len push to_os_string to_str to_string_lossy",
    ),
    ("Path PathBuf", OF_PATHS),
    (
        "f32 f64 i128 i16 i32 i64 i8 isize u128 u16 u32 u64 u8 usize",
        OF_NUMBERS,
    ),
    (
        "(pointer)",
        "add byte_add byte_sub cast cast_const cast_mut copy_from copy_from_nonoverlapping \
         copy_to copy_to_nonoverlapping is_null offset offset_from read read_unaligned \
         read_volatile sub wrapping_add wrapping_offset wrapping_sub write write_bytes \
         write_unaligned write_volatile",
    ),
    ("bool", "then then_some"),
    (
        "char",
        "eq_ignore_ascii_case is_alphabetic is_alphanumeric is_ascii is_ascii_alphabetic \
         is_ascii_alphanumeric is_ascii_digit is_ascii_hexdigit is_ascii_lowercase \
         is_ascii_punctuation is_ascii_uppercase is_ascii_whitespace is_control is_digit \
         is_lowercase is_numeric is_uppercase is_whitespace len_utf8 to_ascii_lowercase \
         to_ascii_uppercase to_digit to_lowercase to_uppercase",
    ),
    (
        "Option",
        "and and_then as_deref as_deref_mut as_slice cloned copied expect filter flatten \
         get_or_insert get_or_insert_with insert inspect is_none is_none_or is_some is_some_and \
         iter iter_mut map map_or map_or_else ok_or ok_or_else or or_else replace take take_if \
         transpose unwrap unwrap_or unwrap_or_default unwrap_or_else unzip xor zip",
    ),
    (
        "Result",
        "and and_then as_deref as_deref_mut cloned copied err expect expect_err flatten inspect \
         inspect_err is_err is_err_and is_ok is_ok_and iter iter_mut map map_err map_or \
         map_or_else ok or or_else transpose unwrap unwrap_err unwrap_or unwrap_or_default \
         unwrap_or_else",
    ),
    (
        "Iterator",
        "all any by_ref chain cloned collect copied count cycle enumerate filter filter_map \
         find find_map flat_map flatten fold for_each fuse inspect is_sorted last map map_while \
         max_by max_by_key min_by min_by_key next next_back nth partition peekable position \
         product reduce rev rfind rposition scan size_hint skip skip_while step_by sum take \
         take_while try_fold try_for_each unzip zip",
    ),
    ("Cell", "get into_inner replace set swap take update"),
    (
        "RefCell",
        "borrow borrow_mut into_inner replace swap take try_borrow try_borrow_mut",
    ),
    (
        "Mutex RwLock",
        "blocking_lock blocking_read blocking_write clear_poison get_mut into_inner is_poisoned \
         lock lock_owned read read_owned try_lock try_read try_write write write_owned",
    ),
    (
        "LazyLock OnceCell OnceLock",
        "get get_mut get_or_init get_or_try_init into_inner set take",
    ),
    (
        "AtomicBool AtomicI32 AtomicI64 AtomicIsize AtomicU16 AtomicU32 AtomicU64 AtomicU8 \
         AtomicUsize",
        "compare_exchange compare_exchange_weak fetch_add fetch_and fetch_max fetch_min fetch_or \
         fetch_sub fetch_update fetch_xor get_mut into_inner load store swap",
    ),
    (
        "Sender SyncSender UnboundedSender",
        "blocking_send capacity closed downgrade is_closed reserve same_channel send \
         send_timeout subscribe try_reserve try_send",
    ),
    (
        "Receiver UnboundedReceiver",
        "blocking_recv close is_closed is_empty iter len poll_recv recv recv_timeout resubscribe \
         try_iter try_recv",
    ),
    ("JoinHandle", "abort abort_handle is_finished join thread"),
    (
        "Duration",
        "abs_diff as_micros as_millis as_nanos as_secs as_secs_f32 as_secs_f64 checked_add \
         checked_div checked_mul checked_sub div_f64 is_zero mul_f64 saturating_add \
         saturating_mul saturating_sub subsec_micros subsec_millis subsec_nanos",
    ),
    (
        "Instant SystemTime",
        "checked_add checked_duration_since checked_sub duration_since elapsed \
         saturating_duration_since",
    ),
    (
        "Command",
        "arg args current_dir env env_clear env_remove envs exec get_args get_program \
         kill_on_drop output spawn status stderr stdin stdout",
    ),
    (
        "DebugList DebugMap DebugSet DebugStruct DebugTuple",
        "entries entry field finish finish_non_exhaustive key value",
    ),
    (
        "Formatter",
        "alternate debug_list debug_map debug_set debug_struct debug_tuple fill pad \
         pad_integral precision sign_minus sign_plus width write_fmt write_str",
    ),
    ("Child", "id kill start_kill try_wait wait wait_with_output"),
    (
        "File",
        "metadata set_len set_permissions sync_all sync_data try_clone",
    ),
    (
        "TcpStream UdpSocket UnixStream",
        "connect into_split local_addr peek peer_addr recv recv_from send send_to set_nodelay \
         set_nonblocking set_read_timeout set_ttl set_write_timeout shutdown split try_clone",
    ),
    ("Rc Arc", "clone"),
];

static METHODS: LazyLock<HashMap<&str, HashSet<&str>>> = LazyLock::new(|| {
    let mut all: HashMap<&str, HashSet<&str>> = HashMap::new();
    for (types, methods) in TYPES {
        for ty in types.split_whitespace() {
            let known = all.entry(ty).or_default();
            known.extend(methods.split_whitespace());
            known.extend(OF_ALL.split_whitespace());
        }
    }
    all
});

/// Whether a type of a library has a method that every file can use, by its full name.
pub fn has(ty: &str, method: &str) -> bool {
    let last = ty.rsplit("::").next().unwrap_or(ty);
    METHODS
        .get(last)
        .is_some_and(|methods| methods.contains(method))
}

/// Whether this is a type of the standard library, and we know its methods.
pub(crate) fn is_known(ty: &str) -> bool {
    let (module, last) = ty.rsplit_once("::").unwrap_or(("std", ty));
    module.split("::").next() == Some("std") && METHODS.contains_key(last)
}

/// Functions of these types that need no value, such as `Vec::new()`.
const FUNCTIONS: &[(&str, &str)] = &[
    (
        "String",
        "from_utf8 from_utf8_lossy from_utf16 new with_capacity",
    ),
    (
        "Arc BTreeMap BTreeSet BinaryHeap Box HashMap HashSet Mutex Rc RefCell RwLock Vec VecDeque",
        "new with_capacity",
    ),
    ("Command OsString Path PathBuf", "new"),
    ("File", "create create_new open options"),
    ("Instant SystemTime", "now"),
    (
        "Duration",
        "from_millis from_mins from_nanos from_secs from_secs_f64 new",
    ),
    ("TcpListener UdpSocket UnixListener", "bind"),
    ("TcpStream UnixStream", "connect"),
];

/// The methods that these types do not have from what they point to. The `first` of a `Vec` is the
/// one of a `[T]`, so one that a trait gives to the `Vec` comes before it.
const WITH_A_TARGET: &[(&str, &str)] = &[
    (
        "Vec",
        "append as_mut_ptr as_mut_slice as_ptr as_slice capacity clear dedup dedup_by \
         dedup_by_key drain extend_from_slice extract_if insert is_empty leak len pop pop_if push \
         remove reserve resize resize_with retain retain_mut shrink_to_fit splice split_off \
         swap_remove truncate",
    ),
    (
        "String",
        "as_bytes as_mut_str as_str capacity clear drain insert insert_str into_boxed_str \
         into_bytes is_empty len pop push push_str remove replace_range reserve retain \
         shrink_to_fit split_off truncate",
    ),
    (
        "PathBuf",
        "as_mut_os_string as_path capacity clear into_boxed_path into_os_string pop push \
         set_extension set_file_name",
    ),
    ("OsString", "as_os_str capacity clear into_string push"),
    ("Arc Box Rc", ""),
];

/// Whether a type of the standard library has a function itself, so that the one of a trait with
/// this name only counts if somebody names the trait. A `clone` is always the one of a trait.
pub fn has_itself(ty: &str, function: &str) -> bool {
    let last = ty.rsplit("::").next().unwrap_or(ty);
    let is_in = |names: &str, name: &str| names.split_whitespace().any(|own| own == name);
    let of = |table: &[(&str, &'static str)]| {
        let own = table.iter().find(|(types, _)| is_in(types, last));
        own.map(|(_, functions)| *functions)
    };
    let is_method = match of(WITH_A_TARGET) {
        Some(own) => is_in(own, function),
        None => has(ty, function) && !is_in(OF_ALL, function),
    };
    is_method || of(FUNCTIONS).is_some_and(|own| is_in(own, function))
}

/// Whether a type of the standard library has a method, also one of a trait.
pub fn has_method(ty: &str, method: &str) -> bool {
    has(ty, method) || has_itself(ty, method)
}

/// Whether some type of the standard library has a method with this name. So a `get` does not say
/// much about what it is called on.
pub fn is_common(method: &str) -> bool {
    METHODS.values().any(|methods| methods.contains(method))
}

/// The types whose methods say what somebody means with a name such as `len`, if we do not know the
/// type. Nobody would call something `trim` that does more than looking.
const PLAIN_TYPES: &[&str] = &[
    "BTreeMap", "BTreeSet", "Duration", "Instant", "Option", "Path", "PathBuf", "Result", "String",
    "Vec", "VecDeque", "char", "u64",
];

/// The methods from above that write into what they are called on, or that can give a part of it to
/// somebody who does.
const WRITES: &str = "append clear clone_from_slice copy_from_slice copy_within dedup dedup_by \
    dedup_by_key drain entry extend extend_from_slice extract_if fill fill_with first_entry \
    get_or_insert get_or_insert_with insert insert_str last_entry make_ascii_lowercase \
    make_ascii_uppercase make_contiguous pop pop_back pop_first pop_front pop_if pop_last push \
    push_back push_front push_str remove remove_entry replace replace_range reserve resize \
    resize_with retain reverse rotate_left rotate_right set_extension set_file_name \
    shrink_to_fit sort sort_by sort_by_cached_key sort_by_key sort_unstable sort_unstable_by \
    sort_unstable_by_key splice split_off swap swap_remove swap_with_slice take take_if truncate";

/// The types where all methods give a new value.
const ONE_VALUE: &[&str] = &[
    "bool", "char", "f32", "f64", "i128", "i16", "i32", "i64", "i8", "isize", "u128", "u16", "u32",
    "u64", "u8", "usize",
];

static ONLY_LOOK: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    let writes: HashSet<&str> = WRITES.split_whitespace().collect();
    let all = PLAIN_TYPES.iter().flat_map(|ty| &METHODS[ty]).copied();
    all.filter(|method| !has_mut(method) && !writes.contains(method))
        .collect()
});

/// Whether a method surely leaves what it is called on as it is. `ty` is the full name of the type,
/// if somebody knows it. This is for code that has to be sure, so a name that nobody knows gives
/// `false`. [`can_change_by_name`] is for code that wants to be right most of the time.
///
/// What is behind a lock or in a `Cell` can still change.
pub fn only_looks_at(ty: Option<&str>, method: &str) -> bool {
    if ty.is_some_and(|ty| ONE_VALUE.contains(&ty)) {
        return true;
    }
    let known = ty.and_then(|ty| ty.rsplit("::").next());
    match known.filter(|ty| has(ty, method)) {
        // In a text, this makes a new one.
        Some("String" | "str") if method == "replace" => true,
        // Most of these go on to the next item, and `size_hint` is not worth a list.
        Some("Iterator") => false,
        _ => {
            // Everybody uses these words like that.
            let first = method.split('_').next();
            let is_known = matches!(first, Some("as" | "has" | "into" | "is" | "to"));
            !has_mut(method) && (is_known || ONLY_LOOK.contains(method))
        }
    }
}

/// Whether a method gives something that can change what it is called on, as `iter_mut` does.
fn has_mut(method: &str) -> bool {
    method.split('_').any(|word| word == "mut")
}

/// The first word of methods that change what they are called on, if nobody knows the method.
const CHANGES: &[&str] = &[
    "add", "advance", "append", "drain", "extend", "fill", "insert", "next", "pop", "push", "read",
    "recv", "refill", "remove", "replace", "reserve", "resize", "seek", "set", "skip", "swap",
    "take", "truncate", "update",
];

/// The same for all of the name.
const CHANGES_BY_ALL: &[&str] = &[
    "copy_to_bytes",
    "copy_to_slice",
    "entry",
    "get_or_insert",
    "get_or_insert_with",
    "split_off",
    "split_to",
];

/// Whether the name of a method sounds as if it changes what it is called on, or gives something
/// that can, as `iter_mut` does. We cannot say that of all that we do not know, because most of them
/// only look, as `file.name()` does.
pub fn can_change_by_name(method: &str) -> bool {
    let first = method.split('_').next().unwrap_or_default();
    CHANGES.contains(&first)
        || CHANGES_BY_ALL.contains(&method)
        || has_mut(method)
        || takes_a_number(method)
}

/// Whether this is something like the `get_u8` and `get_i32_le` of `bytes`, which go on to the next
/// number.
pub fn takes_a_number(method: &str) -> bool {
    let ty = method
        .strip_prefix("get_")
        .and_then(|rest| rest.split('_').next());
    ty.is_some_and(|ty| ty.starts_with(['f', 'i', 'u']) && ty[1..].parse::<u8>().is_ok())
}

#[cfg(test)]
mod tests {
    use super::{can_change_by_name, has, has_itself, has_method, is_common, only_looks_at};

    #[test]
    fn own_methods_are_known_by_the_last_name() {
        assert!(has("std::collections::HashMap", "get"));
        assert!(has("tokio::sync::oneshot::Sender", "send"));
        assert!(has("VecDeque", "push_back") && has("VecDeque", "len"));
        assert!(!has("Vec", "push_back"));
        assert!(!has("reqwest::Client", "get"));
        // Reading is in a trait, and a trait of the project can have a `read` as well.
        assert!(!has("std::fs::File", "read"));
    }

    #[test]
    fn many_types_have_a_common_method() {
        assert!(is_common("get") && is_common("send") && !is_common("fetch"));
        assert!(has_method("std::sync::Arc", "clone") && has_method("Option", "take"));
        assert!(!has_method("std::sync::Arc", "take") && !has_method("billing::Client", "get"));
    }

    #[test]
    fn what_a_type_points_to_has_its_own_methods() {
        assert!(has_itself("Vec", "len") && has_itself("Vec", "new"));
        assert!(!has_itself("Vec", "first") && has_itself("std::collections::VecDeque", "front"));
        assert!(has_itself("String", "push_str") && !has_itself("String", "trim"));
        assert!(has_itself("str", "trim") && !has_itself("str", "to_string"));
        assert!(!has_itself("std::sync::Arc", "clone"));
    }

    #[test]
    fn only_a_known_method_surely_looks() {
        let looks = [
            (None, "len"),
            (None, "is_new"),
            (None, "as_ref"),
            (None, "iter"),
            (Some("lib::Buffer"), "len"),
            (Some("String"), "replace"),
            (Some("u32"), "rotate_left"),
            (Some("u32"), "frob"),
            (Some("std::collections::HashMap"), "contains_key"),
        ];
        let others = [
            (None, "frob"),
            (None, "as_mut"),
            (None, "replace"),
            (None, "get_u8"),
            (None, "rotate_left"),
            (Some("lib::Buffer"), "frob"),
            (Some("dyn Input"), "frob"),
            (Some("Vec"), "sort"),
            (Some("Vec"), "iter_mut"),
            (Some("Vec"), "rotate_left"),
            (Some("Option"), "take"),
            (Some("Iterator"), "any"),
        ];
        for (ty, method) in looks {
            assert!(only_looks_at(ty, method), "{ty:?} {method}");
        }
        for (ty, method) in others {
            assert!(!only_looks_at(ty, method), "{ty:?} {method}");
        }
    }

    #[test]
    fn a_name_can_sound_like_a_change() {
        for method in [
            "push",
            "take_all",
            "iter_mut",
            "as_mut",
            "entry",
            "split_to",
            "get_i32_le",
        ] {
            assert!(can_change_by_name(method), "{method}");
        }
        for method in [
            "name", "get", "get_user", "get_id", "get_i", "split", "mutable", "len",
        ] {
            assert!(!can_change_by_name(method), "{method}");
        }
    }
}
