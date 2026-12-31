//! Finds code that limits a number, as in `if count > MAX { return Err(..) }`. A minimum such as
//! the one of `if count == 0 { return Err(..) }` is a limit too.
//!
//! A mistake here hides a real bug without a trace. If something is not clear, there is no
//! limit.

use std::collections::HashSet;

use zeroday_ast::{Answer, Kind, NodeId, Order};

use super::arms::checks_of_match;
use super::asked::limits_of;
use super::far::{End, Far};
use super::helpers::{CheckHelpers, Limited, Outcome, in_data, length};
use super::names::{Name, start};
use super::others::Missing;
use super::promises::{can_be, value};
use super::ranges::{Loop, is_at_most, largest, smallest};
use super::values::is_value;
use crate::comparison::asked_by;
use crate::{Code, Condition};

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

    /// The last byte of some code, so this is in each region with that code.
    pub fn end_of(code: Code<'a>) -> Self {
        Region {
            code,
            start: code.range().end,
        }
    }

    pub fn end(self) -> usize {
        self.code.range().end
    }

    /// Whether what is known here is also known in all of another region.
    pub fn has(self, other: Self) -> bool {
        let [all, part] = [self.code, other.code].map(|code| code.range());
        let is_inside = all.start <= part.start && self.start <= other.start && part.end <= all.end;
        let is_its_end = self.code == other.code && other.start == part.end;
        is_inside && !(is_its_end && can_end_early(self.code))
    }
}

/// Whether some code can be over before its last part runs. What `a` says in `a && b` is only so in
/// the `b`, and a `break` can leave a block with a label.
fn can_end_early(code: Code) -> bool {
    match code.kind() {
        Kind::Binary { op, .. } => matches!(code.text_of(*op), "&&" | "||"),
        Kind::Block { label, .. } => label.is_some(),
        _ => false,
    }
}

/// The same check for several numbers.
fn in_region<'a>(numbers: Vec<Limited<'a>>, region: Region<'a>) -> impl Iterator<Item = Check<'a>> {
    let numbers = numbers.into_iter();
    numbers.map(move |limited| Check { limited, region })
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
            let mut all: Vec<Check> = in_region(inside, Region::all_of(body)).collect();
            // After a `break`, nobody knows what the condition said.
            let is_break = |part: Code| matches!(part.kind(), Kind::Break { .. });
            if !body.inside().any(is_break) {
                let after = limited_if(condition, false, helpers);
                all.extend(in_region(after, rest(code)));
            }
            all
        }
        Kind::Match { .. } => checks_of_match(code, helpers),
        _ => {
            let after = limited_after(code, helpers);
            let after = in_region(after, rest(code));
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
    let mut add = |numbers, region| all.extend(in_region(numbers, region));
    let if_true = limited_if(condition, true, helpers);
    let if_false = limited_if(condition, false, helpers);
    add(if_true.clone(), Region::all_of(then));
    if let Some(otherwise) = otherwise {
        add(if_false.clone(), Region::all_of(otherwise));
    }
    let after = if_false.into_iter().filter_map(|limited| {
        if then.always_leaves() {
            return Some(limited);
        }
        Some(Limited {
            end: end_after(then, &limited)?,
            since: code,
            by_since: code,
            // The other way still has the number from before.
            untouched: otherwise.or(limited.untouched),
            ..limited
        })
    });
    add(after.collect(), rest(code));
    if otherwise.is_some_and(Code::always_leaves) {
        add(if_true, rest(code));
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
                (Some("assert_eq" | "assert_ne"), _) => {
                    let said = Condition::new(code, Answer::new(code.place.node, true));
                    asked_by(said).into_iter().flat_map(limits_of).collect()
                }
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
        } => match code.at(pattern).is_for_good() {
            Some(true) => helpers.limited_after(code.at(value), Outcome::Good),
            _ => {
                let fits = Condition::new(code, Answer::new(code.place.node, true));
                asked_by(fits).into_iter().flat_map(limits_of).collect()
            }
        },
        Kind::Call { .. } | Kind::MethodCall { .. } => {
            let mut all = helpers.limited_after(code, Outcome::Any);
            match (code.name(), code.receiver(), &code.args()[..]) {
                ("expect" | "unwrap", Some(value), _) => {
                    all.extend(helpers.limited_after(value, Outcome::Good));
                }
                ("truncate", Some(list), &[max]) if code.sure_targets().is_empty() => {
                    let end = End::Most(Far::SAME.of(largest(max)));
                    all.push(Limited {
                        untouched: None,
                        ..length(code, list, Some(max), end)
                    });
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
    in_region(numbers, after_operand(code, left, op)).collect()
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
            in_region(numbers, Region::all_of(body)).collect()
        }
        _ => Vec::new(),
    }
}

/// What a loop such as `for i in 0..count` says about its numbers.
fn checks_of_loop<'a>(code: Code<'a>) -> impl Iterator<Item = Check<'a>> {
    let found = Loop::of(code).into_iter();
    found.flat_map(|Loop { said, body }| in_region(said, Region::all_of(body)))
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

/// What some answers say about numbers. They are about questions in the same file as `code`.
pub(super) fn limited_by_all<'a>(
    answers: Vec<Answer>,
    code: Code<'a>,
    helpers: &CheckHelpers<'a>,
) -> Vec<Limited<'a>> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let never = |answer| (answer, Missing::Never);
    let mut todo: Vec<(Answer, Missing)> = answers.into_iter().map(never).collect();
    while let Some((answer, missing)) = todo.pop()
        && seen.len() < MAX_PARTS
    {
        if !seen.insert(answer) {
            continue;
        }
        let condition = Condition::new(code, answer);
        let limited = limited_by(condition, helpers).into_iter();
        found.extend(limited.filter_map(|limited| {
            let limited = Limited {
                missing: missing.and(limited.missing)?,
                ..limited
            };
            Some(match value_of_arm(condition.code, limited.number) {
                Some(on) => Limited {
                    number: on,
                    since: on,
                    ..limited
                },
                None => limited,
            })
        }));
        // `let is_small = count <= MAX; if is_small { .. }`
        let from = condition.value().map(|(from, is)| (from, is, missing));
        let from = from.or_else(|| {
            let (from, is, inside) = asked_inside(&condition)?;
            Some((from, is, missing.and(inside)?))
        });
        if let Some((from, is, missing)) = from {
            let answers = answers_if(from, is, from, helpers).into_iter();
            todo.extend(answers.map(|answer| (answer, missing)));
        }
    }
    found
}

/// The `all > MAX` in `count.checked_add(more).is_none_or(|all| all > MAX)`, and whether that is
/// so.
fn asked_inside<'a>(condition: &Condition<'a>) -> Option<(Code<'a>, bool, Missing<'a>)> {
    let call = condition.code;
    let args = call.args();
    // What it says without a number.
    let (otherwise, closure) = match (call.name(), &args[..]) {
        ("is_ok_and" | "is_some_and", &[closure]) => (false, closure),
        ("is_none_or", &[closure]) => (true, closure),
        ("map_or", &[otherwise, closure]) => match otherwise.text() {
            "false" => (false, closure),
            "true" => (true, closure),
            _ => return None,
        },
        _ => return None,
    };
    closure.runs_for()?;
    let missing = match otherwise == condition.is {
        true => Missing::Closure(closure),
        false => Missing::Never,
    };
    // `is_admin || count <= MAX` can also be an early `return true;`.
    let outcome = match condition.is {
        true => Outcome::True,
        false => Outcome::False,
    };
    let exits = closure.exits_without(|_| false).into_iter();
    let mut asked = exits.filter(|&exit| can_be(exit, outcome));
    let only = asked.next().filter(|_| asked.next().is_none())?;
    Some((value(only, outcome), condition.is, missing))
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
fn limited_by<'a>(condition: Condition<'a>, helpers: &CheckHelpers<'a>) -> Vec<Limited<'a>> {
    let Condition {
        code: question,
        about,
        is,
        ..
    } = condition;
    let mut found: Vec<Limited> = asked_by(condition)
        .into_iter()
        .flat_map(limits_of)
        .collect();
    match question.kind() {
        // That it went well is known below all of it, see `limited_after`.
        Kind::Let { .. } => {}
        Kind::OrReturn { .. } if condition.only_no_error => {}
        Kind::Await { .. }
        | Kind::Call { .. }
        | Kind::MethodCall { .. }
        | Kind::OrReturn { .. } => {
            let outcome = if is { Outcome::True } else { Outcome::False };
            found.extend(helpers.limited_after(question, outcome));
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
        }
        _ if question != about && is_good(question.pattern(), is) => {
            found.extend(helpers.limited_after(about, Outcome::Good));
        }
        _ => {}
    }
    found
}

/// Whether a check went well if a pattern fits, or if it does not. If `Err(Error::Size)` does not
/// fit, there can still be another error.
fn is_good(pattern: Code, fits: bool) -> bool {
    let has_any = || match pattern.kind() {
        Kind::Pattern { parts, .. } => parts.iter().all(|&part| pattern.at(part).fits_always()),
        _ => true,
    };
    match pattern.is_for_good() {
        Some(true) => fits,
        Some(false) => !fits && has_any(),
        None => false,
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
