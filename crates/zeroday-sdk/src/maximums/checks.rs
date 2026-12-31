//! Finds code that limits a number, as in `if count > MAX { return Err(..) }`. A minimum such as
//! the one of `if count == 0 { return Err(..) }` is a limit too.
//!
//! A mistake here hides a real bug without a trace. If something is not clear, there is no
//! limit.

use std::collections::HashSet;

use zeroday_ast::{Answer, Kind, NodeId, Order};

use super::arms::checks_of_match;
use super::far::{End, Far};
use super::helpers::{CheckHelpers, Limited, Outcome, compared, in_data, length, not_zero};
use super::names::{Name, start};
use super::ranges::{Loop, in_pattern, in_range, is_at_most, largest, smallest};
use super::values::is_value;
use crate::Code;

/// So that strange code does not take forever. What comes after that limits nothing. With
/// `let b = a && a; let c = b && b;` and so on, the parts double with each line.
const MAX_PARTS: usize = 1000;

/// How many `&&` can come after a check. In the ones after that, it limits nothing.
const MAX_OPERANDS: usize = 50;

/// Something that limits a number in a region of a function.
#[derive(Clone, Debug)]
pub(super) struct Check<'a> {
    pub limited: Limited<'a>,
    pub region: Region<'a>,
    /// What can run between the check and the region, as the `{ .. }` in
    /// `if count <= MAX { .. } else { return; }`. After a change in there, nothing is limited.
    pub ways: Vec<Code<'a>>,
}

/// Some code from one byte of the file on.
#[derive(Clone, Copy, Debug)]
pub(super) struct Region<'a> {
    pub code: Code<'a>,
    pub start: usize,
}

impl<'a> Region<'a> {
    pub fn all_of(code: Code<'a>) -> Self {
        Region {
            code,
            start: code.range().start,
        }
    }

    pub fn end(self) -> usize {
        self.code.range().end
    }
}

/// The same check for several numbers.
fn in_region<'a>(
    numbers: Vec<Limited<'a>>,
    region: Region<'a>,
    way: Option<Code<'a>>,
) -> impl Iterator<Item = Check<'a>> {
    let way = way.filter(|way| !way.always_leaves());
    numbers.into_iter().map(move |limited| Check {
        limited,
        region,
        ways: Vec::from_iter(way),
    })
}

/// What some code limits.
pub(super) fn checks<'a>(code: Code<'a>, helpers: &CheckHelpers<'a>) -> Vec<Check<'a>> {
    match *code.kind() {
        Kind::If {
            condition,
            then,
            otherwise,
        } => {
            let parts = [condition, then].map(|part| code.at(part));
            checks_of_if(code, parts, otherwise.map(|part| code.at(part)), helpers)
        }
        Kind::While {
            condition, body, ..
        } => {
            let [condition, body] = [condition, body].map(|part| code.at(part));
            let inside = limited_if(condition, true, helpers);
            let mut all: Vec<Check> = in_region(inside, Region::all_of(body), None).collect();
            // After a `break`, nobody knows what the condition said.
            let is_break = |part: Code| matches!(part.kind(), Kind::Break { .. });
            if !body.inside().any(is_break) {
                let after = limited_if(condition, false, helpers);
                all.extend(in_region(after, rest(code), None));
            }
            all
        }
        Kind::Match { .. } => checks_of_match(code, helpers),
        _ => {
            let after = limited_after(code, helpers);
            let after = in_region(after, rest(code), None);
            let inside = checks_of_loop(code).chain(checks_of_then(code, helpers));
            after.chain(inside).collect()
        }
    }
}

fn checks_of_if<'a>(
    code: Code<'a>,
    [condition, then]: [Code<'a>; 2],
    otherwise: Option<Code<'a>>,
    helpers: &CheckHelpers<'a>,
) -> Vec<Check<'a>> {
    let mut all = Vec::new();
    let mut add = |numbers, region, way| all.extend(in_region(numbers, region, way));
    let if_true = limited_if(condition, true, helpers);
    let if_false = limited_if(condition, false, helpers);
    add(if_true.clone(), Region::all_of(then), None);
    if let Some(otherwise) = otherwise {
        add(if_false.clone(), Region::all_of(otherwise), None);
    }
    let after = if_false.into_iter().filter_map(|limited| {
        let end = match then.always_leaves() {
            true => limited.end,
            false => end_after(then, &limited)?,
        };
        Some(Limited { end, ..limited })
    });
    add(after.collect(), rest(code), otherwise);
    if otherwise.is_some_and(Code::always_leaves) {
        add(if_true, rest(code), Some(then));
    }
    all
}

/// What is limited after some code that is no `if`, as after `assert!(count <= MAX)` and
/// `check(count)?`.
fn limited_after<'a>(code: Code<'a>, helpers: &CheckHelpers<'a>) -> Vec<Limited<'a>> {
    match *code.kind() {
        Kind::Macro { ref args, .. } => {
            let args: Vec<Code> = args.iter().map(|&arg| code.at(arg)).collect();
            match (code.library_macro(), &args[..]) {
                (Some("assert" | "ensure"), &[first, ..]) => limited_if(first, true, helpers),
                (Some("assert_eq"), &[a, b, ..]) => limited_by_sign(code, "==", [a, b], true),
                (Some("assert_ne"), &[a, b, ..]) => limited_by_sign(code, "!=", [a, b], true),
                _ => Vec::new(),
            }
        }
        // `&data[4..4 + count]` stops if there is less data.
        Kind::Index { index, .. } => {
            let (start, end) = code.at(index).range_ends().unwrap_or_default();
            let ends = [start, end].into_iter().flatten();
            ends.map(|end| in_data(code, end)).collect()
        }
        Kind::OrReturn { value } => helpers.limited_after(code.at(value), Outcome::Good),
        Kind::Let {
            pattern,
            value: Some(value),
            otherwise: Some(_),
            ..
        } if code.at(pattern).is_for_good() == Some(true) => {
            helpers.limited_after(code.at(value), Outcome::Good)
        }
        Kind::Call { .. } | Kind::MethodCall { .. } => {
            let mut all = helpers.limited_after(code, Outcome::Any);
            match (code.name(), code.receiver(), &code.args()[..]) {
                ("expect" | "unwrap", Some(value), _) => {
                    all.extend(helpers.limited_after(value, Outcome::Good));
                }
                ("truncate", Some(list), &[max]) if code.sure_targets().is_empty() => {
                    let end = End::Most(Far::SAME.of(largest(max)));
                    all.push(length(code, list, Some(max), end));
                }
                _ => {}
            }
            all
        }
        _ => Vec::new(),
    }
}

/// What the `a` in `a && b` and `a || b` limits in the `b`.
pub(super) fn checks_in_condition<'a>(
    code: Code<'a>,
    helpers: &CheckHelpers<'a>,
) -> Vec<Check<'a>> {
    let Kind::Binary { op, left, .. } = *code.kind() else {
        return Vec::new();
    };
    let op = code.text_of(op);
    if !matches!(op, "&&" | "||") {
        return Vec::new();
    }
    // In `a && b && c`, somebody else asks about the `a`.
    let left = code.at(left);
    let last = match *left.kind() {
        Kind::Binary {
            op: other, right, ..
        } if left.text_of(other) == op => left.at(right),
        _ => left,
    };
    let numbers = limited_if(last, op == "&&", helpers);
    in_region(numbers, after_operand(code, left, op), None).collect()
}

/// Where the `b` and the `c` of `a && b && c` run, if `code` is `a && b`.
fn after_operand<'a>(code: Code<'a>, left: Code<'a>, op: &str) -> Region<'a> {
    let is_same = |code: &Code| match code.kind() {
        Kind::Binary { op: other, .. } => code.text_of(*other) == op,
        _ => false,
    };
    let around = code.around().take(MAX_OPERANDS).take_while(is_same);
    Region {
        code: around.last().unwrap_or(code),
        start: left.range().end,
    }
}

/// What `(count > 0).then(|| ..)` says in the closure.
fn checks_of_then<'a>(code: Code<'a>, helpers: &CheckHelpers<'a>) -> Vec<Check<'a>> {
    let closure = code.arg(0).and_then(Code::body);
    match (code.name(), code.receiver(), closure) {
        ("then", Some(condition), Some(body)) => {
            let numbers = limited_if(condition, true, helpers);
            in_region(numbers, Region::all_of(body), None).collect()
        }
        _ => Vec::new(),
    }
}

/// What a loop such as `for i in 0..count` says about its numbers.
fn checks_of_loop<'a>(code: Code<'a>) -> impl Iterator<Item = Check<'a>> {
    let found = Loop::of(code).into_iter();
    found.flat_map(|Loop { said, body }| in_region(said, Region::all_of(body), None))
}

/// The numbers that are not larger than something else if a condition is `true`, or if it
/// is `false`.
pub(super) fn limited_if<'a>(
    condition: Code<'a>,
    is_true: bool,
    helpers: &CheckHelpers<'a>,
) -> Vec<Limited<'a>> {
    let answers = answers_if(condition, is_true, condition, helpers);
    limited_by_all(answers, condition, helpers)
}

/// The questions in `inside` that already have an answer if some code is `true`, or if it is
/// `false`. For a pattern, that is whether it fits.
pub(super) fn answers_if(
    code: Code,
    is: bool,
    inside: Code,
    helpers: &CheckHelpers,
) -> Vec<Answer> {
    let has_parts = match *code.kind() {
        Kind::Binary { op, .. } => matches!(code.text_of(op), "&&" | "||"),
        Kind::Unary { .. } | Kind::Macro { .. } => true,
        _ => code != inside,
    };
    let tree = &code.source().tree;
    let root = Order::root_of(tree, code.place.node).filter(|_| has_parts && helpers.can_ask());
    let Some(root) = root else {
        return vec![Answer::new(code.place.node, is)];
    };
    let mut answers = code.order_of(root).answers_if(tree, code.place.node, is);
    let range = inside.range();
    answers.retain(|answer| range.contains(&code.at(answer.question).range().start));
    answers
}

/// What some answers say about numbers, once `decided` has run. They can also be about code
/// before that, but not in another file.
pub(super) fn limited_by_all<'a>(
    answers: Vec<Answer>,
    decided: Code<'a>,
    helpers: &CheckHelpers<'a>,
) -> Vec<Limited<'a>> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let mut todo = answers;
    while let Some(answer) = todo.pop()
        && seen.len() < MAX_PARTS
    {
        if !seen.insert(answer) {
            continue;
        }
        let question = decided.at(answer.question);
        let limited = limited_by(question, answer.is, helpers).into_iter();
        found.extend(limited.map(|limited| {
            let since = match limited.between.is_empty() {
                true => question.range().end,
                false => limited.between.start,
            };
            Limited {
                number: value_of_arm(question, limited.number).unwrap_or(limited.number),
                between: since..decided.range().end,
                ..limited
            }
        }));
        let new = match question.kind() {
            // `let is_small = count <= MAX; if is_small { .. }`
            Kind::Path { .. } => question.always_made_from().map(|from| (from, answer.is)),
            // `match count > MAX { true => return, .. }`
            _ => asked_by(question).and_then(|(pattern, on)| match pattern.text() {
                "true" => Some((on, answer.is)),
                "false" => Some((on, !answer.is)),
                _ => None,
            }),
        };
        if let Some((from, is)) = new {
            todo.extend(answers_if(from, is, from, helpers));
        }
    }
    found
}

/// The pattern in a question, and what has to fit to it.
fn asked_by(question: Code<'_>) -> Option<(Code<'_>, Code<'_>)> {
    if let Kind::LetCondition { pattern, value } = *question.kind() {
        return Some((question.at(pattern), question.at(value)));
    }
    let arm = question.parent()?;
    let Kind::Arm { pattern, .. } = *arm.kind() else {
        return None;
    };
    let Kind::Match { on, .. } = *arm.parent()?.kind() else {
        return None;
    };
    (arm.at(pattern) == question).then(|| (question, arm.at(on)))
}

/// The `count` of `match count { x if x > MAX => .. }`, for the `x` in a question after the `if`.
fn value_of_arm<'a>(question: Code<'a>, code: Code<'a>) -> Option<Code<'a>> {
    let arm = code.created_by()?;
    let Kind::Arm {
        pattern,
        guard: Some(guard),
        ..
    } = *arm.kind()
    else {
        return None;
    };
    let is_all = matches!(arm.at(pattern).kind(), Kind::Binding { .. });
    let is_all = is_all && matches!(code.kind(), Kind::Path { .. });
    let is_asked = arm.at(guard).range().contains(&question.range().start);
    match *arm.parent()?.kind() {
        Kind::Match { on, .. } if is_all && is_asked => Some(arm.at(on)),
        _ => None,
    }
}

/// What the answer to one question says about numbers.
fn limited_by<'a>(question: Code<'a>, is: bool, helpers: &CheckHelpers<'a>) -> Vec<Limited<'a>> {
    if let Some((pattern, on)) = asked_by(question) {
        let mut found = in_pattern(pattern, on, is);
        if is_good(pattern, is) {
            found.extend(helpers.limited_after(on, Outcome::Good));
        }
        return found;
    }
    match *question.kind() {
        Kind::Binary { op, left, right } => {
            let sides = [left, right].map(|side| question.at(side));
            limited_by_sign(question, question.text_of(op), sides, is)
        }
        // `(1..=MAX).contains(&count)`
        Kind::MethodCall {
            receiver, ref args, ..
        } if question.name() == "contains" => match args[..] {
            [number] => in_range(question, question.at(receiver), question.at(number), is),
            _ => Vec::new(),
        },
        Kind::MethodCall { receiver, .. }
            if question.name() == "is_empty" && question.sure_targets().is_empty() =>
        {
            let end = match is {
                true => End::Most(Far::only(0)),
                false => End::Least(Far::only(1)),
            };
            vec![length(question, question.at(receiver), None, end)]
        }
        Kind::Await { .. }
        | Kind::Call { .. }
        | Kind::MethodCall { .. }
        | Kind::OrReturn { .. } => {
            let outcome = if is { Outcome::True } else { Outcome::False };
            let mut found = helpers.limited_after(question, outcome);
            let is_good = match question.name() {
                "is_ok" | "is_some" => is,
                "is_err" | "is_none" => !is,
                _ => false,
            };
            if let Some(value) = question
                .receiver()
                .filter(|_| is_good && !question.is_own_method())
            {
                found.extend(helpers.limited_after(value, Outcome::Good));
            }
            found
        }
        _ => Vec::new(),
    }
}

/// What `a < b` says about both of them, or that it is not so.
fn limited_by_sign<'a>(
    question: Code<'a>,
    sign: &str,
    [left, right]: [Code<'a>; 2],
    is: bool,
) -> Vec<Limited<'a>> {
    let compared = |low, high, is_less| compared(question, low, high, is_less);
    match (sign, is) {
        ("<", true) | (">=", false) => compared(left, right, true).into(),
        ("<=", true) | (">", false) => compared(left, right, false).into(),
        (">", true) | ("<=", false) => compared(right, left, true).into(),
        (">=", true) | ("<", false) => compared(right, left, false).into(),
        ("==", true) | ("!=", false) => {
            [compared(left, right, false), compared(right, left, false)].concat()
        }
        ("==", false) | ("!=", true) => {
            let is_zero = |code: Code| code.number() == Some(0);
            let sides = [(left, right), (right, left)].into_iter();
            let sides = sides.filter(|&(_, zero)| is_zero(zero));
            sides
                .map(|(number, zero)| not_zero(question, number, Some(zero)))
                .collect()
        }
        _ => Vec::new(),
    }
}

/// Whether a check went well if a pattern fits, or if it does not. If `Err(Error::Size)` does not
/// fit, there can still be another error.
fn is_good(pattern: Code, fits: bool) -> bool {
    let has_any = || match pattern.kind() {
        Kind::Pattern { parts, .. } => parts.iter().all(|&part| fits_always(pattern.at(part))),
        _ => true,
    };
    match pattern.is_for_good() {
        Some(true) => fits,
        Some(false) => !fits && has_any(),
        None => false,
    }
}

/// Whether a pattern is `_`, `..`, `()` or a name.
fn fits_always(pattern: Code) -> bool {
    match pattern.kind() {
        // `[]` has no parts either.
        Kind::Pattern { path: None, parts } => parts.is_empty() && !pattern.text().starts_with('['),
        Kind::Binding { inner: None, .. } => true,
        _ => false,
    }
}

/// Where the code runs that comes after this one, but only as long as this one always ran
/// before it.
pub(super) fn rest(code: Code) -> Region {
    let start = code.range().end;
    let mut last = code;
    for next in code.around() {
        // After `#[cfg(debug_assertions)] if count > MAX { return; }`, a release has no maximum.
        if last.source().tree.is_conditional(last.place.node) {
            break;
        }
        let is_last = |node: NodeId| next.at(node) == last;
        match *next.kind() {
            Kind::Block { .. } => return Region { code: next, start },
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
    Region { code: last, start }
}

/// What a limit still says after some code that ends with something like `count = MAX`. `None` if
/// the code does not make sure of it.
fn end_after(code: Code, limited: &Limited) -> Option<End> {
    let Kind::Block { body, value, .. } = code.kind() else {
        return None;
    };
    let is_same = |a: Code, b: Code| is_value(a) && Name::of(a) == Name::of(b);
    let numbers = [Some(limited.number), limited.by].map(|code| Some(start(code?).text()));
    let lines = body.iter().chain(value).rev();
    for line in lines.map(|&line| code.at(line)) {
        if let Kind::Assign {
            target,
            op: None,
            value,
        } = *line.kind()
        {
            let [target, value] = [target, value].map(|part| line.at(part));
            if is_same(target, limited.number) {
                return end_with(value, limited).filter(|_| limited.field.is_empty());
            }
            // `if 0 > count { count = 0; }`
            if limited.by.is_some_and(|by| is_same(target, by)) {
                return match limited.end {
                    End::Most(_) if is_at_most(limited.number, value) => {
                        Some(End::Most(Far::SAME.of(largest(value))))
                    }
                    End::Least(_) if is_at_most(value, limited.number) => {
                        Some(End::Least(Far::SAME.of(smallest(value))))
                    }
                    _ => None,
                };
            }
        }
        // `warn!("{count} is too much")` only shows it.
        let is_about_it = |part: Code| numbers.contains(&Some(part.text()));
        if line.library_macro().is_none() && line.inside().any(is_about_it) {
            return None;
        }
    }
    None
}

/// What is still true if the number can also be this `value`.
fn end_with(value: Code, limited: &Limited) -> Option<End> {
    let is_known = match limited.end {
        End::Most(far) => largest(value).zip(far.number).is_some_and(|(a, b)| a <= b),
        End::Least(far) => smallest(value).zip(far.number).is_some_and(|(a, b)| a >= b),
        End::NotZero => smallest(value).is_some_and(|value| value > 0),
    };
    if is_known {
        return Some(limited.end);
    }
    // After `if count >= MAX { count = MAX; }`, it can be the maximum.
    let by = limited.by?;
    match limited.end {
        End::Most(_) => is_at_most(value, by).then(|| End::Most(Far::SAME.of(largest(by)))),
        End::Least(_) => is_at_most(by, value).then(|| End::Least(Far::SAME.of(smallest(by)))),
        End::NotZero => None,
    }
}
