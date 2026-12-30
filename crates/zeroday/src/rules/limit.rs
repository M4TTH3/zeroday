//! Finds where code limits a number, as in `if count > MAX { return Err(..) }`.
//!
//! A mistake here hides a real bug without a trace. If something is not clear, there is no
//! limit, and the question of the rule has to decide.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use zeroday_sdk::{Code, Kind, Literal, NodeId, ProjectCx};

/// Where a number cannot be larger than something else.
pub(super) struct Limit<'a> {
    /// What it cannot be larger than. It is enough if one of these does not come from the
    /// data. Empty if the program stops when there is less data, as in `&data[..count]`.
    pub by: Vec<Code<'a>>,
    /// Every use of the number where that is so.
    pub safe: Vec<Code<'a>>,
}

impl Limit<'_> {
    /// Whether it is by something that cannot come from the data, such as a constant.
    pub fn is_sure(&self) -> bool {
        let is_constant = |by: &Code| {
            by.inside().all(|code| match code.kind() {
                Kind::Path { .. } => code.created_by().is_none(),
                Kind::Literal(_) | Kind::Binary { .. } | Kind::Cast { .. } => true,
                Kind::NamedType { .. } => true,
                _ => false,
            })
        };
        self.by.is_empty() || self.by.iter().any(is_constant)
    }
}

/// Methods that give the number that they are called on.
const SAME: &[&str] = &[
    "clone",
    "context",
    "expect",
    "get",
    "into",
    "map_err",
    "ok",
    "ok_or",
    "ok_or_else",
    "to_owned",
    "to_usize",
    "try_into",
    "unwrap",
    "unwrap_or",
    "unwrap_or_default",
    "unwrap_or_else",
    "with_context",
];

/// Methods that give a number that is not smaller than any of the two.
const LARGER: &[&str] = &[
    "checked_add",
    "checked_mul",
    "max",
    "saturating_add",
    "saturating_mul",
    "strict_add",
    "strict_mul",
];

/// More than this is no limit. It is 1 GB for bytes.
const HUGE: u128 = 1 << 30;

/// So that strange code does not take forever. What is over these has no limit.
const MAX_USES: usize = 100_000;
const MAX_NAMES: usize = 50;
const MAX_CHANGES: usize = 50;

/// All limits in the project, but none by a huge number such as `usize::MAX`.
pub(super) fn limits<'a>(cx: &ProjectCx<'a>) -> Vec<Limit<'a>> {
    let constants = cx.find(|code| match *code.kind() {
        Kind::Global {
            value: Some(value), ..
        } => is_huge(code.at(value)),
        _ => false,
    });
    let huge: HashSet<String> = constants.into_iter().flat_map(Code::full_names).collect();
    let is_huge = |code: Code| {
        is_huge(code)
            || matches!(code.kind(), Kind::Path { .. })
                && code.full_names().iter().any(|name| huge.contains(name))
    };
    let functions = cx.files().flat_map(|file| file.functions());
    let mut all: Vec<Limit> = functions.flat_map(limits_in).collect();
    all.retain_mut(|limit| {
        let is_sure = limit.by.is_empty();
        limit.by.retain(|&by| !is_huge(by));
        is_sure || !limit.by.is_empty()
    });
    all
}

/// Whether a number is so large that it is no limit.
fn is_huge(code: Code) -> bool {
    let types = ["i32", "i64", "i128", "isize", "u32", "u64", "u128", "usize"];
    let text = code.text();
    types.iter().any(|ty| text.contains(&format!("{ty}::MAX")))
        || number(code).is_some_and(|number| number > HUGE)
}

/// The number that some code is, such as `4 * 1024`.
fn number(code: Code) -> Option<u128> {
    let mut number: u128 = 1;
    let mut factors = vec![code];
    while let Some(code) = factors.pop() {
        match *code.kind() {
            Kind::Binary { op, left, right } => match code.text_of(op) {
                "*" => factors.extend([left, right].map(|side| code.at(side))),
                "<<" => {
                    let by = written_number(code.at(right))?;
                    number = number.saturating_mul(1 << by.min(100));
                    factors.push(code.at(left));
                }
                _ => return None,
            },
            _ => number = number.saturating_mul(written_number(code)?),
        }
    }
    Some(number)
}

/// The number in `4_096` or `0xffusize`.
pub(super) fn written_number(code: Code) -> Option<u128> {
    if !matches!(code.kind(), Kind::Literal(Literal::Number)) {
        return None;
    }
    let text = code.text().replace('_', "");
    let (digits, base) = match text.strip_prefix("0x") {
        Some(digits) => (digits, 16),
        None => (&*text, 10),
    };
    let end = digits.find(|c: char| !c.is_digit(base));
    u128::from_str_radix(&digits[..end.unwrap_or(digits.len())], base).ok()
}

/// A part of a file, from one byte to another.
pub(super) type Part = Range<usize>;

/// `Code` does not say where in its file it is, but its text is a part of the file.
pub(super) fn place(code: Code) -> Part {
    let start = code.text().as_ptr().addr();
    start..start + code.text().len()
}

/// A variable, or a part of one such as `header.count`.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Name<'a> {
    text: &'a str,
    /// Two variables can have the same name.
    created_by: Option<Part>,
}

impl<'a> Name<'a> {
    fn of(code: Code<'a>) -> Self {
        let mut first = code;
        while let Kind::Field { of: next, .. } | Kind::MethodCall { receiver: next, .. } =
            *first.kind()
        {
            first = first.at(next);
        }
        Name {
            text: code.text(),
            created_by: first.created_by().map(place),
        }
    }

    /// For `a.b.c` also `a` and `a.b`.
    fn with_owners(&self) -> impl Iterator<Item = Name<'a>> {
        let ends = self.text.match_indices('.').map(|(end, _)| end);
        ends.chain([self.text.len()]).map(|end| Name {
            text: self.text[..end].trim_end(),
            created_by: self.created_by.clone(),
        })
    }
}

/// Whether some code is a variable, a field or something like `header.count()`.
fn is_value(code: Code) -> bool {
    match code.kind() {
        Kind::Path { .. } => code.created_by().is_some(),
        Kind::Field { .. } => true,
        Kind::MethodCall { args, .. } => args.is_empty() && !gives_another(code),
        _ => false,
    }
}

/// Whether a method can give another number each time, such as `r.read_u32()`, or if
/// it is about the number that it is called on.
fn gives_another(call: Code) -> bool {
    let reads = ["get_", "next", "read", "try_"];
    let changes_it = |function: Code| match function.kind() {
        Kind::Function { params, .. } => params
            .iter()
            .any(|&param| matches!(function.at(param).kind(), Kind::Param { mutable: true, .. })),
        _ => false,
    };
    SAME.contains(&call.name())
        || reads.iter().any(|start| call.name().starts_with(start))
        || call.targets().into_iter().any(changes_it)
}

/// The values that cannot be larger than some code, such as `a` and `b.c` for
/// `a as usize * b.c`.
fn smaller_values(code: Code) -> Vec<Code> {
    let mut found = Vec::new();
    let mut todo = vec![code];
    while let Some(code) = todo.pop() {
        match *code.kind() {
            _ if is_value(code) => found.push(code),
            Kind::Binary { op, left, right } => {
                if matches!(code.text_of(op), "+" | "*" | "|" | "<<" | "-" | "/" | ">>") {
                    todo.push(code.at(left));
                }
                if matches!(code.text_of(op), "+" | "*" | "|") {
                    todo.push(code.at(right));
                }
            }
            // `count as u8` can be small if `count` is not.
            Kind::Cast { value, ty }
                if matches!(code.at(ty).name(), "i128" | "u64" | "u128" | "usize") =>
            {
                todo.push(code.at(value));
            }
            Kind::Unary { op, value } if code.text_of(op) == "*" => todo.push(code.at(value)),
            Kind::Borrow { value, .. } | Kind::OrReturn { value } => todo.push(code.at(value)),
            Kind::MethodCall {
                receiver, ref args, ..
            } => {
                let is_larger = LARGER.contains(&code.name());
                if is_larger || SAME.contains(&code.name()) {
                    todo.push(code.at(receiver));
                }
                if let (true, &[other]) = (is_larger, &args[..]) {
                    todo.push(code.at(other));
                }
            }
            Kind::Call { ref args, .. } if matches!(code.name(), "from" | "try_from") => {
                todo.extend(args.iter().map(|&arg| code.at(arg)));
            }
            _ => {}
        }
    }
    found
}

/// The names of all values that cannot be larger than some code. With
/// `let total = count * 4`, that is also `count` for `total`.
fn smaller_names(code: Code) -> HashSet<Name> {
    let mut names = HashSet::new();
    let mut todo = vec![code];
    while let Some(code) = todo.pop()
        && names.len() < MAX_NAMES
    {
        for value in smaller_values(code) {
            if names.insert(Name::of(value)) {
                todo.extend(made_from(value));
            }
        }
    }
    names
}

/// The `b` in `let a = b` or `let Some(a) = b`, if `a` cannot change after that.
fn made_from(variable: Code) -> Option<Code> {
    let by = variable.created_by()?;
    let (Kind::Let {
        pattern,
        value: Some(value),
        ..
    }
    | Kind::LetCondition { pattern, value }) = *by.kind()
    else {
        return None;
    };
    let mut pattern = by.at(pattern);
    if let Kind::Pattern { parts, .. } = pattern.kind()
        && let ("Some" | "Ok", &[part]) = (pattern.name(), &parts[..])
    {
        pattern = pattern.at(part);
    }
    let is_it = matches!(pattern.kind(), Kind::Binding { mutable: false, .. });
    (is_it && matches!(variable.kind(), Kind::Path { .. })).then(|| by.at(value))
}

/// Whether we know that a number can be less than zero.
fn is_signed(value: Code) -> bool {
    let mut from = made_from(value);
    while let Some(Kind::OrReturn { value } | Kind::Await { value }) = from.map(Code::kind) {
        from = from.map(|from| from.at(*value));
    }
    let has_sign = |name: &str| ["i32", "i64", "i128", "isize"].contains(&name);
    let reads_one = |from: Code| from.name().split('_').any(has_sign);
    from.is_some_and(reads_one) || value.type_of().is_some_and(|ty| has_sign(&ty.name))
}

/// Something that limits a number.
struct Check<'a> {
    number: Code<'a>,
    /// What it is not larger than. `None` if that is how much data there is.
    by: Option<Code<'a>>,
    /// Where that is so.
    part: Part,
}

fn limits_in(function: Code) -> Vec<Limit> {
    let mut all: Vec<Limit> = function.inside().filter_map(smallest).collect();
    let checks: Vec<Check> = function.inside().flat_map(checks).take(MAX_USES).collect();
    if checks.is_empty() {
        return all;
    }
    let mut uses: HashMap<Name, Vec<Code>> = HashMap::new();
    let mut changes: HashMap<Name, Vec<Code>> = HashMap::new();
    for code in function.inside() {
        if is_value(code) {
            uses.entry(Name::of(code)).or_default().push(code);
        }
        if let Some(value) = changed(code) {
            changes.entry(Name::of(value)).or_default().push(value);
        }
    }
    // Those that the code also compares with a number such as zero.
    let larger = checks.iter().filter(|check| number(check.number).is_some());
    let larger = larger.filter_map(|check| check.by.filter(|&by| is_value(by)));
    let larger: HashSet<Name> = larger.map(Name::of).collect();
    let mut left = MAX_USES;
    for check in checks {
        // `-1 as usize` is huge.
        let limited = check.number;
        if is_value(limited) && is_signed(limited) && !larger.contains(&Name::of(limited)) {
            continue;
        }
        let mut safe = Vec::new();
        for name in smaller_names(check.number) {
            let owners = name.with_owners();
            let changes = owners.filter_map(|owner| changes.get(&owner)).flatten();
            let changes: Vec<&Code> = changes.collect();
            if changes.len() > MAX_CHANGES {
                continue;
            }
            let changes = changes
                .into_iter()
                .filter_map(|&change| starts_after(change, check.part.start));
            let end = changes.min().unwrap_or(check.part.end).min(check.part.end);
            let uses = uses.get(&name).into_iter().flatten().copied();
            safe.extend(uses.filter(|&one| (check.part.start..end).contains(&place(one).start)));
        }
        if safe.is_empty() {
            continue;
        }
        left = left.saturating_sub(safe.len());
        if left == 0 {
            break;
        }
        all.push(Limit {
            by: check.by.into_iter().collect(),
            safe,
        });
    }
    all
}

/// The value that some code changes, if it can be larger after that.
fn changed(code: Code) -> Option<Code> {
    match *code.kind() {
        Kind::Assign { target, op, .. } => {
            let op = op.map(|op| code.text_of(op));
            (!matches!(op, Some("-=" | "/=" | "%=" | ">>=" | "&="))).then(|| code.at(target))
        }
        Kind::Borrow {
            mutable: true,
            value,
        } => Some(code.at(value)),
        _ => None,
    }
}

/// Where a change counts from, if that is after `start`. In a loop, that is where the loop
/// starts, because it can run again.
fn starts_after(change: Code, start: usize) -> Option<usize> {
    let loops = change.around().filter(|code| {
        let kind = code.kind();
        matches!(
            kind,
            Kind::Loop { .. } | Kind::While { .. } | Kind::For { .. }
        )
    });
    let places = loops.chain([change]).map(|code| place(code).start);
    places.filter(|&place| place >= start).min()
}

/// Something like `count.min(MAX)`, that is not larger than any of its parts.
fn smallest(code: Code) -> Option<Limit> {
    let args = code.args();
    let by = match (code.kind(), code.name(), &args[..]) {
        (Kind::MethodCall { .. }, "min", &[max])
        | (Kind::MethodCall { .. }, "clamp", &[_, max]) => {
            vec![code.receiver()?, max]
        }
        (Kind::Call { .. }, "min", &[a, b]) => vec![a, b],
        (&Kind::Binary { op, left, right }, ..) => {
            let [left, right] = [left, right].map(|side| code.at(side));
            match code.text_of(op) {
                "%" => vec![left, right],
                "&" if matches!(right.kind(), Kind::Literal(_)) => vec![left, right],
                _ => return None,
            }
        }
        _ => return None,
    };
    code.targets().is_empty().then(|| Limit {
        by,
        safe: vec![code],
    })
}

/// What some code limits.
fn checks<'a>(code: Code<'a>) -> Vec<Check<'a>> {
    let mut all = Vec::new();
    let mut add = |numbers: Vec<Compared<'a>>, part: Part| {
        all.extend(numbers.into_iter().map(|(number, by)| Check {
            number,
            by,
            part: part.clone(),
        }));
    };
    match *code.kind() {
        Kind::If {
            condition,
            then,
            otherwise,
        } => {
            let [condition, then] = [condition, then].map(|part| code.at(part));
            let otherwise = otherwise.map(|part| code.at(part));
            add(smaller_if(condition, true), place(then));
            let mut others = smaller_if(condition, false);
            add(others.clone(), otherwise.map_or(0..0, place));
            if !leaves(then) {
                others.retain(|&(number, by)| by.is_some_and(|by| sets(then, number, by)));
            }
            add(others, rest(code));
            if otherwise.is_some_and(leaves) {
                add(smaller_if(condition, true), rest(code));
            }
        }
        Kind::Arm {
            guard: Some(guard),
            body,
            ..
        } => add(smaller_if(code.at(guard), true), place(code.at(body))),
        Kind::Macro { ref args, .. } if code.name() == "assert" || is_of_errors(code, "ensure") => {
            if let Some(&first) = args.first() {
                add(smaller_if(code.at(first), true), rest(code));
            }
        }
        // `&data[4..4 + count]` stops if there is less data.
        Kind::Index { index, .. } => {
            let ends = ends(code.at(index)).into_iter();
            add(ends.map(|end| (end, None)).collect(), rest(code));
        }
        _ => {}
    }
    all
}

/// A number, and what it is not larger than.
type Compared<'a> = (Code<'a>, Option<Code<'a>>);

/// The numbers that are not larger than something else if a condition is `true`, or if it
/// is `false`.
fn smaller_if<'a>(condition: Code<'a>, is_true: bool) -> Vec<Compared<'a>> {
    let mut found = Vec::new();
    let mut todo = vec![(condition, is_true)];
    while let Some((condition, is_true)) = todo.pop() {
        match *condition.kind() {
            Kind::Unary { op, value } if condition.text_of(op) == "!" => {
                todo.push((condition.at(value), !is_true));
            }
            Kind::Binary { op, left, right } => {
                let [left, right] = [left, right].map(|side| condition.at(side));
                match (condition.text_of(op), is_true) {
                    ("&&", true) | ("||", false) => {
                        todo.extend([left, right].map(|side| (side, is_true)));
                    }
                    ("<" | "<=", true) | (">" | ">=", false) => found.push((left, Some(right))),
                    (">" | ">=", true) | ("<" | "<=", false) => found.push((right, Some(left))),
                    ("==", true) | ("!=", false) => {
                        found.extend([(left, Some(right)), (right, Some(left))]);
                    }
                    _ => {}
                }
            }
            // `(1..=MAX).contains(&count)`
            Kind::MethodCall {
                receiver, ref args, ..
            } if condition.name() == "contains" && is_true => {
                let range = condition.at(receiver);
                let has_max = !range.text().trim_end_matches(')').ends_with('.');
                match (&args[..], &ends(range)[..]) {
                    (&[number], &[max]) if has_max => {
                        found.push((condition.at(number), Some(max)));
                    }
                    (&[number], &[min, max]) => {
                        let number = condition.at(number);
                        found.extend([(min, Some(number)), (number, Some(max))]);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    found
}

/// The numbers in a range such as `4..count`.
fn ends(range: Code) -> Vec<Code> {
    match range.kind() {
        Kind::Other {
            name: "range",
            children,
        } => children.iter().map(|&end| range.at(end)).collect(),
        _ => Vec::new(),
    }
}

/// Where the code runs that comes after this one, but only as long as this one always ran
/// before it.
fn rest(code: Code) -> Part {
    let start = place(code).end;
    let mut last = code;
    for next in code.around() {
        let is_last = |node: NodeId| next.at(node) == last;
        match *next.kind() {
            Kind::Block { .. } => return start..place(next).end,
            Kind::If {
                otherwise: Some(otherwise),
                ..
            } if is_last(otherwise) => break,
            Kind::Binary { op, right, .. }
                if is_last(right) && matches!(next.text_of(op), "&&" | "||") =>
            {
                break;
            }
            // `debug!("{:?}", &data[..count])` may not run what is in it.
            Kind::Arm { .. } | Kind::Closure { .. } | Kind::Macro { .. } => break,
            _ => last = next,
        }
    }
    start..place(last).end
}

/// The last thing that a block does.
fn last(mut code: Code) -> Option<Code> {
    while let Kind::Block { body, value, .. } = code.kind() {
        code = code.at(value.or(body.last().copied())?);
    }
    Some(code)
}

/// Whether the code after this one does not run.
fn leaves(code: Code) -> bool {
    let Some(last) = last(code) else {
        return false;
    };
    match last.kind() {
        Kind::Return { .. } | Kind::Break { .. } | Kind::Continue { .. } => true,
        Kind::OrReturn { value } => last.at(*value).name() == "Err",
        Kind::Call { .. } => matches!(last.name(), "abort" | "exit") && last.targets().is_empty(),
        Kind::Macro { .. } => {
            let stops = ["panic", "todo", "unimplemented", "unreachable"];
            stops.contains(&last.name()) || is_of_errors(last, "bail")
        }
        _ => false,
    }
}

/// Whether this is a macro of a well known library, and not one of the project that maybe
/// only writes a warning.
fn is_of_errors(code: Code, name: &str) -> bool {
    let libraries = ["anyhow", "color_eyre", "eyre", "miette", "snafu"];
    let mut names = libraries.iter().map(|library| format!("{library}::{name}"));
    code.name() == name && names.any(|name| code.is_surely_named(&name))
}

/// Whether some code ends with `count = MAX`.
fn sets(code: Code, number: Code, to: Code) -> bool {
    last(code).is_some_and(|last| match *last.kind() {
        Kind::Assign {
            target,
            op: None,
            value,
        } => last.at(target).text() == number.text() && last.at(value).text() == to.text(),
        _ => false,
    })
}
