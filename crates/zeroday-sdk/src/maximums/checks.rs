//! Finds code that limits a number, as in `if count > MAX { return Err(..) }`.
//!
//! A mistake here hides a real bug without a trace. If something is not clear, there is no
//! limit.

use std::collections::HashSet;

use zeroday_ast::{Answer, Kind, NodeId, Order};

use super::arms::checks_of_match;
use super::helpers::{CheckHelpers, Limited, Outcome};
use super::names::{Field, Name, start};
use super::ranges::{in_range, is_at_most};
use super::values::{is_signed, is_value};
use crate::Code;

/// So that strange code does not take forever. What comes after that limits nothing. With
/// `let b = a && a; let c = b && b;` and so on, the parts double with each line.
const MAX_PARTS: usize = 1000;

/// Something that limits a number in a part of a function.
#[derive(Debug)]
pub(super) struct Check<'a> {
    pub limited: Limited<'a>,
    pub part: Region<'a>,
    /// What can run between the check and the part, as the `{ .. }` in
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

/// What some code limits.
pub(super) fn checks<'a>(code: Code<'a>, helpers: &CheckHelpers<'a>) -> Vec<Check<'a>> {
    let mut all = Vec::new();
    let mut add_after = |numbers: Vec<Limited<'a>>, part: Region<'a>, way: Option<Code<'a>>| {
        let way = way.filter(|way| !way.always_leaves());
        all.extend(numbers.into_iter().map(|limited| Check {
            limited,
            part,
            ways: Vec::from_iter(way),
        }));
    };
    let mut add = |numbers, part| add_after(numbers, part, None);
    let limited_if = |condition, is_true| limited_if(condition, is_true, helpers);
    match *code.kind() {
        Kind::If {
            condition,
            then,
            otherwise,
        } => {
            let [condition, then] = [condition, then].map(|part| code.at(part));
            let otherwise = otherwise.map(|part| code.at(part));
            let if_true = limited_if(condition, true);
            add_after(if_true.clone(), Region::all_of(then), None);
            let mut others = limited_if(condition, false);
            if let Some(otherwise) = otherwise {
                add_after(others.clone(), Region::all_of(otherwise), None);
            }
            if !then.always_leaves() {
                others.retain(|limited| cuts(then, limited));
            }
            add_after(others, rest(code), otherwise);
            if otherwise.is_some_and(Code::always_leaves) {
                add_after(if_true, rest(code), Some(then));
            }
        }
        Kind::While {
            condition, body, ..
        } => {
            let [condition, body] = [condition, body].map(|part| code.at(part));
            add(limited_if(condition, true), Region::all_of(body));
            // After a `break`, nobody knows what the condition said.
            let is_break = |part: Code| matches!(part.kind(), Kind::Break { .. });
            if !body.inside().any(is_break) {
                add(limited_if(condition, false), rest(code));
            }
        }
        Kind::Macro { ref args, .. }
            if matches!(code.library_macro(), Some("assert" | "ensure")) =>
        {
            if let Some(&first) = args.first() {
                add(limited_if(code.at(first), true), rest(code));
            }
        }
        Kind::Match { .. } => all.extend(checks_of_match(code, helpers)),
        // `&data[4..4 + count]` stops if there is less data.
        Kind::Index { index, .. } => {
            let (start, end) = code.at(index).range_ends().unwrap_or_default();
            let ends = [start, end].into_iter().flatten();
            let ends = ends.map(|end| compared(code, end, None));
            add(ends.collect(), rest(code));
        }
        Kind::OrReturn { value } => {
            add(
                helpers.limited_after(code.at(value), Outcome::Good),
                rest(code),
            );
        }
        Kind::Let {
            pattern,
            value: Some(value),
            otherwise: Some(_),
            ..
        } if code.at(pattern).is_for_good() == Some(true) => {
            add(
                helpers.limited_after(code.at(value), Outcome::Good),
                rest(code),
            );
        }
        Kind::Call { .. } | Kind::MethodCall { .. } => {
            add(helpers.limited_after(code, Outcome::Any), rest(code));
            if let ("expect" | "unwrap", Some(value)) = (code.name(), code.receiver()) {
                add(helpers.limited_after(value, Outcome::Good), rest(code));
            }
        }
        _ => {}
    }
    all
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
        let mut found = Vec::new();
        if is {
            found.extend(in_range(pattern, on));
        }
        if is_good(pattern, is) {
            found.extend(helpers.limited_after(on, Outcome::Good));
        }
        return found;
    }
    let compared = |number, by| compared(question, number, Some(by));
    match *question.kind() {
        Kind::Binary { op, left, right } => {
            let [left, right] = [left, right].map(|side| question.at(side));
            match (question.text_of(op), is) {
                ("<" | "<=", true) | (">" | ">=", false) => vec![compared(left, right)],
                (">" | ">=", true) | ("<" | "<=", false) => vec![compared(right, left)],
                ("==", true) | ("!=", false) => vec![compared(left, right), compared(right, left)],
                _ => Vec::new(),
            }
        }
        // `(1..=MAX).contains(&count)`
        Kind::MethodCall {
            receiver, ref args, ..
        } if question.name() == "contains" && is => {
            let ends = question.at(receiver).range_ends();
            let (&[number], Some((min, Some(max)))) = (&args[..], ends) else {
                return Vec::new();
            };
            let number = question.at(number);
            let min = min.map(|min| compared(min, number));
            min.into_iter().chain([compared(number, max)]).collect()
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
            if let Some(value) = question.receiver().filter(|_| is_good) {
                found.extend(helpers.limited_after(value, Outcome::Good));
            }
            found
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

pub(super) fn compared<'a>(check: Code<'a>, number: Code<'a>, by: Option<Code<'a>>) -> Limited<'a> {
    Limited {
        number,
        field: Field::new(),
        by,
        check,
        is_sure: true,
        is_signed: is_value(number) && is_signed(number),
        between: 0..0,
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

/// Whether some code ends with something like `count = MAX`, so that the number is fine after it
/// too.
fn cuts(code: Code, limited: &Limited) -> bool {
    let (Kind::Block { body, value, .. }, Some(by)) = (code.kind(), limited.by) else {
        return false;
    };
    let is_same = |a: Code, b: Code| is_value(a) && Name::of(a) == Name::of(b);
    let numbers = [limited.number, by].map(|number| start(number).text());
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
                return limited.field.is_empty() && is_at_most(value, by);
            }
            // `if count < 0 { count = 0; }`
            if is_same(target, by) {
                return is_at_most(limited.number, value);
            }
        }
        // `warn!("{count} is too much")` only shows it.
        let is_about_it = |part: Code| numbers.contains(&part.text());
        if line.library_macro().is_none() && line.inside().any(is_about_it) {
            return false;
        }
    }
    false
}
