use std::collections::{HashMap, HashSet};

use zeroday_sdk::{
    Code, Example, Findings, FormatPart, Kind, Plugin, ProjectCx, Taint, value_of, words,
};

use super::allocation::{puts_bytes_together, reads_a_number, reads_one_of, with_arithmetic};
use super::{LOGS, LONG};

/// Reports code that panics if a file, a message or a text is not as expected. Somebody can
/// then stop the program, or at least the request, with a few bytes. There are three kinds:
///
/// - Text that is cut at a fixed byte, as in `&text[..200]` or `text.truncate(200)`. This
///   panics if byte 200 is in the middle of a character such as `é`. To fix it, use
///   `text.floor_char_boundary(200)`, or `text.get(..200)`.
/// - A number in the data that says where to cut the data, as in `data.split_at(length)`. To
///   fix it, use `split_at_checked` or `get`, or first compare it with the length.
/// - A function that gets bytes and returns a `Result`, but starts with `data[0]`,
///   `data.get_u32()` or `key.copy_from_slice(data)`, without a look at the length.
///
/// It goes by one function at a time. So it misses a number that one function reads and
/// another one uses. It also misses `table[number]`, `length - 4`, and a text if it cannot
/// tell that it is one. It leaves out text with a name such as `hash` or `id`, unless the
/// function gives an error for a wrong length, and very long functions. If a function
/// compares the number with the length, it trusts that, even if it then only writes a log.
pub struct PanicOnInput;

const ONLY_ASCII: &str = "Is it sure that the cut in `matched` is never in the middle of a character \
                          of more than one byte? Each of these is enough: the function, or one \
                          that it calls, stops if the text is not ASCII or has more than digits \
                          or harmless letters, the program itself made the text from a number, a \
                          time, a hash, hex, base64 or a UUID, or the place of the cut was found \
                          in the same text. To check only the length, to check another text, to \
                          check the text after the cut, or a name that says it is a date, a code \
                          or a key is not enough.";

const ENOUGH_DATA: &str = "Is it sure that the data is long enough for the number in `matched` \
                           where `function` uses it? Each of these is enough: this same number, \
                           or a sum with it, is compared with the length of the data that is \
                           left, and `function` stops or takes less if there is not enough, that \
                           many bytes are read or made first, the data is an array with room for \
                           every number that gets there, or the number says how many bytes it \
                           just read. The check can be in a function or macro that it calls. \
                           These are not enough: a check of another number, of the number with a \
                           maximum, with zero or with another number from the data, a check \
                           before other bytes are taken, one that only writes a log, or one that \
                           comes too late.";

const CUTS_TEXT: &str = "cuts text at a fixed byte, which panics in the middle of a character such \
                         as é. Use `floor_char_boundary` or `get`";
const TOO_FAR: &str = "panics if there is less data than a number in the data says. Compare it with \
                       the length first, or use `get`";
const TOO_SHORT: &str = "panics if there is not enough data, and nothing checks that before";
const OTHER_LENGTH: &str = "panics if the data has another length, and nothing checks that before";

/// Words in the name of a text that can only have ASCII characters.
const ASCII: &[&str] = &[
    "b64",
    "base64",
    "checksum",
    "commit",
    "digest",
    "digits",
    "fingerprint",
    "hash",
    "hex",
    "id",
    "md5",
    "oid",
    "rev",
    "sha",
    "sha1",
    "sha256",
    "sha512",
    "uuid",
];

/// Methods for characters of more than one byte. The others start with `is_ascii`.
const KNOWS_CHARACTERS: &[&str] = &[
    "ceil_char_boundary",
    "char_indices",
    "floor_char_boundary",
    "is_char_boundary",
];

/// Methods that only texts have.
const TRIMS: &[&str] = &[
    "trim",
    "trim_end",
    "trim_end_matches",
    "trim_matches",
    "trim_start",
    "trim_start_matches",
];

/// Methods that say something about how much data there is, or that do not panic.
const LOOKS: &[&str] = &[
    "as_array",
    "as_chunks",
    "bytes",
    "chars",
    "chunks",
    "chunks_exact",
    "contains",
    "ends_with",
    "find",
    "first",
    "first_chunk",
    "get",
    "get_mut",
    "has_remaining",
    "is_empty",
    "iter",
    "last",
    "last_chunk",
    "len",
    "position",
    "remaining",
    "resize",
    "rfind",
    "split_at_checked",
    "split_first",
    "split_first_chunk",
    "split_last",
    "split_last_chunk",
    "split_once",
    "starts_with",
    "strip_prefix",
    "strip_suffix",
    "windows",
];

/// Methods of slices, `Vec`, `Bytes` and `Buf` that panic if there is less data.
const TAKES: &[&str] = &[
    "advance",
    "copy_to_bytes",
    "split_at",
    "split_at_mut",
    "split_off",
    "split_to",
];

/// Methods that do not panic, or that make room for more.
const ASKS: &[&str] = &["get", "get_mut", "resize", "split_at_checked"];

/// Those that panic if the data has another length than they want.
const COPIES: &[&str] = &["clone_from_slice", "copy_from_slice"];
const FROM_SLICE: &[&str] = &[
    "GenericArray::clone_from_slice",
    "GenericArray::from_slice",
    "Key::from_slice",
    "Nonce::from_slice",
    "XNonce::from_slice",
];

const SMALL_TYPES: &[&str] = &["i16", "i8", "u16", "u8"];

/// Methods of a `Result` or an `Option` that a number does not have.
const OPENS: &[&str] = &[
    "and_then",
    "expect",
    "is_ok",
    "is_some",
    "map",
    "map_err",
    "ok",
    "ok_or",
    "ok_or_else",
    "unwrap",
    "unwrap_or",
    "unwrap_or_default",
    "unwrap_or_else",
];

/// What `bytes::Buf` can read with `get_`.
const BUF_TYPES: &[&str] = &[
    "f32", "f64", "i128", "i16", "i32", "i64", "i8", "u128", "u16", "u32", "u64", "u8",
];

/// Types of an input with bytes.
const BYTES: &[&str] = &["Bytes", "BytesMut", "Vec<u8>", "[u8]"];

const COMPARES: &[&str] = &["!=", "<", "<=", "==", ">", ">="];

impl Plugin for PanicOnInput {
    fn id(&self) -> &'static str {
        "panic-on-input"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        for cut in only_first(cx.find(cuts_text), |cut| Some(cut_of(cut)?.0)) {
            out.report(cut, CUTS_TEXT)
                .dismiss_if_yes("only_ascii", ONLY_ASCII);
        }
        for code in only_first(cx.find(|code| needed(code).is_some()), needed) {
            if !needed(code).is_some_and(|data| is_unknown(code, data)) {
                continue;
            }
            let message = match copies(code) {
                Some(_) => OTHER_LENGTH,
                None => TOO_SHORT,
            };
            out.report(code, message);
        }
        self.follow_numbers(cx, out);
    }

    fn examples(&self) -> Vec<Example> {
        let all = [cuts(), safe_cuts(), numbers(), safe_numbers()];
        all.into_iter().flatten().collect()
    }
}

impl PanicOnInput {
    /// From where a number is read out of the data to where it says how much of it to take.
    fn follow_numbers(&self, cx: &ProjectCx, out: &mut Findings) {
        let is_safe = |code: Code| {
            let is_shorter = min_of(code)
                .into_iter()
                .any(|side| measured(side).is_some());
            // After a number was put in a list, we no longer know which one is which.
            let is_in_list = matches!(code.kind(), Kind::Index { .. });
            is_shorter || is_in_list || is_how_much_was_read(code)
        };
        let mut sinks: Vec<Code> = Vec::new();
        let mut checks = HashMap::new();
        for cut in cx.find(|code| taken(code).is_some()) {
            let Some(((data, end), function)) = taken(cut).zip(function_of(cut)) else {
                continue;
            };
            let checks = checks.entry(function);
            let checks: &Vec<Code> = checks.or_insert_with(|| checks_in(function));
            if !is_safe(end) && !is_enough(cut, data, end, checks) {
                sinks.push(end);
            }
        }
        let sources = cx.find(|code| {
            reads_a_number(code)
                || puts_bytes_together(code)
                || reads_a_small_number(code)
                || is_a_byte(code)
        });
        if sinks.is_empty() || sources.is_empty() {
            return;
        }
        let safe = cx.find(is_safe);
        let mut numbers = Taint::new()
            .fast()
            .unknown_is_clean()
            .source(value_of(sources))
            .sink(value_of(sinks));
        numbers = with_arithmetic(numbers);
        if !safe.is_empty() {
            numbers = numbers.cleaned_by(value_of(safe));
        }
        for route in cx.taint(numbers.names_so_far_are_from_libraries()) {
            out.report_route(&route, TOO_FAR)
                .dismiss_if_yes("enough_data", ENOUGH_DATA);
        }
    }
}

/// The first place in each function that is about the same data.
fn only_first<'a>(codes: Vec<Code<'a>>, data: fn(Code<'a>) -> Option<Code<'a>>) -> Vec<Code<'a>> {
    let mut seen = HashSet::new();
    let mut is_new = |code: &Code<'a>| {
        let name = data(*code).map(|data| data.without_casts().text());
        seen.insert((code.function(), name))
    };
    codes.into_iter().filter(|code| is_new(code)).collect()
}

/// The function around some code, but none that takes too long to look through.
fn function_of(code: Code) -> Option<Code> {
    code.function()
        .filter(|function| function.text().len() <= LONG)
}

fn is_same(a: Code, b: Code) -> bool {
    a.text() == b.text() && a.created_by() == b.created_by()
}

/// The variables and fields in some code.
fn variables<'a>(code: Code<'a>) -> impl Iterator<Item = Code<'a>> {
    code.inside().filter(|part| match part.kind() {
        Kind::Path { .. } => part.created_by().is_some(),
        kind => matches!(kind, Kind::Field { .. }),
    })
}

/// The variables in some code, and those that they were made from. What comes out of
/// something like `hex::decode` is new.
fn origins(code: Code) -> Vec<Code> {
    follow(code, |by| !by.inside().any(decodes))
}

/// The variables in some code, and those that they are the sum of.
fn summed(code: Code) -> Vec<Code> {
    follow(code, is_sum)
}

/// Whether some code only adds up variables and numbers, as in `start + 4 * count as usize`.
fn is_sum(code: Code) -> bool {
    code.inside().all(|part| {
        matches!(
            part.kind(),
            Kind::Binary { .. }
                | Kind::Cast { .. }
                | Kind::Field { .. }
                | Kind::Literal(_)
                | Kind::NamedType { .. }
                | Kind::Path { .. }
        )
    })
}

/// The variables in some code, and those that they were made from if `goes_on` says so.
fn follow(code: Code, goes_on: fn(Code) -> bool) -> Vec<Code> {
    const MOST: usize = 30;

    let mut found: Vec<Code> = Vec::new();
    let mut todo = vec![code];
    while let Some(code) = todo.pop()
        && found.len() < MOST
    {
        for part in variables(code) {
            // One line can have thousands of them.
            if found.len() == MOST {
                break;
            }
            if !has(&found, part) {
                found.push(part);
                todo.extend(part.made_from().filter(|&by| goes_on(by)));
            }
        }
    }
    found
}

fn has(all: &[Code], code: Code) -> bool {
    all.iter().any(|&one| is_same(one, code))
}

/// The sign and both sides of a comparison.
fn compared<'a>(code: Code<'a>) -> Option<(&'a str, [Code<'a>; 2])> {
    match *code.kind() {
        Kind::Binary { op, left, right } if COMPARES.contains(&code.text_of(op)) => {
            Some((code.text_of(op), [code.at(left), code.at(right)]))
        }
        _ => None,
    }
}

/// The `data` in `data.len()`.
fn measured(code: Code) -> Option<Code> {
    let is_it = matches!(code.name(), "len" | "remaining");
    code.receiver().filter(|_| is_it).map(Code::without_casts)
}

/// Both sides of `a.min(b)` and `min(a, b)`.
fn min_of(code: Code) -> Vec<Code> {
    let sides = code.receiver().into_iter().chain(code.args());
    sides.filter(|_| code.name() == "min").collect()
}

/// The number in `200`, but not the one in `2 * 100`.
fn written_number(code: Code) -> Option<u128> {
    let is_plain = matches!(code.kind(), Kind::Literal(_));
    code.number().filter(|_| is_plain)
}

/// Whether it is a number larger than zero, or a constant.
fn is_fixed(code: Code) -> bool {
    match code.kind() {
        Kind::Path { .. } => code.created_by().is_none(),
        _ => written_number(code).is_some_and(|number| number > 0),
    }
}

/// The text and the end in `&text[..end]` and `text.truncate(end)`.
fn cut_of(code: Code) -> Option<(Code, Code)> {
    match *code.kind() {
        Kind::Index { of, index } => Some((code.at(of), code.at(index).range_ends()?.1?)),
        Kind::MethodCall {
            receiver, ref args, ..
        } => {
            let is_it = matches!(code.name(), "split_at" | "split_off" | "truncate");
            let end = args.first().filter(|_| is_it && args.len() == 1)?;
            Some((code.at(receiver), code.at(*end)))
        }
        _ => None,
    }
}

/// Whether some code cuts a text at a byte that has nothing to do with what is in it.
fn cuts_text(cut: Code) -> bool {
    let Some(((text, end), function)) = cut_of(cut).zip(function_of(cut)) else {
        return false;
    };
    let is_text = ["String", "str"].iter().any(|ty| text.has_type(ty))
        || text
            .made_from()
            .is_some_and(|by| TRIMS.contains(&by.name()));
    if !is_text && !(text.type_of().is_none() && is_shown(cut)) {
        return false;
    }
    // The `max` in `max - 3`.
    let limit = match *end.kind() {
        Kind::Binary { op, left, .. } if end.text_of(op) == "-" => end.at(left),
        Kind::MethodCall { receiver, .. } if end.name() == "saturating_sub" => end.at(receiver),
        _ => end,
    };
    // `text.len().min(200)`, but not `end.min(text.len())`
    let sides = min_of(limit.made_from().unwrap_or(limit));
    let is_own = |side: &Code| measured(*side).is_some_and(|of| is_same(of, text.without_casts()));
    let is_shorter = sides.iter().any(is_own) && sides.iter().any(|&side| is_fixed(side));
    // It was found in the text, as in `let end = text.find(':')`.
    let is_found = !is_shorter && has(&origins(limit), text.without_casts());
    if is_counted_up(limit) || is_found || written_number(limit) == Some(0) {
        return false;
    }
    let lengths = lengths_of(text, function);
    let is_compared = lengths.iter().any(|(_, length)| {
        let is_number = is_fixed(*length) || written_number(*length).is_some();
        length.text() == limit.text() || is_number && is_fixed(limit)
    });
    let is_truncated = is_text && cut.name() == "truncate" && is_fixed(limit);
    // After `hash.len() != 60`, it is what somebody sent, and not a hash that we made.
    // The same if it gives an error after `id.len() < 8`.
    let is_input = lengths.iter().any(|&(sign, _)| match sign {
        "!=" | "==" => true,
        _ => sign == "<" && can_fail(function),
    });
    let names = [text.without_casts().name(), function.name()];
    let mut names = names.into_iter().flat_map(words);
    (is_compared || is_shorter || is_truncated)
        && (is_input || !names.any(|word| ASCII.contains(&&*word)))
        && !knows_characters(function, text)
}

/// Whether somebody counts up to a place in a text, maybe one character at a time.
fn is_counted_up(limit: Code) -> bool {
    let pattern = match limit.created_by().map(Code::kind) {
        Some(&Kind::Let { pattern, .. }) => limit.at(pattern),
        _ => return false,
    };
    matches!(pattern.kind(), Kind::Binding { mutable: true, .. })
}

/// What a function compares the length of a text with, and how. In `text.len() > max` and
/// `text.chars().count() > max`, that is `>` and `max`.
fn lengths_of<'a>(text: Code, function: Code<'a>) -> Vec<(&'a str, Code<'a>)> {
    let comparisons = function.inside().filter_map(compared);
    let sides = comparisons.flat_map(|(sign, [a, b])| [(sign, a, b), (sign, b, a)]);
    let about_text = sides.filter(|&(_, side, _)| {
        let of = measured(side).or_else(|| counted(side));
        of.is_some_and(|of| is_same(of, text.without_casts()))
    });
    about_text.map(|(sign, _, length)| (sign, length)).collect()
}

/// The `text` in `text.chars().count()`.
fn counted(code: Code) -> Option<Code> {
    let chars = code.receiver().filter(|_| code.name() == "count")?;
    chars
        .receiver()
        .filter(|_| chars.name() == "chars")
        .map(Code::without_casts)
}

/// Whether a function has something like `text.is_char_boundary(at)` or
/// `text.bytes().all(|byte| byte.is_ascii_digit())`.
fn knows_characters(function: Code, text: Code) -> bool {
    let all = origins(text);
    let knows = |code: &Code| {
        code.name().starts_with("is_ascii") || KNOWS_CHARACTERS.contains(&code.name())
    };
    function.inside().filter(knows).any(|code| {
        let mut owners = code.around().chain([code]).filter_map(Code::receiver);
        owners.any(|owner| variables(owner).any(|one| has(&all, one)))
    })
}

/// Whether a function can say that something is wrong with its input.
fn can_fail(function: Code) -> bool {
    match *function.kind() {
        Kind::Function {
            result: Some(result),
            ..
        } => {
            let result = function.at(result).text();
            result.contains("Result") || result.contains("Option")
        }
        _ => false,
    }
}

/// Whether what some code gives is surely a text, as in `format!("{}", &text[..8])`.
fn is_shown(code: Code) -> bool {
    let mut code = code;
    while let Some(parent) = code.parent()
        && matches!(parent.kind(), Kind::Borrow { .. })
    {
        code = parent;
    }
    let Some(parent) = code.parent() else {
        return false;
    };
    match parent.kind() {
        Kind::MethodCall { .. } => matches!(parent.name(), "push_str" | "to_string"),
        Kind::Macro { .. } => {
            let args = parent.args();
            let mut parts = args.iter().flat_map(|arg| arg.format_parts());
            parts.any(|part| match part {
                FormatPart::Value {
                    arg: Some(arg),
                    style: "",
                } => args[arg] == code,
                _ => false,
            })
        }
        _ => false,
    }
}

/// The `data` in `key.copy_from_slice(data)` and `Nonce::from_slice(data)`.
fn copies(code: Code) -> Option<Code> {
    let &[data] = &code.args()[..] else {
        return None;
    };
    // `out[at..at + data.len()].copy_from_slice(data)` makes room for all of it.
    let mut lengths = code.receiver().into_iter().flat_map(Code::inside);
    if lengths.any(|part| measured(part).is_some_and(|of| is_same(of, data.without_casts()))) {
        return None;
    }
    let is_it = match code.kind() {
        Kind::MethodCall { .. } => COPIES.contains(&code.name()),
        Kind::Call { .. } => FROM_SLICE.iter().any(|name| code.is_named(name)),
        _ => false,
    };
    is_it.then_some(data)
}

/// The `data` in `data[0]`, `data[..4]`, `data[data.len() - 4..]`, `data.get_u32()` and
/// others that panic if there is less.
fn needed(code: Code) -> Option<Code> {
    match *code.kind() {
        Kind::Index { of, index } => {
            let (data, index) = (code.at(of), code.at(index));
            let is_from_end = |part: Code| match *part.kind() {
                Kind::Binary { op, left, right } => {
                    let of = measured(part.at(left));
                    let is_own = of.is_some_and(|of| is_same(of, data.without_casts()));
                    part.text_of(op) == "-" && is_own && is_fixed(part.at(right))
                }
                _ => false,
            };
            let is_it = match index.range_ends() {
                Some((_, Some(end))) if is_fixed(end) => true,
                Some((Some(start), None)) if is_fixed(start) => true,
                Some(_) => index.inside().any(is_from_end),
                None => written_number(index).is_some() || is_from_end(index),
            };
            is_it.then_some(data)
        }
        Kind::MethodCall {
            receiver, ref args, ..
        } => {
            let ty = code.name().strip_prefix("get_").unwrap_or_default();
            let ty = ty.trim_end_matches("_le").trim_end_matches("_ne");
            let is_it = match args[..] {
                [] => BUF_TYPES.contains(&ty) && !is_another_read(code),
                [end] => TAKES.contains(&code.name()) && is_fixed(code.at(end)),
                _ => false,
            };
            is_it.then(|| code.at(receiver)).or_else(|| copies(code))
        }
        _ => copies(code),
    }
}

/// Whether `data.get_u8()` is not the one of `bytes`, which gives a number and nothing else. One
/// that gives a `Result` does not panic.
fn is_another_read(code: Code) -> bool {
    let is_opened = code.parent().is_some_and(|parent| match *parent.kind() {
        Kind::OrReturn { .. } | Kind::Await { .. } => true,
        Kind::MethodCall { receiver, .. } => {
            parent.at(receiver) == code && OPENS.contains(&parent.name())
        }
        _ => false,
    });
    let is_no_number = || {
        code.type_of()
            .is_some_and(|ty| !BUF_TYPES.contains(&ty.name.as_str()))
    };
    is_opened || is_no_number() || !code.possible_targets().is_empty()
}

/// Whether some data can have any length, as far as the function around `code` knows, and
/// whether it can say that something is wrong with it.
fn is_unknown(code: Code, data: Code) -> bool {
    let data = data.without_casts();
    let Some((function, by)) = function_of(code).zip(data.created_by()) else {
        return false;
    };
    let is_bytes = match *by.kind() {
        Kind::Param { ty: Some(ty), .. } => {
            let ty = by.at(ty).text();
            let own = ty.trim_start_matches('&').trim_start_matches("mut ");
            // `buffer: B` with `B: Buf`
            let is_generic = own.len() == 1 && function.text().contains("Buf");
            let is_buffer = code.name().starts_with("get_") && (ty.contains("Buf") || is_generic);
            is_buffer || BYTES.iter().any(|bytes| own.starts_with(bytes))
        }
        Kind::Let {
            value: Some(value), ..
        } => by.at(value).inside().any(decodes),
        _ => false,
    };
    // One inside of another function is a helper for it.
    let is_helper = function.function().is_some();
    is_bytes
        && can_fail(function)
        && !is_helper
        && !is_looked_at(data, code)
        && !is_known_to_callers(function, by)
}

/// Whether some code turns text into bytes, which can be as many as somebody wants.
fn decodes(code: Code) -> bool {
    let engine = code.receiver().map_or("", Code::name);
    let is_base64 = engine.contains("STANDARD") || engine.contains("URL_SAFE");
    let names = ["base64::decode", "bs58::decode", "hex::decode"];
    code.name() == "decode" && (is_base64 || names.iter().any(|name| code.is_named(name)))
}

/// Whether a function looks at how long some data is before some code, or gives it to
/// something else that can do that.
fn is_looked_at(data: Code, before: Code) -> bool {
    let Some(function) = function_of(before) else {
        return true;
    };
    let all = origins(data);
    let is_it = |code: Code| all.iter().any(|&one| is_same(one, code.without_casts()));
    let is_inside = |code: Code| before.inside().any(|part| part == code);
    // `before` can be in one of its branches.
    let starts_before =
        |code: Code| code.contains(before) || code.is_written_before(before) && !is_inside(code);
    let has_it = |code: Code| code.args().into_iter().any(is_it);
    let is_logged = |code: Code| {
        let is_log =
            |code: Code| matches!(code.kind(), Kind::Macro { .. }) && LOGS.contains(&code.name());
        code.around().chain([code]).any(is_log)
    };
    let looks = |code: Code| match *code.kind() {
        Kind::MethodCall { receiver, .. } => {
            let looks = LOOKS.contains(&code.name()) && is_it(code.at(receiver));
            (looks || has_it(code)) && code.is_written_before(before) && !is_inside(code)
        }
        Kind::Call { .. } => has_it(code) && code.is_written_before(before) && !is_inside(code),
        Kind::Macro { .. } => {
            let mut parts = code.args().into_iter().flat_map(Code::inside);
            code.is_written_before(before) && parts.any(is_it)
        }
        // `match data { [first, rest @ ..] => .. }`
        Kind::Match { on, .. } => is_it(code.at(on)) && starts_before(code),
        Kind::LetCondition { pattern, value } => {
            let is_list = code.at(pattern).text().contains('[');
            is_list && is_it(code.at(value)) && starts_before(code)
        }
        _ => false,
    };
    function
        .inside()
        .any(|code| looks(code) && !is_logged(code))
}

/// Whether all who call a private function look at the length of an input, or give it a part
/// or a field, which often has a fixed length.
fn is_known_to_callers(function: Code, input: Code) -> bool {
    let Kind::Function { params, .. } = function.kind() else {
        return false;
    };
    let is_self = |param: Code| {
        let name = param.text().split(':').next().unwrap_or_default();
        name.trim_end().ends_with("self")
    };
    let params = params.iter().map(|&param| function.at(param));
    let mut params = params.filter(|&param| !is_self(param));
    let Some(number) = params.position(|param| param == input) else {
        return false;
    };
    let is_of_trait = function.parent().and_then(Code::interface).is_some();
    if function.is_public() || is_of_trait {
        return false;
    }
    let calls = function.sure_callers();
    !calls.is_empty()
        && calls.into_iter().all(|call| {
            let arg = call.args().get(number).copied().map(Code::without_casts);
            arg.is_some_and(|arg| match arg.kind() {
                Kind::Path { .. } => is_looked_at(arg, call),
                kind => !matches!(kind, Kind::Call { .. } | Kind::MethodCall { .. }),
            })
        })
}

/// The `data` and the `end` in `&data[start..end]` and `data.split_at(end)`, or the `start`
/// in `&data[start..]`.
fn taken(code: Code) -> Option<(Code, Code)> {
    match *code.kind() {
        Kind::Index { of, index } => {
            let (start, end) = code.at(index).range_ends()?;
            Some((code.at(of), end.or(start)?))
        }
        Kind::MethodCall { receiver, .. }
            if TAKES.contains(&code.name()) && code.sure_targets().is_empty() =>
        {
            let &[end] = &code.args()[..] else {
                return None;
            };
            Some((code.at(receiver), end))
        }
        _ => None,
    }
}

/// What a function does that can say if there is enough data.
fn checks_in(function: Code) -> Vec<Code> {
    let is_check = |code: &Code| match code.kind() {
        Kind::MethodCall { .. } => ASKS.contains(&code.name()),
        kind => matches!(kind, Kind::OrReturn { .. }) || compared(*code).is_some(),
    };
    function.inside().filter(is_check).collect()
}

/// Whether the function already compared the length of the data with the number, gave both to
/// a check such as `check_remaining(&data, count)?`, or made the data that long.
fn is_enough(cut: Code, data: Code, end: Code, checks: &[Code]) -> bool {
    let all = origins(data);
    let is_number = |one: &Code| !is_same(*one, data.without_casts());
    let numbers: Vec<Code> = variables(end).filter(is_number).collect();
    // The `start` and `count` in `let end = start + count`.
    let parts = summed(end).into_iter().filter(is_number);
    let is_part = |one: &Code| !one.made_from().is_some_and(is_sum);
    let parts: Vec<Code> = parts.filter(is_part).collect();
    let has_all = |known: Vec<Code>| {
        let is_known = |numbers: &[Code]| numbers.iter().all(|&one| has(&known, one));
        !numbers.is_empty() && (is_known(&numbers) || is_known(&parts))
    };
    let is_length = |side: Code| {
        let by = variables(side).filter_map(Code::made_from);
        let mut codes = by.chain([side]).flat_map(Code::inside).filter_map(measured);
        codes.any(|of| has(&all, of))
    };
    let has_number = |code: Code| variables(code).any(|one| has(&numbers, one));
    let is_check = |code: Code| {
        if let Some((_, sides)) = compared(code) {
            return sides.into_iter().any(is_length) && has_all(summed(code));
        }
        let (args, is_own) = match *code.kind() {
            Kind::OrReturn { value } => {
                let args = code.at(value).args();
                let is_own = args.iter().any(|&arg| has(&all, arg.without_casts()));
                (args, is_own)
            }
            _ => (
                code.args(),
                code.receiver()
                    .is_some_and(|of| has(&all, of.without_casts())),
            ),
        };
        is_own && args.into_iter().any(has_number)
    };
    data.without_casts().made_from().is_some_and(has_number)
        || checks
            .iter()
            .any(|&code| code.is_written_before(cut) && is_check(code))
}

/// Whether some code reads a number of one or two bytes, such as `r.read_u16()`. See
/// [`reads_a_number`] for the larger ones.
fn reads_a_small_number(code: Code) -> bool {
    let name = code.name();
    let is_call = matches!(code.kind(), Kind::Call { .. } | Kind::MethodCall { .. });
    let is_made = || {
        let is_it = matches!(name, "from_be_bytes" | "from_le_bytes" | "from_ne_bytes");
        let mut types = SMALL_TYPES.iter().map(|ty| format!("{ty}::{name}"));
        is_it && types.any(|name| code.is_named(&name))
    };
    is_call && (reads_one_of(SMALL_TYPES, name) || is_made())
}

/// Whether it is a byte of an input as a number, such as `data[4] as usize`.
fn is_a_byte(code: Code) -> bool {
    let value = match *code.kind() {
        Kind::Cast { value, .. } => code.at(value),
        Kind::Call { ref args, .. } if code.is_named("usize::from") => match args[..] {
            [value] => code.at(value),
            _ => return false,
        },
        _ => return false,
    };
    let Kind::Index { of, index } = *value.kind() else {
        return false;
    };
    let by = value.at(of).without_casts().created_by();
    let is_bytes = by.is_some_and(|by| match *by.kind() {
        Kind::Param { ty: Some(ty), .. } => {
            let ty = by.at(ty).text();
            BYTES.iter().any(|bytes| ty.contains(bytes)) || ty.contains("[u8;")
        }
        _ => false,
    });
    is_bytes && value.at(index).range_ends().is_none()
}

/// Whether it is the `size` in `let (number, size) = decode_varint(data)?`. That is how many
/// bytes it read, so there were as many.
fn is_how_much_was_read(code: Code) -> bool {
    if !matches!(code.kind(), Kind::Path { .. }) {
        return false;
    }
    let pattern = match code.created_by().map(|by| (by, by.kind())) {
        Some((by, Kind::Let { pattern, .. } | Kind::LetCondition { pattern, .. })) => {
            by.at(*pattern)
        }
        _ => return false,
    };
    let names = pattern
        .inside()
        .filter(|part| matches!(part.kind(), Kind::Binding { .. }));
    let is_second = names.map(Code::name).skip(1).eq([code.text()]);
    is_second
        && code.made_from().is_some_and(|by| {
            let mut calls = by.inside().map(Code::name);
            calls.any(|name| name.ends_with("_var") || name.contains("_varint"))
        })
}

fn cuts() -> Vec<Example> {
    let bug = |code| Example::bug("only_ascii", code);
    vec![
        bug(r#"
fn preview(message: &str) -> String {
    if message.len() > 200 {
        format!("{}...", &message[..200])
    } else {
        message.to_owned()
    }
}"#),
        // The length is in bytes, so this says nothing about the characters.
        bug(r#"
fn parse_date(value: &str) -> Result<(u16, u8, u8), Error> {
    if value.len() != 8 { return Err(Error::Length); }
    Ok((value[..4].parse()?, value[4..6].parse()?, value[6..].parse()?))
}"#),
        bug(r#"
async fn read_error(response: Response) -> Result<String, Error> {
    let mut body: String = response.text().await?;
    if body.len() > MAX_BODY {
        body.truncate(MAX_BODY);
        body.push_str(" (cut off)");
    }
    Ok(body)
}"#),
        // The first part is checked too late.
        bug(r#"
fn split_token(token: &str) -> Result<(&str, &str), Error> {
    if token.len() < PREFIX_LENGTH { return Err(Error::TooShort); }
    let (prefix, secret) = token.split_at(PREFIX_LENGTH);
    if prefix.parse::<u32>().is_err() { return Err(Error::BadPrefix); }
    Ok((prefix, secret))
}"#),
        // It only looks at the other text.
        bug(r#"
fn has_prefix(text: &str, prefix: &str) -> bool {
    if !prefix.bytes().all(|byte| byte < 128) { return false; }
    text.len() >= prefix.len() && text[..prefix.len()].eq_ignore_ascii_case(prefix)
}"#),
        bug(r#"
fn error_of(output: &Output) -> String {
    let text = String::from_utf8_lossy(&output.stderr);
    format!("it failed: {}", &text[..text.len().min(500)])
}"#),
        // Not everything with six bytes is a color.
        bug(r#"
fn parse_hex_color(value: &str) -> Result<(u8, u8, u8), Error> {
    let value = value.trim_start_matches('#');
    if value.len() != 6 { return Err(Error::Length); }
    let part = |text| u8::from_str_radix(text, 16);
    Ok((part(&value[..2])?, part(&value[2..4])?, part(&value[4..])?))
}"#),
        bug(r#"
fn shorten(title: &str, max: usize) -> String {
    let title = title.trim();
    if title.len() <= max { return title.to_string(); }
    format!("{}...", &title[..max.saturating_sub(3)])
}"#),
    ]
}

fn safe_cuts() -> Vec<Example> {
    let safe = |code| Example::safe("only_ascii", code);
    vec![
        safe(
            r#"
fn short_number(number: u64) -> String {
    let text: String = number.to_string();
    if text.len() > 6 { text[..6].to_owned() } else { text }
}"#,
        ),
        safe(
            r#"
fn parse_date(value: &str) -> Result<(u16, u8), Error> {
    if value.len() != 6 || !value.bytes().all(|byte| byte < 128) { return Err(Error::Format); }
    Ok((value[..4].parse()?, value[4..].parse()?))
}"#,
        ),
        safe(
            r#"
fn split_code(code: &str) -> Result<(&str, &str), Error> {
    if code.len() != 10 { return Err(Error::Length); }
    if code.bytes().any(|byte| !matches!(byte, b'0'..=b'9')) { return Err(Error::Format); }
    Ok(code.split_at(4))
}"#,
        ),
        safe(
            r#"
fn time_of_day(time: SystemTime) -> String {
    let seconds = time.duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs());
    let mut text: String = format!("{:02}:{:02}:{:02}", seconds / 3600 % 24, seconds / 60 % 60, seconds % 60);
    text.truncate(5);
    text
}"#,
        ),
        safe(
            r#"
fn country(number: &str) -> Result<&str, Error> {
    if number.len() < 4 { return Err(Error::Length); }
    check_letters(number)?;
    Ok(&number[..2])
}
fn check_letters(text: &str) -> Result<(), Error> {
    match text.bytes().all(|byte| matches!(byte, b'A'..=b'Z' | b'0'..=b'9')) {
        true => Ok(()),
        false => Err(Error::Format),
    }
}"#,
        ),
    ]
}

fn numbers() -> Vec<Example> {
    let bug = |code| Example::bug("enough_data", code);
    vec![
        bug(r#"
fn read_name(data: &[u8]) -> Result<&str, Error> {
    if data.len() < 4 { return Err(Error::TooShort); }
    let length = u32::from_be_bytes(data[..4].try_into()?) as usize;
    Ok(str::from_utf8(&data[4..4 + length])?)
}"#),
        // It can be negative or fit in a `usize`, but there can still be less data.
        bug(r#"
fn read_value<'a>(data: &mut &'a [u8]) -> Result<Option<&'a [u8]>, Error> {
    let length = data.read_i32::<BigEndian>()?;
    if length < 0 { return Ok(None); }
    let (value, rest) = data.split_at(usize::try_from(length)?);
    *data = rest;
    Ok(Some(value))
}"#),
        // There is only a check for the other number.
        bug(r#"
fn read_pair(mut data: Bytes) -> Result<(Bytes, Bytes), Error> {
    let first = data.try_get_u16()? as usize;
    let second = data.try_get_u16()? as usize;
    if !has_left(&data, first) { return Err(Error::TooShort); }
    Ok((data.split_to(first), data.split_to(second)))
}
fn has_left(data: &Bytes, count: usize) -> bool { data.len() >= count }"#),
        // The total is in the same data.
        bug(r#"
fn read_part(data: &[u8]) -> Result<&[u8], Error> {
    let [total, start, ..] = *data else { return Err(Error::TooShort) };
    let end = data[2] as usize;
    match (start <= total, end) {
        (true, 1..) => Ok(&data[3..end]),
        _ => Err(Error::BadPart),
    }
}"#),
        // The data can still be shorter than the maximum.
        bug(r#"
fn read_title(data: &[u8]) -> Result<&[u8], Error> {
    let length = u16::from_be_bytes(*data.first_chunk().ok_or(Error::TooShort)?) as usize;
    if length > MAX_TITLE { return Err(Error::TooLong); }
    Ok(&data[2..2 + length])
}"#),
        // It only checks where each part starts.
        bug(r#"
fn read_parts(data: &[u8]) -> Result<Vec<&[u8]>, Error> {
    let mut parts = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let length = data[at] as usize;
        parts.push(&data[at + 1..at + 1 + length]);
        at += 1 + length;
    }
    Ok(parts)
}"#),
        // It only writes a warning.
        bug(r#"
fn skip_padding(mut data: Bytes) -> Result<Bytes, Error> {
    let padding = data.try_get_u8()? as usize;
    if !has_left(&data, padding) { log::warn!("too much padding: {padding}"); }
    data.advance(padding);
    Ok(data)
}
fn has_left(data: &Bytes, count: usize) -> bool { data.len() >= count }"#),
    ]
}

fn safe_numbers() -> Vec<Example> {
    let safe = |code| Example::safe("enough_data", code);
    vec![
        safe(
            r#"
fn read_name(mut data: Bytes) -> Result<Bytes, Error> {
    let length = data.try_get_u16()? as usize;
    if !has_left(&data, length) { return Err(Error::TooShort); }
    Ok(data.split_to(length))
}
fn has_left(data: &Bytes, count: usize) -> bool { data.len() >= count }"#,
        ),
        safe(
            r#"
fn read_block(input: &mut impl Read) -> Result<Vec<u8>, Error> {
    let mut block = [0; 256];
    let length = input.read_u16::<BigEndian>()? as usize;
    match length {
        0..=256 => {}
        _ => return Err(Error::TooLong),
    }
    input.read_exact(&mut block[..length])?;
    Ok(block[..length].to_vec())
}"#,
        ),
        safe(
            r#"
fn skip_header(data: &[u8]) -> Result<&[u8], Error> {
    let length = u16::from_le_bytes(*data.first_chunk().ok_or(Error::TooShort)?) as usize;
    match data.len().cmp(&length) {
        Ordering::Less => return Err(Error::TooShort),
        Ordering::Equal | Ordering::Greater => {}
    }
    Ok(&data[length..])
}"#,
        ),
        safe(
            r#"
fn read_text(mut data: Bytes) -> Result<Bytes, Error> {
    let length = data.try_get_u32()? as usize;
    let is_there = has_left(&data, length);
    if !is_there { return Err(Error::TooShort); }
    Ok(data.split_to(length))
}
fn has_left(data: &Bytes, count: usize) -> bool { data.len() >= count }"#,
        ),
        safe(
            r#"
macro_rules! need {
    ($data:expr, $count:expr) => { if $data.len() < $count { return Err(Error::TooShort); } };
}
fn read_key(mut data: Bytes) -> Result<Bytes, Error> {
    let length = data.try_get_u8()? as usize;
    need!(data, length);
    Ok(data.split_to(length))
}"#,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check;

    #[test]
    fn examples_fit() {
        check(PanicOnInput).examples_fit();
    }

    fn finds(code: &str, count: usize) {
        check(PanicOnInput).file("src/lib.rs", code).finds(count);
    }

    /// Each cut asked for all of them, and compared each with all others.
    #[test]
    fn a_number_can_come_from_very_many_others() {
        let parts: Vec<String> = (0..700).map(|number| format!("p.a{number}")).collect();
        let cuts = "&t[..end];".repeat(300);
        let sum = parts.join(", ");
        let code = format!("fn f(t: &str) {{ let end = g({sum}); if t.len() > 9 {{}} {cuts} }}");
        let time = check(PanicOnInput).file("src/lib.rs", &code).work_time(0);
        assert!(time.as_secs() < 20, "{time:?}");
    }

    #[test]
    fn nothing_to_find_is_no_problem() {
        let rule = check(PanicOnInput).file("src/lib.rs", "fn f() {}");
        assert_eq!(rule.problems(), Vec::<String>::new());
    }

    #[test]
    fn text_that_is_cut_at_a_fixed_byte() {
        for body in [
            "if s.len() > 200 { &s[..200] } else { s }",
            "if s.len() <= MAX { return s; } &s[..MAX]",
            "if s.len() > max { &s[..max - 3] } else { s }",
            "if s.len() > self.max { &s[..self.max] } else { s }",
            "if s.len() != 8 { return s; } &s[4..6]",
            "if s.len() < 12 { return s; } s.split_at(12).0",
            "if s.is_empty() || s.len() < 1 { return s; } &s[..1]",
            "&s[..s.len().min(200)]",
            "let end = std::cmp::min(200, s.len()); &s[..end]",
            "if s.chars().count() > 200 { &s[..200] } else { s }",
            // This is about another text, and a comment says nothing.
            "if t.is_ascii() && s.len() > 200 { &s[..200] } else { s }",
            "if s.len() > 200 { /* chars(), from_utf8 and hex */ &s[..200] } else { s }",
            // Only one place for each text.
            "if s.len() != 8 { return s; } f(&s[..4], &s[4..6])",
        ] {
            finds(
                &format!("fn f(s: &str, max: usize) -> &str {{ {body} }}"),
                1,
            );
        }
        for code in [
            "fn f(mut s: String) -> String { s.truncate(200); s }",
            // Nobody wrote down the type, but only a text can be shown like this.
            r#"fn f(m: M) -> String { let s = m.text(); if s.len() > 9 { format!("{}..", &s[..9]) } else { s } }"#,
            r#"fn f(m: M) -> String { let s = Arc::new(m.text()); if s.len() > 9 { format!("{}..", &s[..9]) } else { x } }"#,
            r#"fn f(m: M) -> String { let s = lib::Text::new(m.text()); if s.len() > 9 { format!("{}..", &s[..9]) } else { x } }"#,
            // Somebody sent it.
            "fn f(hash: &str) -> R { if hash.len() != 60 { return Err(E); } g(&hash[..22]) }",
            "fn f(id: &str) -> Result<A> { if id.len() < 8 { return Err(E); } g(&id[..8]) }",
            r#"fn f(o: Output) -> String { let s = String::from_utf8_lossy(&o.stderr); if s.len() > 9 { format!("{}", &s[..9]) } else { s } }"#,
            "fn f(m: M) -> R { let s = m.text().trim_start_matches('#'); if s.len() != 6 { return Err(E); } g(&s[..2]) }",
        ] {
            finds(code, 1);
        }
    }

    #[test]
    fn text_that_is_cut_with_care() {
        for body in [
            // It has nothing to do with the length.
            "&s[..2]",
            "let at = s.find(':').unwrap_or(0); if s.len() > at { &s[..at] } else { s }",
            "if other.len() > 200 { &s[..200] } else { s }",
            "if s.len() > 200 { &s[..s.floor_char_boundary(200)] } else { s }",
            "if s.len() > 200 && s.is_char_boundary(200) { &s[..200] } else { s }",
            "if !s.is_ascii() || s.len() < 4 { return s; } &s[..4]",
            "let mut end = 0; while end < s.len() { end += g(s, end); } &s[..end]",
            "if s.len() > 200 { s.get(..200).unwrap_or(s) } else { s }",
            "if s.len() > 200 { &s[..0] } else { s }",
            "if s.len() < 4 || !s.bytes().all(|b| b.is_ascii_digit()) { return s; } &s[..4]",
            "let at = g(); &s[..at.min(s.len())]",
        ] {
            finds(&format!("fn f(s: &str) -> &str {{ {body} }}"), 0);
        }
        for code in [
            "fn f(s: &[u8]) -> &[u8] { if s.len() > 200 { &s[..200] } else { s } }",
            "fn f(mut v: Vec<u8>) { v.truncate(200); }",
            "fn f(m: M) { let s = m.data(); if s.len() > 9 { send(&s[..9]); } }",
            r#"fn f(m: M) { let s = m.data(); if s.len() > 9 { info!("{:?}", &s[..9]); } }"#,
            // Those that a program makes only have letters and digits.
            "fn f(file_hash: &str) -> &str { if file_hash.len() > 12 { &file_hash[..12] } else { file_hash } }",
            "fn short_id(s: &str) -> &str { if s.len() > 8 { &s[..8] } else { s } }",
            "fn f(hash: &str) -> Result<A> { g(&hash[..hash.len().min(12)]) }",
            "fn f(s: &str) -> &[u8] { let s = s.trim(); if s.len() < 2 { return b\"\"; } &s.as_bytes()[..2] }",
        ] {
            finds(code, 0);
        }
    }

    #[test]
    fn data_that_can_be_too_short() {
        for code in [
            "fn f(data: &[u8]) -> Result<u8> { Ok(data[0]) }",
            "fn f(data: &[u8]) -> Result<u8> { Ok(data[0x10]) }",
            "fn f(data: &[u8]) -> Option<&[u8]> { Some(&data[4..]) }",
            "fn f(data: &[u8]) -> Result<u32> { Ok(u32::from_be_bytes(data[..4].try_into()?)) }",
            "fn f(data: Vec<u8>) -> Result<A> { let (nonce, rest) = data.split_at(NONCE); g(nonce, rest) }",
            "fn f(data: &[u8]) -> Result<A> { let crc = &data[data.len() - 4..]; g(crc) }",
            "fn f(mut data: &[u8]) -> Result<A> { let a = data.get_i64(); let b = data.get_i32(); g(a, b) }",
            "fn f(data: &mut impl Buf) -> Result<A> { let a = data.get_u16_le(); g(a) }",
            "fn f<B: Buf>(mut data: B) -> Result<A> { let a = data.get_u8(); g(a) }",
            "fn f(key: &[u8]) -> Result<A> { let mut k = [0; 32]; k.copy_from_slice(key); g(k) }",
            "fn f(nonce: &[u8]) -> Result<A> { let n = Nonce::from_slice(nonce); g(n) }",
            "fn f(text: &str) -> Result<A> { let data = hex::decode(text)?; g(&data[..12]) }",
            "fn f(text: &str) -> Result<A> { let data = STANDARD.decode(text)?; let (a, b) = data.split_at(12); g(a, b) }",
            // A log does not check anything.
            r#"fn f(data: &[u8]) -> Result<u8> { debug!("got {} bytes", data.len()); Ok(data[0]) }"#,
            // Only one of those who call it looks.
            "fn f(data: &[u8]) -> Result<u8> { Ok(data[0]) } pub fn g(d: &[u8]) -> Result<u8> { if d.is_empty() { return Err(E); } f(d) }
                pub fn h(d: &[u8]) -> Result<u8> { f(d) }",
            // Too late.
            "fn f(data: &[u8]) -> Result<A> { let a = data[0]; if data.len() < 4 { return Err(E); } g(a) }",
            // The type of a field says little if anybody can call it.
            "impl Read for R { fn f(&self, data: &[u8]) -> Result<u8> { Ok(data[0]) } } fn g(r: R, h: H) { r.f(&h.size); }",
            // Nobody who calls it looks either.
            "fn f(data: &[u8]) -> Result<u8> { Ok(data[0]) } pub fn g(data: &[u8]) -> Result<u8> { f(data) }",
        ] {
            finds(code, 1);
        }
    }

    #[test]
    fn data_that_is_long_enough() {
        for code in [
            "fn f(data: &[u8]) -> Result<u8> { if data.is_empty() { return Err(E); } Ok(data[0]) }",
            "fn f(data: &[u8]) -> Result<u8> { ensure!(data.len() > 4); Ok(data[0]) }",
            "fn f(data: &[u8]) -> Result<u8> { check(data)?; Ok(data[0]) }",
            "fn f(data: &[u8]) -> Result<u8> { match data { [] => Err(E), _ => Ok(data[0]) } }",
            "fn f(data: &[u8]) -> Result<u8> { let all = data; let n = all.len(); if n < 4 { return Err(E); } Ok(all[0]) }",
            "fn f(mut data: Bytes) -> Result<u8> { if !data.has_remaining() { return Err(E); } Ok(data.get_u8()) }",
            "fn f(data: &[u8; 4]) -> Result<u8> { Ok(data[0]) }",
            "fn f(data: &[u8]) -> Result<&[u8]> { Ok(&data[0..]) }",
            // It cannot say that something is wrong, so it is up to the others.
            "fn f(data: &[u8]) -> u8 { data[0] }",
            "fn f(data: &[u8]) -> Result<A> { fn g(part: &[u8]) -> Result<u8> { Ok(part[0]) } g(data) }",
            // Those who call it know.
            "fn f(data: &[u8]) -> Result<u8> { Ok(data[0]) } pub fn g(h: H) -> Result<u8> { f(&h.size) }",
            "fn f(data: &[u8]) -> Result<u8> { Ok(data[0]) } pub fn g(d: &[u8]) -> Result<u8> { if d.is_empty() { return Err(E); } f(d) }",
            "fn f(text: &str) -> Result<A> { let data = hex::decode(text)?; if data.len() != 32 { return Err(E); } g(&data[..12]) }",
            // One of your own that gives an error.
            "struct R; impl R { fn get_u8(&mut self) -> Result<u8> { x } } fn f(r: &mut R) -> Result<u8> { r.get_u8() }",
            "trait Reads { fn get_u8(&mut self) -> Result<u8>; } impl Reads for &[u8] { fn get_u8(&mut self) -> Result<u8> { x } }
                fn f(mut data: &[u8]) -> Result<u8> { let n = data.get_u8(); n }",
            "fn f<B: BufReader>(data: &mut B) -> Result<u8> { Ok(data.get_u8()?) }",
            "fn f(data: &mut Buffer) -> Result<u8> { data.get_u8().map_err(E::Read) }",
            // There is room for all of it.
            "fn f(key: &[u8], out: &mut [u8]) -> Result<()> { out[4..4 + key.len()].copy_from_slice(key); Ok(()) }",
            "fn f(key: &[u8], out: &mut [u8]) -> Result<()> { out.get_mut(..key.len())?.copy_from_slice(key); Ok(()) }",
        ] {
            finds(code, 0);
        }
    }

    #[test]
    fn a_number_from_the_data() {
        for body in [
            "let n = r.read_u32::<BigEndian>()? as usize; g(&all[..n])",
            "let n = r.read_i32::<BigEndian>()?; if n < 0 { return Err(E); } g(all.split_at(n as usize))",
            "let n = r.read_u16().await? as usize; let end = 4 + n; g(&all[4..end])",
            "let n = u16::from_be_bytes([a, b]); g(all.split_to(n.into()))",
            "let n = u32::from_le_bytes(h) as usize; g(&all[4..][..n])",
            "let n = r.get_u8() as usize; all.advance(n); g(all)",
            "let (n, size) = decode_varint(&h)?; g(&all[..n as usize])",
            // This says that the number itself is there.
            "if all.len() < 4 { return Err(E); } let n = all.get_u32() as usize; g(all.split_to(n))",
            "if n_max < 9 { return Err(E); } let n = r.read_u32()? as usize; g(&all[..n])",
            // These say nothing about how much data there is.
            "let n = r.read_u32()? as usize; if n > MAX { return Err(E); } g(&all[..n])",
            "let n = r.read_u32()? as usize; if all.len() > max { return Err(E); } g(&all[..n])",
            "let n = r.read_u32()? as usize; out.write(n)?; g(&all[..n])",
            "while at < all.len() { let n = r.read_u8()? as usize; g(&all[at..at + n]); at += n; }",
            "let end = r.read_u32()? as usize; if start > end { return Err(E); } g(&all[start..end])",
        ] {
            finds(
                &format!("fn f(r: R, mut all: A) -> Result<B> {{ {body} }}"),
                1,
            );
        }
        // Both are true here.
        finds(
            "fn f(data: &[u8]) -> Result<&[u8]> { let n = data[4] as usize; Ok(&data[5..5 + n]) }",
            2,
        );
    }

    #[test]
    fn a_number_that_was_checked() {
        for body in [
            "if n > all.len() { return Err(E); }",
            "if all.remaining() < n { return Err(E); }",
            "if all.len() - 4 < n + 2 { return Err(E); }",
            "while all.len() < n { all.extend(r.more()?); }",
            "let n = n.min(all.len());",
            "check_remaining(&all, n)?;",
            "let size = all.len(); if n > size { return Err(E); }",
            "let end = n; if end > all.len() { return Err(E); }",
            "all.resize(n, 0);",
            "g(all.get(..n)?);",
            "let end = n + 4; if all.len() < end { return Err(E); } let all = all.split_to(end);",
            "let all = vec![0; n];",
            "let all = r.read_bytes(n)?;",
            "let m = n; let n = 4;",
        ] {
            let code = format!(
                "fn f(r: R, mut all: A) -> Result<B> {{ let n = r.read_u32()? as usize; {body} g(&all[..n]) }}"
            );
            finds(&code, 0);
        }
        for code in [
            "fn f(r: R, all: A) -> Result<B> { let n = r.read_u32()? as usize; g(all.get(..n)) }",
            "fn f(r: R, all: A) -> Result<B> { let n = r.len(); g(&all[..n]) }",
            "fn f(all: A) -> Result<B> { let (n, size) = u64::decode_var(&all)?; g(n, &all[size..]) }",
            // Another number of the same list.
            "fn f(r: R, all: A) -> Result<B> { let sizes = [r.read_u32()? as usize, 4]; g(&all[..sizes[1]]) }",
            // How many bytes it read.
            "fn f(all: A) -> Result<B> { let (n, size) = decode_varint(&all)?; g(n, &all[size..]) }",
            "fn f(r: R, all: A) -> Result<B> { let n = r.read_u32()? as usize; g(&all[..n.min(all.len())]) }",
            "fn f(r: R, all: A) -> Result<B> { let n = r.read_u32()? as usize; let end = at + n;
                if end > all.len() { return Err(E); } g(&all[at..at + n]) }",
            "fn f(r: R, all: A) -> Result<B> { let n = r.read_u32()? as usize;
                if at + n > all.len() { return Err(E); } let end = at + n; g(&all[at..end]) }",
            "struct A; impl A { fn split_at(&self, n: usize) -> B { x } }
                fn f(r: R, all: A) -> Result<B> { let n = r.read_u32()? as usize; g(all.split_at(n)) }",
        ] {
            finds(code, 0);
        }
    }
}
