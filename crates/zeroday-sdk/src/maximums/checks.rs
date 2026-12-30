//! Finds code that limits a number, as in `if count > MAX { return Err(..) }`.
//!
//! A mistake here hides a real bug without a trace. If something is not clear, there is no
//! limit.

use zeroday_ast::{Kind, NodeId};

use super::arms::checks_of_match;
use super::helpers::{Answer, Helpers, Limited};
use super::values::{is_signed, is_value};
use crate::Code;

/// So that strange code does not take forever. What comes after that limits nothing. With
/// `let b = a && a; let c = b && b;` and so on, the parts double with each line.
const MAX_PARTS: usize = 1000;

/// Something that limits a number in a part of a function.
#[derive(Debug)]
pub(super) struct Check<'a> {
    pub limited: Limited<'a>,
    pub part: Part<'a>,
}

/// Some code from one byte of the file on.
#[derive(Clone, Copy, Debug)]
pub(super) struct Part<'a> {
    pub code: Code<'a>,
    pub start: usize,
}

impl<'a> Part<'a> {
    pub fn all_of(code: Code<'a>) -> Self {
        Part {
            code,
            start: code.range().start,
        }
    }

    pub fn end(self) -> usize {
        self.code.range().end
    }
}

/// What some code limits.
pub(super) fn checks<'a>(code: Code<'a>, helpers: &Helpers<'a>) -> Vec<Check<'a>> {
    let mut all = Vec::new();
    let mut add = |numbers: Vec<Limited<'a>>, part: Part<'a>| {
        let numbers = numbers.into_iter();
        all.extend(numbers.map(|limited| Check { limited, part }));
    };
    let limited_if = |condition, is_true| limited_if(condition, is_true, helpers);
    match *code.kind() {
        Kind::If {
            condition,
            then,
            otherwise,
        } => {
            let [condition, then] = [condition, then].map(|part| code.at(part));
            let otherwise = otherwise.map(|part| code.at(part));
            add(limited_if(condition, true), Part::all_of(then));
            let mut others = limited_if(condition, false);
            if let Some(otherwise) = otherwise {
                add(others.clone(), Part::all_of(otherwise));
            }
            if !then.always_leaves() {
                others.retain(|limited| limited.by.is_some_and(|by| sets(then, limited, by)));
            }
            add(others, rest(code));
            if otherwise.is_some_and(Code::always_leaves) {
                add(limited_if(condition, true), rest(code));
            }
        }
        Kind::Arm {
            guard: Some(guard),
            body,
            ..
        } => add(
            limited_if(code.at(guard), true),
            Part::all_of(code.at(body)),
        ),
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
                helpers.limited_after(code.at(value), Answer::Good),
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
                helpers.limited_after(code.at(value), Answer::Good),
                rest(code),
            );
        }
        Kind::Call { .. } | Kind::MethodCall { .. } => {
            add(helpers.limited_after(code, Answer::Any), rest(code));
            if let ("expect" | "unwrap", Some(value)) = (code.name(), code.receiver()) {
                add(helpers.limited_after(value, Answer::Good), rest(code));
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
    helpers: &Helpers<'a>,
) -> Vec<Limited<'a>> {
    let mut found = Vec::new();
    let mut todo = vec![(condition, is_true, None)];
    for _ in 0..MAX_PARTS {
        let Some((condition, is_true, since)) = todo.pop() else {
            break;
        };
        let known = found.len();
        let compared = |number, by| compared(condition, number, Some(by));
        match *condition.kind() {
            Kind::Unary { op, value } if condition.text_of(op) == "!" => {
                todo.push((condition.at(value), !is_true, since));
            }
            Kind::Binary { op, left, right } => {
                let [left, right] = [left, right].map(|side| condition.at(side));
                match (condition.text_of(op), is_true) {
                    ("&&", true) | ("||", false) => {
                        todo.extend([left, right].map(|side| (side, is_true, since)));
                    }
                    ("<" | "<=", true) | (">" | ">=", false) => found.push(compared(left, right)),
                    (">" | ">=", true) | ("<" | "<=", false) => found.push(compared(right, left)),
                    ("==", true) | ("!=", false) => {
                        found.extend([compared(left, right), compared(right, left)]);
                    }
                    _ => {}
                }
            }
            // `let is_small = count <= MAX; if is_small { .. }`
            Kind::Path { .. } => {
                let from = condition.always_made_from();
                todo.extend(from.map(|from| (from, is_true, Some(from.range().end))));
            }
            // `(1..=MAX).contains(&count)`
            Kind::MethodCall {
                receiver, ref args, ..
            } if condition.name() == "contains" && is_true => {
                let ends = condition.at(receiver).range_ends();
                if let (&[number], Some((min, Some(max)))) = (&args[..], ends) {
                    let number = condition.at(number);
                    found.extend(min.map(|min| compared(min, number)));
                    found.push(compared(number, max));
                }
            }
            Kind::LetCondition { pattern, value }
                if condition.at(pattern).is_for_good() == Some(is_true) =>
            {
                found.extend(helpers.limited_after(condition.at(value), Answer::Good));
            }
            Kind::Call { .. } | Kind::MethodCall { .. } => {
                let answer = match is_true {
                    true => Answer::True,
                    false => Answer::False,
                };
                found.extend(helpers.limited_after(condition, answer));
                let is_good = match condition.name() {
                    "is_ok" | "is_some" => is_true,
                    "is_err" | "is_none" => !is_true,
                    _ => false,
                };
                if let Some(value) = condition.receiver().filter(|_| is_good) {
                    found.extend(helpers.limited_after(value, Answer::Good));
                }
            }
            _ => {}
        }
        let new = found[known..].iter_mut();
        new.for_each(|limited| limited.since = since);
    }
    found
}

pub(super) fn compared<'a>(check: Code<'a>, number: Code<'a>, by: Option<Code<'a>>) -> Limited<'a> {
    Limited {
        number,
        field: String::new(),
        by,
        check,
        is_sure: true,
        is_signed: is_value(number) && is_signed(number),
        since: None,
    }
}

/// Where the code runs that comes after this one, but only as long as this one always ran
/// before it.
pub(super) fn rest(code: Code) -> Part {
    let start = code.range().end;
    let mut last = code;
    for next in code.around() {
        // After `#[cfg(debug_assertions)] if count > MAX { return; }`, a release has no maximum.
        if last.source().tree.is_conditional(last.place.node) {
            break;
        }
        let is_last = |node: NodeId| next.at(node) == last;
        match *next.kind() {
            Kind::Block { .. } => return Part { code: next, start },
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
    Part { code: last, start }
}

/// The last thing that a block does.
fn last(mut code: Code) -> Option<Code> {
    while let Kind::Block { body, value, .. } = code.kind() {
        code = code.at(value.or(body.last().copied())?);
    }
    Some(code)
}

/// Whether some code ends with `count = MAX`.
fn sets(code: Code, limited: &Limited, to: Code) -> bool {
    last(code).is_some_and(|last| match *last.kind() {
        Kind::Assign {
            target,
            op: None,
            value,
        } => {
            limited.field.is_empty()
                && last.at(target).text() == limited.number.text()
                && last.at(value).text() == to.text()
        }
        _ => false,
    })
}

/// What `count.min(MAX)` cannot be larger than, if some code is that. These are both of its
/// parts.
pub(super) fn cut_to(code: Code) -> Option<Vec<Code>> {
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
    code.sure_targets().is_empty().then_some(by)
}
