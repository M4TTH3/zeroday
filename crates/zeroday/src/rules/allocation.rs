use std::collections::HashSet;

use zeroday_sdk::{
    Code, Example, Findings, Kind, Limits, Maximum, Plugin, ProjectCx, Route, Taint, any_of, call,
    method, value_of, words,
};

/// Reports memory for as many items as a file or a message says it has, before they are
/// read. With only a few bytes, such as `ff ff ff ff`, somebody can then use up all the
/// memory, and the program stops.
///
/// To fix it, first compare the number with a limit, or with how much data is left. Or
/// reserve only a little, as in `Vec::with_capacity(count.min(1024))`. The list still
/// grows if there really are more. For bytes, use `reader.take(length).read_to_end(..)`.
///
/// A number with a name such as `table_id` or `hash` does not count, because that is no size.
/// It does not follow a number that was in a list, that `serde` filled in, or that one
/// method puts in a field and another one uses. It also does not know `try_reserve`, or
/// `collect` after `repeat(x).take(count)`.
pub struct HugeAllocation;

const LIMITED: &str = "Before the memory is reserved, is the size in `matched` made sure to be \
                       small in one of these ways: the function stops if it is above a limit, \
                       `min`, `clamp` or `take` makes it smaller, or it cannot be more than the \
                       bytes that are left in the input? Another number that was read from the \
                       same data is not a limit.";

/// What comes before the type in the name of a method or function that reads a number. The
/// first two are of `bytes::Buf`, `read_` of `byteorder` and `tokio::io::AsyncReadExt`, and
/// the others of `nom` and `winnow`.
const READS: &[&str] = &["get_", "try_get_", "read_", "be_", "le_"];

/// What comes after that, for a number of 24 bits or more. Then there can be `_le`.
const TYPES: &[&str] = &[
    "i128", "i24", "i32", "i48", "i64", "int", "int128", "u128", "u24", "u32", "u48", "u64",
    "uint", "uint128",
];

/// The same for numbers that take up more bytes if they are larger, and for how long a
/// value in MessagePack is.
const LENGTHS: &[&str] = &[
    // `rmp`
    "read_array_len",
    "read_bin_len",
    "read_data_i32",
    "read_data_i64",
    "read_data_u32",
    "read_data_u64",
    "read_map_len",
    "read_str_len",
    // `prost`, `integer_encoding`, `gimli`, `wasmparser`, `protobuf` and others
    "decode_leb128",
    "decode_length_delimiter",
    "decode_var",
    "decode_varint",
    "get_varint",
    "read_leb128",
    "read_raw_varint32",
    "read_raw_varint64",
    "read_uleb128",
    "read_var_u32",
    "read_var_u64",
    "read_varint",
    "read_varint32",
    "read_varint64",
    "read_varint_async",
];

/// More of those, with names that alone could be anything.
const FULL_NAMES: &[&str] = &[
    "leb128::read::signed",
    "leb128::read::unsigned",
    "unsigned_varint::decode::u128",
    "unsigned_varint::decode::u32",
    "unsigned_varint::decode::u64",
    "unsigned_varint::decode::usize",
];

/// Those of `nom` that read less. They also give back the rest of the bytes, and that can
/// come from a function that did read a large number.
const SMALL_READS: &[&str] = &[
    "be_i16", "be_i8", "be_u16", "be_u8", "le_i16", "le_i8", "le_u16", "le_u8",
];

const LARGE: &[&str] = &["i128", "i32", "i64", "isize", "u128", "u32", "u64", "usize"];
const SMALL: &[&str] = &["bool", "i16", "i8", "u16", "u8"];

/// Types with `with_capacity`, `reserve` and `resize`.
const LISTS: &[&str] = &["BytesMut", "SmallVec", "String", "Vec", "VecDeque"];

/// Methods of a number that give another one, made of both.
const ARITHMETIC: &[&str] = &[
    "abs",
    "abs_diff",
    "checked_add",
    "checked_mul",
    "checked_next_multiple_of",
    "checked_shl",
    "next_multiple_of",
    "next_power_of_two",
    "pow",
    "saturating_add",
    "saturating_mul",
    "strict_add",
    "strict_mul",
    "to_usize",
    "unsigned_abs",
    "wrapping_add",
    "wrapping_mul",
    "wrapping_sub",
];

/// Those that only make a number smaller, whatever the other one is.
const MAKES_SMALLER: &[&str] = &["checked_sub", "div_ceil", "saturating_sub", "strict_sub"];

/// Types that have a number from the data in them at most as text or as a time.
const NO_NUMBERS: &[&str] = &["Duration", "Instant", "String", "SystemTime", "str"];

/// The last word in the name of a number that says which one, and not how many.
const NAMES: &[&str] = &[
    "checksum",
    "crc",
    "crc32",
    "hash",
    "id",
    "magic",
    "nonce",
    "seed",
    "timestamp",
    "uuid",
    "version",
];

impl Plugin for HugeAllocation {
    fn id(&self) -> &'static str {
        "huge-allocation"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let reserves = cx.find(|code| size(code).is_some());
        let numbers = numbers(cx, &reserves);
        let limits = cx.maximums().into_iter().filter(is_trusted);
        // It is also fine if the program stops because there is less data.
        let is_sure = |limit: &Maximum| limit.is_constant() || limit.by().is_empty();
        let (sure, others): (Vec<Maximum>, Vec<Maximum>) = limits.partition(is_sure);

        // A limit that comes from the data itself is none, as in `if count > total`.
        let by: HashSet<Code> = others.iter().flat_map(Maximum::by).copied().collect();
        let safe: Vec<Code> = sure.iter().flat_map(Maximum::uses).copied().collect();
        let routes = cx.taint(with_sinks(numbers.clone(), &reserves, &by, &safe));
        let (from_data, mut routes): (Vec<Route>, Vec<Route>) = routes
            .into_iter()
            .partition(|route| by.contains(&route.sink()));
        let from_data: HashSet<Code> = from_data.iter().map(Route::sink).collect();
        let is_limit = |limit: &&Maximum| limit.by().iter().any(|by| !from_data.contains(by));
        let more = others.iter().filter(is_limit);
        let more: Vec<Code> = more.flat_map(Maximum::uses).copied().collect();
        if !routes.is_empty() && !more.is_empty() {
            let safe = [safe, more].concat();
            routes = cx.taint(with_sinks(numbers, &reserves, &HashSet::new(), &safe));
        }
        for route in routes {
            out.report_route(
                &route,
                "reserves as much memory as a number in the data says, without a limit",
            )
            .dismiss_if_yes("limited", LIMITED);
        }
    }

    /// A count is used soon after somebody read it. In the projects that we tried, real
    /// problems had at most 23 steps, and most wrong ones more than 50.
    fn limits(&self) -> Limits {
        Limits::new().max_steps(25)
    }

    fn examples(&self) -> Vec<Example> {
        [bugs(), safe_ones()].into_iter().flatten().collect()
    }
}

fn bugs() -> Vec<Example> {
    let bug = |code| Example::bug("limited", code);
    vec![
        bug(r#"
fn read_names(input: &mut impl Read) -> Result<Vec<String>, Error> {
    let count = input.read_u32::<LittleEndian>()?;
    let mut names = Vec::with_capacity(count as usize);
    for _ in 0..count {
        names.push(read_name(input)?);
    }
    Ok(names)
}"#),
        // The file can be shorter than it says.
        bug(r#"
fn read_body(input: &mut impl Read) -> Result<Vec<u8>, Error> {
    let length = input.read_u64::<BigEndian>()?;
    if length == 0 { return Err(Error::Empty); }
    let mut body = vec![0; length as usize];
    input.read_exact(&mut body)?;
    Ok(body)
}"#),
        // Every number fits.
        bug(r#"
async fn read_message(stream: &mut TcpStream) -> Result<BytesMut, Error> {
    let length = stream.read_u32().await?;
    let length = usize::try_from(length).map_err(|_| Error::TooLarge)?;
    let mut message = BytesMut::with_capacity(length);
    stream.read_buf(&mut message).await?;
    Ok(message)
}"#),
        // Only the other number has a limit.
        bug(r#"
fn read_table(mut data: Bytes) -> Result<Vec<Row>, Error> {
    let columns = data.get_u32();
    let rows = data.get_u32();
    if columns > MAX_COLUMNS { return Err(Error::TooLarge); }
    let mut table = Vec::with_capacity(rows as usize);
    for _ in 0..rows {
        table.push(Row::read(&mut data, columns)?);
    }
    Ok(table)
}"#),
        // The check comes too late.
        bug(r#"
fn read_items(data: &[u8]) -> Result<Vec<u8>, Error> {
    let length = u32::from_be_bytes(data[..4].try_into()?) as usize;
    let mut items = Vec::with_capacity(length);
    if length > data.len() - 4 { return Err(Error::TooShort); }
    items.extend_from_slice(&data[4..4 + length]);
    Ok(items)
}"#),
        // The other number is in the same file, so it can be just as wrong.
        bug(r#"
fn read_part(input: &mut impl Read) -> Result<Vec<u8>, Error> {
    let total = input.read_u32::<LittleEndian>()? as usize;
    let length = input.read_u32::<LittleEndian>()? as usize;
    if length > total { return Err(Error::TooLarge); }
    let mut part = vec![0; length];
    input.read_exact(&mut part)?;
    Ok(part)
}"#),
        // It only writes a warning.
        bug(r#"
fn read_index(input: &mut impl Read) -> Result<HashMap<u64, u64>, Error> {
    let entries = input.read_u64::<LittleEndian>()? as usize;
    if entries > MAX_ENTRIES { log::warn!("a very large index with {entries} entries"); }
    let mut index = HashMap::with_capacity(entries);
    for _ in 0..entries {
        index.insert(input.read_u64::<LittleEndian>()?, input.read_u64::<LittleEndian>()?);
    }
    Ok(index)
}"#),
    ]
}

fn safe_ones() -> Vec<Example> {
    let safe = |code| Example::safe("limited", code);
    vec![
        safe(
            r#"
fn read_body(input: &mut impl Read) -> Result<Vec<u8>, Error> {
    let length = input.read_u64::<BigEndian>()?;
    let is_allowed = match length { 1..=1_048_576 => true, _ => false };
    if !is_allowed { return Err(Error::TooLarge); }
    let mut body = vec![0; length as usize];
    input.read_exact(&mut body)?;
    Ok(body)
}"#,
        ),
        safe(
            r#"
fn read_names(input: &mut impl Read) -> Result<Vec<String>, Error> {
    let count = input.read_u32::<LittleEndian>()?;
    check_count(count)?;
    let mut names = Vec::with_capacity(count as usize);
    for _ in 0..count {
        names.push(read_name(input)?);
    }
    Ok(names)
}
fn check_count(count: u32) -> Result<(), Error> {
    if count > MAX_NAMES { return Err(Error::TooMany); }
    Ok(())
}"#,
        ),
        safe(
            r#"
fn read_items(mut data: Bytes) -> Result<Vec<u8>, Error> {
    let length = data.get_u32() as usize;
    let Some(rest) = data.len().checked_sub(length) else { return Err(Error::TooShort) };
    let mut items = Vec::with_capacity(length);
    items.extend_from_slice(&data.split_off(rest));
    Ok(items)
}"#,
        ),
        safe(
            r#"
async fn read_message(stream: &mut TcpStream) -> Result<BytesMut, Error> {
    let length = stream.read_u32().await? as usize;
    match length.cmp(&MAX_MESSAGE) {
        Ordering::Greater => return Err(Error::TooLarge),
        Ordering::Equal | Ordering::Less => {}
    }
    let mut message = BytesMut::with_capacity(length);
    stream.read_buf(&mut message).await?;
    Ok(message)
}"#,
        ),
        safe(
            r#"
fn read_index(input: &mut impl Read, size: usize) -> Result<Vec<u64>, Error> {
    let entries = input.read_u64::<LittleEndian>()? as usize;
    match entries.cmp(&(size / 8)) {
        Ordering::Greater => return Err(Error::TooLarge),
        Ordering::Less | Ordering::Equal => {}
    }
    let mut index = Vec::with_capacity(entries);
    for _ in 0..entries {
        index.push(input.read_u64::<LittleEndian>()?);
    }
    Ok(index)
}"#,
        ),
    ]
}

/// Where the numbers come from, and what makes them safe in every project.
fn numbers(cx: &ProjectCx, reserves: &[Code]) -> Taint {
    let mut numbers = Taint::new().unknown_is_clean();
    for &name in FULL_NAMES {
        numbers = numbers.source(call(name));
    }
    // An empty list would look like a mistake, but many projects read no numbers.
    let reads = cx.find(|code| reads_a_number(code) || puts_bytes_together(code));
    if !reads.is_empty() {
        numbers = numbers.source(value_of(reads));
    }
    numbers = with_arithmetic(numbers);
    // A list is not a number, even if a number says how long it is.
    let mut safe = cx.find(|code| is_small(code) || is_put_in_a_list(code));
    safe.extend(reserves);
    if !safe.is_empty() {
        numbers = numbers.cleaned_by(value_of(safe));
    }
    numbers.names_so_far_are_from_libraries()
}

/// Follows a number through the methods that make another one out of it.
pub(super) fn with_arithmetic(mut numbers: Taint) -> Taint {
    for &name in ARITHMETIC {
        numbers = numbers.only_passes(method(name));
    }
    for &name in ARITHMETIC.iter().chain(MAKES_SMALLER) {
        numbers = numbers.only_passes(method(name).receiver());
    }
    numbers
}

/// Whether the model does not have to look at a limit.
fn is_trusted(limit: &Maximum) -> bool {
    let check = limit.check();
    let is_cut = limit.uses() == [check];
    // `-1 as usize` is huge.
    let is_enough = is_cut || !limit.can_be_negative();
    // What another function does is for the question.
    let is_call = matches!(check.kind(), Kind::Call { .. } | Kind::MethodCall { .. });
    is_enough && !(is_call && !check.sure_targets().is_empty())
}

/// Follows the numbers to where they decide how much memory is reserved, and to `others`.
fn with_sinks<'a>(
    mut numbers: Taint,
    reserves: &[Code<'a>],
    others: &HashSet<Code<'a>>,
    safe: &[Code<'a>],
) -> Taint {
    let (macros, calls): (Vec<Code>, Vec<Code>) = reserves
        .iter()
        .partition(|code| matches!(code.kind(), Kind::Macro { .. }));
    // In `vec![0; count]`, the count is both what is safe and what we look for.
    let known: HashSet<Code> = safe.iter().copied().collect();
    let values = macros
        .into_iter()
        .filter_map(size)
        .chain(others.iter().copied());
    let values: Vec<Code> = values.filter(|value| !known.contains(value)).collect();
    // Also if the project adds one of its own to `Vec`, in a trait.
    numbers = numbers.sink(call("Vec::with_capacity").arg(0));
    if !calls.is_empty() {
        numbers = numbers.sink(any_of(calls).arg(0));
    }
    if !values.is_empty() {
        numbers = numbers.sink(value_of(values));
    }
    if !safe.is_empty() {
        numbers = numbers.cleaned_by(value_of(safe.iter().copied()));
    }
    numbers
}

/// Whether some code reads a number that can be large, such as `r.read_u32()`.
pub(super) fn reads_a_number(code: Code) -> bool {
    let reader = match code.kind() {
        // `be_u32.parse_next(input)`
        Kind::MethodCall { receiver, .. } if code.name() == "parse_next" => code.at(*receiver),
        // `bytes.try_into().map(u32::from_be_bytes)`
        Kind::MethodCall { args, .. } if code.name() == "map" && args.len() == 1 => {
            code.at(args[0])
        }
        Kind::Call { .. } | Kind::MethodCall { .. } => code,
        _ => return false,
    };
    let name = reader.name();
    if matches!(name, "from_be_bytes" | "from_le_bytes" | "from_ne_bytes") {
        return LARGE
            .iter()
            .any(|ty| reader.is_named(&format!("{ty}::{name}")));
    }
    LENGTHS.contains(&name) || reads_one_of(TYPES, name)
}

/// Whether a function with this name reads a number of one of these types, as `read_u32_le`
/// does for `u32`.
pub(super) fn reads_one_of(types: &[&str], name: &str) -> bool {
    let mut read = READS.iter().filter_map(|start| name.strip_prefix(start));
    read.any(|ty| {
        let ends = ["_le", "_ne"].iter().find_map(|end| ty.strip_suffix(end));
        types.contains(&ends.unwrap_or(ty))
    })
}

/// Whether some code puts a number together out of bytes, as in `(byte as u32) << shift`.
pub(super) fn puts_bytes_together(code: Code) -> bool {
    let Kind::Binary { op, left, right } = *code.kind() else {
        return false;
    };
    let [left, right] = [left, right].map(|side| code.at(side));
    let is_large = |code: Code| {
        code.type_of()
            .is_some_and(|ty| LARGE.contains(&ty.name.as_str()))
    };
    // In `(shard as u64) << 32`, a `shard: u32` is no byte of a number.
    let is_wide = |code: Code| match *code.kind() {
        Kind::Cast { value, .. } => is_large(code) && !is_large(code.at(value)),
        Kind::Call { .. } => {
            let is_it = LARGE.iter().any(|ty| code.is_named(&format!("{ty}::from")));
            is_it && !code.args().into_iter().any(is_large)
        }
        _ => false,
    };
    // `let byte = r.read_u8()? as u64;`
    let is_made_wide = || left.made_from().is_some_and(is_wide);
    // Two bytes are not a lot.
    let is_far = match right.kind() {
        Kind::Literal(_) => right.text().parse().is_ok_and(|bits: u32| bits >= 16),
        _ => true,
    };
    code.text_of(op) == "<<" && is_far && (is_wide(left) || is_made_wide())
}

/// Whether a number becomes one of many in a list. After that, we no longer know which one
/// is which.
fn is_put_in_a_list(code: Code) -> bool {
    let Some(parent) = code.parent() else {
        return false;
    };
    let is_put = match parent.kind() {
        Kind::MethodCall { args, .. } => {
            let puts = ["extend", "insert", "push", "push_back", "push_front"];
            let is_it = puts.contains(&parent.name()) && parent.sure_targets().is_empty();
            is_it && args.iter().any(|&arg| parent.at(arg) == code)
        }
        Kind::Assign { target, value, .. } => {
            let mut target = parent.at(*target).inside();
            parent.at(*value) == code
                && target.any(|part| matches!(part.kind(), Kind::Index { .. }))
        }
        _ => false,
    };
    let is_number = || {
        code.type_of()
            .is_none_or(|ty| LARGE.contains(&ty.name.as_str()))
    };
    is_put && !matches!(code.kind(), Kind::New { .. }) && is_number()
}

/// The number that decides how much memory some code reserves.
fn size(code: Code) -> Option<Code> {
    let args = code.args();
    let first = args.first().copied();
    // One of your own is a function like any other. But with `impl Pool for String`, its
    // `with_capacity` is not what `String::with_capacity` calls.
    let is_known = |ty: &&str| code.is_named(&format!("{ty}::with_capacity"));
    let is_own = || !code.sure_targets().is_empty() && !LISTS.iter().any(is_known);
    match code.kind() {
        Kind::Macro { .. } if code.is_named("vec") => match args[..] {
            // `vec![0; count]`
            [list] => match list.kind() {
                Kind::Repeat { count, .. } => Some(list.at(*count)),
                _ => None,
            },
            _ => None,
        },
        Kind::Call { .. } | Kind::MethodCall { .. } => {
            let is_it = match (code.name(), args.len()) {
                (
                    "with_capacity"
                    | "with_capacity_and_hasher"
                    | "with_capacity_in"
                    | "zeroed"
                    | "new_uninit_slice"
                    | "new_zeroed_slice",
                    _,
                ) => matches!(code.kind(), Kind::Call { .. }),
                ("reserve" | "reserve_exact" | "repeat", 1) => {
                    matches!(code.kind(), Kind::MethodCall { .. })
                }
                ("resize" | "resize_with", 2) => fills_a_list(code, args[1]),
                _ => false,
            };
            first.filter(|_| is_it && !is_own())
        }
        _ => None,
    }
}

/// Whether `x.resize(count, item)` is the one of a list. An image has one too.
fn fills_a_list(call: Code, item: Code) -> bool {
    let list = call.receiver();
    list.is_some_and(|list| match list.type_of() {
        Some(_) => LISTS.iter().any(|ty| list.has_type(ty)),
        None => match item.kind() {
            Kind::Literal(_) | Kind::Closure { .. } => true,
            _ => item.name() == "default",
        },
    })
}

/// Whether a value can never be large, whatever is in the data, or does not say how many there
/// are of something.
fn is_small(code: Code) -> bool {
    let is_a_name = || {
        let words = words(code.name());
        words
            .last()
            .is_some_and(|word| NAMES.contains(&word.as_ref()))
    };
    match code.kind() {
        Kind::Path { .. } | Kind::Field { .. } if is_a_name() => true,
        Kind::Macro { .. } => code.is_named("format"),
        // The rest of the bytes, and a small number out of them.
        Kind::Call { .. } if SMALL_READS.contains(&code.name()) => true,
        Kind::Path { .. }
        | Kind::Field { .. }
        | Kind::Call { .. }
        | Kind::MethodCall { .. }
        | Kind::OrReturn { .. }
        | Kind::Cast { .. } => code.type_of().is_some_and(|ty| {
            let name = ty.name.rsplit("::").next().unwrap_or_default();
            SMALL.contains(&name) || NO_NUMBERS.contains(&name)
        }),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check;

    #[test]
    fn examples_fit() {
        check(HugeAllocation).examples_fit();
    }

    fn finds(code: &str, count: usize) {
        check(HugeAllocation).file("src/lib.rs", code).finds(count);
    }

    /// Most projects read no numbers, and that is no mistake.
    #[test]
    fn nothing_to_find_is_no_problem() {
        let rule = check(HugeAllocation).file("src/lib.rs", "fn f() {}");
        assert_eq!(rule.problems(), Vec::<String>::new());
    }

    #[test]
    fn memory_for_a_number_from_the_data() {
        for code in [
            "fn f(r: R) { let n = r.read_u32::<BigEndian>()?; let v = vec![0; n as usize]; }",
            "fn f(r: R) { let n = r.read_u32().await?; let v = Vec::with_capacity(n as usize); }",
            "fn f(mut b: impl Buf) { let n = b.get_u32_le() as usize; let v: Vec<u8> = Vec::with_capacity(n * 4); }",
            "fn f(mut b: Bytes) { let n = b.try_get_u64()?; s.reserve(n as usize); }",
            "fn f(b: &[u8]) { let n = u32::from_be_bytes(b[0..4].try_into()?); BytesMut::with_capacity(n as usize); }",
            "fn f(b: &[u8]) { let n = BigEndian::read_u32(b); let mut v = Vec::new(); v.resize(n as usize, 0); }",
            "fn f(i: &[u8]) { let (i, n) = be_u32(i)?; let v = String::with_capacity(n as usize); }",
            "fn f(i: &mut &[u8]) { let n = be_u32.parse_next(i)?; let v = VecDeque::with_capacity(n as usize); }",
            "fn f(r: R) { let n = leb128::read::unsigned(&mut r)?; let v = Vec::with_capacity(n as usize); }",
            "fn f(r: R) { let n: usize = r.read_varint()?; let m = HashMap::with_capacity(n); }",
            "struct H { n: u32 } fn h(r: R) -> Result<H> { Ok(H { n: r.read_u32()? }) }
                fn f(r: R) { let h = h(r)?; let v = vec![0u8; h.n as usize]; }",
            "fn f(r: R) { let n = r.read_u32()?; g(n as usize); } fn g(n: usize) { Vec::with_capacity(n); }",
            "fn f(b: &[u8]) { let mut n = 0; for x in b { n |= (*x as usize) << shift; } Vec::with_capacity(n); }",
            "fn f(r: R) { let mut n = 0; for i in 0..8 { let b = r.read_u8()? as u64; n |= b << (8 * i); } Vec::with_capacity(n); }",
            "fn f(b: &[u8]) { Vec::with_capacity(u32::from(b[0]) << 16 | u32::from(b[1])); }",
            // Your own functions do not change what the others do.
            "trait W { fn with_capacity(n: usize) -> Self; } impl W for String { fn with_capacity(n: usize) -> Self { x } }
                fn f(r: R) { String::with_capacity(r.read_u32()? as usize); }",
            "struct S; impl S { fn push(&mut self, n: usize) { Vec::with_capacity(n); } }
                fn f(r: R, s: &mut S) { s.push(r.read_u32()? as usize); }",
            "fn f(b: &[u8]) { let n = b.try_into().map(u32::from_be_bytes)?; Vec::with_capacity(n as usize); }",
            // Nobody knows what these stand for, so they can be a list.
            "fn f(r: R) { let n = r.read_u32()?; let mut v = Box::new(make()); v.resize(n as usize, 0); }",
            "fn f(r: R) { let n = r.read_u32()?; let mut v = lib::Buffer::new(make()); v.resize(n as usize, 0); }",
        ] {
            finds(code, 1);
        }
    }

    /// The model never sees a number that the rule wrongly takes for limited.
    #[test]
    fn a_check_that_is_no_limit() {
        for check in [
            "if n == 0 { return Err(E); }",
            "if n < 4 { return Err(E); }",
            "if other > MAX { return Err(E); }",
            "debug_assert!(n < MAX);",
            "let m = r.read_u64()?; if m > MAX { return Err(E); }",
            "{ let n = r.len(); if n > MAX { return Err(E); } }",
            // It goes on.
            "if n > MAX { warn!(\"large\"); }",
            "if n > MAX { is_large = true; }",
            "let checked = if n > MAX { Err(E) } else { Ok(()) }; log(checked);",
            "let check = || if n > MAX { return Err(E) } else { Ok(()) };",
            "loop { if n > MAX { break; } }",
            // Not always checked.
            "if a { if n > MAX { return Err(E); } }",
            "if a && n > MAX { return Err(E); }",
            "if a { log(); } else if n > MAX { return Err(E); }",
            "match a { A => if n > MAX { return Err(E); }, _ => {} }",
            "match a { A if n > MAX => return Err(E), _ => {} }",
            "let part = match a { A => &data[..n], _ => data };",
            "trace!(\"{:?}\", &data[..n]);",
            // Another number after that.
            "if n > MAX { return Err(E); } n = r.read_u64()?;",
            "if n > MAX { return Err(E); } n *= r.read_u64()?;",
            "if n > MAX { return Err(E); } r.read_to(&mut n)?;",
            "if n > MAX { n = r.read_u64()?; }",
            // Not a limit.
            "if n > usize::MAX as u64 { return Err(E); }",
            "if n > 0xffff_ffff { return Err(E); }",
            "if n > HUGE { return Err(E); }",
            "let n = n.min(u64::MAX);",
            "if !(4..).contains(&n) { return Err(E); }",
            "if !seen.contains(&n) { return Err(E); }",
            // It says little about the number itself.
            "if n % 4 != 0 { return Err(E); }",
            "let odd = n & 1; if odd != 0 { return Err(E); }",
            "if n as u8 > 3 { return Err(E); }",
            "if n.wrapping_mul(8) > MAX { return Err(E); }",
            "if end - n > MAX { return Err(E); }",
            // The limit is in the data too.
            "let m = r.read_u64()?; if n > m { return Err(E); }",
            "let m = r.read_u64()?; if n != m { return Err(E); }",
            "let m = r.read_u64()?; let n = n.min(m);",
            // Your own, which can do anything.
            "ensure!(n <= MAX);",
            "let n = min(n, MAX);",
        ] {
            let code = format!(
                "const HUGE: u64 = 4 * 1024 * 1024 * 1024; fn min(a: u64, b: u64) -> u64 {{ a }}
                macro_rules! ensure {{ ($c:expr) => {{ if !$c {{ warn!() }} }} }}
                fn f(r: R) {{ let mut n = r.read_u64()?; {check} let v = vec![0; n as usize]; }}"
            );
            finds(&code, 1);
        }
    }

    #[test]
    fn a_check_that_is_no_limit_in_other_code() {
        for code in [
            // The next round has another number.
            "fn f(r: R) { let mut v = Vec::new(); let mut n = r.read_u64()?; if n > MAX { return Err(E); }
                loop { v.resize(n as usize, 0); n = r.read_u64()?; } }",
            "struct H { n: u32, all: u32 } fn h(r: R) -> Result<H> { Ok(H { n: r.read_u32()?, all: r.read_u32()? }) }
                fn f(r: R) { let h = h(r)?; if h.n > h.all { return Err(E); } let v = vec![0; h.n as usize]; }",
            "struct H { n: u32 } fn head(r: R) -> Result<H> { Ok(H { n: r.read_u32()? }) }
                fn f(r: R) { let mut h = head(r)?; if h.n > MAX { return Err(E); } h = head(r)?; let v = vec![0; h.n as usize]; }",
            // `-1 as usize` is huge.
            "fn f(r: R) { let n = r.read_i32()?; if n > MAX { return Err(E); } let v = vec![0; n as usize]; }",
            "struct D { r: R } impl D { fn n(&mut self) -> usize { self.r.read_u32() as usize }
                fn f(&mut self) { if self.n() > MAX { return Err(E); } let v = vec![0; self.n()]; } }",
        ] {
            finds(code, 1);
        }
    }

    /// Numbers that are not how many there are of something.
    #[test]
    fn a_number_that_is_no_count() {
        for code in [
            // Two numbers of our own in one.
            "fn f(shard: u32, n: u32) { let key = (shard as u64) << 32 | n as u64; Vec::with_capacity(key as usize); }",
            "fn f(shard: u32) { Vec::with_capacity((u64::from(shard) << 32) as usize); }",
            // It says which one.
            "fn f(r: R) { let table_id = r.read_u32()?; let v = vec![0; table_id as usize]; }",
            "struct H { hash: u64 } fn f(r: R) { let h = H { hash: r.read_u64()? }; Vec::with_capacity(h.hash as usize); }",
            // Then it is a text.
            "fn f(r: R) { let n = r.read_u64()?; let name = format!(\"{n:x}\"); Vec::with_capacity(size(name)); }
                fn size(name: String) -> usize { name }",
            // What is left is not more than there was.
            "fn f(r: R, all: &[u8]) { let n = r.read_u32()? as usize; Vec::with_capacity(all.len().saturating_sub(n)); }",
            "struct D { all: Vec<u8>, at: usize }
                impl D { fn left(&self) -> usize { self.all.len().saturating_sub(self.at) }
                    fn go(&mut self, r: R) { self.at = r.read_u32()? as usize; }
                    fn f(&mut self, r: R) { self.go(r); let n = r.read_u32()? as usize; Vec::with_capacity(n.min(self.left())); } }",
        ] {
            finds(code, 0);
        }
        for code in [
            "fn f(b: &[u8]) { let n = (b[0] as u64) << 32 | b[1] as u64; Vec::with_capacity(n as usize); }",
            "fn f(high: u16) { Vec::with_capacity((u64::from(high) << 16) as usize); }",
            "fn f(r: R) { let n = r.read_u32()? as usize; Vec::with_capacity(n.saturating_sub(4)); }",
            "fn f(r: R) { let id_count = r.read_u32()?; let v = vec![0; id_count as usize]; }",
        ] {
            finds(code, 1);
        }
    }

    #[test]
    fn a_limit_is_fine() {
        for check in [
            "if n > MAX { return Err(E); }",
            "if n as usize > MAX { return Err(E); }",
            "if usize::try_from(n)? > MAX { return Err(E); }",
            "if MAX < n { bail!(\"large\"); }",
            "if !(n <= MAX) { return Err(E); }",
            "if n == 0 || n > MAX { return Err(E); }",
            "if r.len() < n as usize { return Err(E); }",
            "if r.len() != n as usize { return Err(E); }",
            "if n > MAX { Err(E)? }",
            "match n { _ if n > MAX => return Err(E), _ => {} }",
            "if n > MAX { n = MAX; }",
            "if !(1..=MAX).contains(&n) { return Err(E); }",
            "ensure!(n <= MAX, \"large\");",
            "assert!(n <= MAX);",
            "let total = n.checked_mul(4)?; if total > MAX { return Err(E); }",
            "let all = r.read_u64()?; if all > MAX { return Err(E); } if n > all { return Err(E); }",
            "let data = &data[..n as usize];",
            "let n = n.min(MAX);",
            "let n = std::cmp::min(n, MAX);",
            "let n = n.clamp(1, MAX);",
            "let n = n % 100;",
            "let n = n & 0xff;",
            "let n = n as u16;",
            "let n: u16 = n.try_into()?;",
        ] {
            let code = format!(
                "use anyhow::{{bail, ensure}};
                fn f(r: R) {{ let mut n = r.read_u64()?; {check} let v = vec![0; n as usize]; }}"
            );
            finds(&code, 0);
        }
    }

    #[test]
    fn a_limit_around_it_is_fine() {
        for code in [
            "fn f(r: R) { let n = r.read_u64()?; if n <= MAX { let v = vec![0; n as usize]; } }",
            "fn f(r: R) { let n = r.read_u64()? as usize; if n > MAX { return Err(E); } let v = vec![0; n]; }",
            "fn f(r: R) { let n = r.read_u64()?; if n > MAX { warn!() } else { let v = vec![0; n as usize]; } }",
            "fn f(r: R) { let v = match r.read_u64()? { n if n <= MAX => vec![0; n as usize], _ => vec![] }; }",
            "fn n(r: R) -> Result<u64> { let n = r.read_u64()?; if n > MAX { return Err(E); } Ok(n) }
                fn f(r: R) { let v = vec![0; n(r)? as usize]; }",
            "fn f(r: R) { let mut n = r.read_u64()?; if n > MAX { return Err(E); }
                while n > 0 { let mut v = vec![0; n as usize]; n -= r.read(&mut v)?; } }",
            "fn f(r: R) { let n = r.read_i32()?; if n < 0 || n > MAX { return Err(E); } let v = vec![0; n as usize]; }",
        ] {
            finds(code, 0);
        }
    }

    /// The question is for these.
    #[test]
    fn other_limits_are_not_known() {
        for check in [
            "if let Some(max) = max && n > max { return Err(E); }",
            "let data = data.get(..n as usize)?;",
            "check(n)?;",
        ] {
            let code = format!(
                "fn f(r: R) {{ let n = r.read_u64()?; {check} let v = vec![0; n as usize]; }}"
            );
            finds(&code, 1);
        }
    }

    #[test]
    fn small_numbers_and_other_code_are_left_alone() {
        for code in [
            "fn f(r: R) { let n = r.read_u16::<BigEndian>()?; let v = vec![0; n as usize]; }",
            "fn f(r: R) { let n = r.read_u8()?; let v = Vec::with_capacity(n as usize); }",
            "fn f(b: &[u8]) { let n = u16::from_be_bytes([b[0], b[1]]); let v = vec![0; n as usize]; }",
            "fn f(i: &[u8]) { let (i, a) = be_u32(i)?; let (i, n) = be_u16(i)?; let v = vec![0; n as usize]; }",
            "fn f(r: R) { let n = r.read_u32()?; let v = vec![0, n]; let v = vec![(0, n)]; }",
            "fn f(r: R) { let n = r.read_u32()?; let v = vec![n; 4]; }",
            "fn f(r: R) { let n = r.read_u32()?; let v = vec![(0, n)]; }",
            "fn f(r: R) { let n = r.read_u32()?; let v = vec![0, /* ; */ n]; }",
            "fn f(r: R) { let n = r.read_u32()?; image.resize(n, height); }",
            "fn f(r: R) { let n = r.read_u32()?; let mut v = Vec::new(); for _ in 0..n { v.push(r.read_u8()?); } }",
            "fn f(r: R) { let n = r.read_u32()?; let mut v = Vec::new(); r.take(n as u64).read_to_end(&mut v)?; }",
            "fn f(b: &[u8]) { let n = b.len(); let v = vec![0; n]; }",
            "fn f(b: &[u8]) { let n = (b[0] as usize) << 8 | b[1] as usize; let v = vec![0; n]; }",
            "fn f(r: R) { let mut ids = vec![]; ids.push(r.read_u32()?); let v = vec![0; ids[0]]; }",
            "struct P; impl P { fn with_capacity(n: usize) -> P { P } } fn f(r: R) { P::with_capacity(r.read_u32()? as usize); }",
        ] {
            finds(code, 0);
        }
    }
}
