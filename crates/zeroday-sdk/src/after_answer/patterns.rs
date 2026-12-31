//! Which values fit to a pattern.

use zeroday_ast::NodeId;

use super::case::{Case, Inside};
use crate::{Code, Kind, Literal};

/// The pattern and the value of a question such as `let Some(x) = y`, or of the arm of a `match`.
pub(super) fn asked_by(question: Code<'_>) -> Option<(Code<'_>, Code<'_>)> {
    match *question.kind() {
        Kind::LetCondition { pattern, value }
        | Kind::Let {
            pattern,
            value: Some(value),
            otherwise: Some(_),
            ..
        } => return Some((question.at(pattern), question.at(value))),
        _ => {}
    }
    let arm = question.parent()?;
    let is_pattern =
        matches!(*arm.kind(), Kind::Arm { pattern, .. } if arm.at(pattern) == question);
    let Kind::Match { on, .. } = *arm.parent().filter(|_| is_pattern)?.kind() else {
        return None;
    };
    Some((question, arm.at(on)))
}

/// Whether some code is a question by itself, so that the answer is yes or no.
pub(super) fn is_condition(code: Code) -> bool {
    if let Kind::Binary { op, .. } = *code.kind() {
        let op = code.text_of(op);
        return matches!(op, "==" | "!=" | "<" | "<=" | ">" | ">=" | "&&" | "||");
    }
    let order = code.order();
    order.is_some_and(|(order, _)| order.is_asked(code.place.node))
}

/// Each `A` and `B` in `A | B`.
pub(super) fn options(pattern: Code<'_>) -> Vec<Code<'_>> {
    let mut found = Vec::new();
    let mut todo = vec![pattern];
    while let Some(pattern) = todo.pop() {
        match pattern.kind() {
            Kind::AnyOf { options } => {
                todo.extend(options.iter().rev().map(|&option| pattern.at(option)));
            }
            _ => found.push(pattern),
        }
    }
    found
}

/// Whether a value fits to a pattern, if we know that.
pub(super) fn fits<'a>(pattern: Code<'a>, case: Case<'a>) -> Option<bool> {
    let mut answer = Some(false);
    let mut todo = vec![(pattern, case)];
    while let Some((pattern, case)) = todo.pop() {
        let fits = match pattern.kind() {
            _ if fits_always(pattern) => Some(true),
            Kind::AnyOf { options } => {
                todo.extend(options.iter().map(|&option| (pattern.at(option), case)));
                continue;
            }
            Kind::Binding {
                inner: Some(inner), ..
            } => {
                todo.push((pattern.at(*inner), case));
                continue;
            }
            Kind::Literal(Literal::Bool) => {
                case.as_bool().map(|is| is == (pattern.text() == "true"))
            }
            kind => match (pattern.is_for_good(), case.is_good(), kind) {
                (Some(true), Some(true), Kind::Pattern { parts, .. }) if parts.len() == 1 => {
                    let content = case.content().unwrap_or(Case::UNKNOWN);
                    todo.push((pattern.at(parts[0]), content));
                    continue;
                }
                (Some(false), Some(false), kind) => is_any(pattern, kind).then_some(true),
                (Some(wanted), Some(is), _) => (wanted != is).then_some(false),
                (Some(_), None, _) => None,
                (None, ..) => match case.inside {
                    Inside::Fits(known) if case.good == 0 => fits_too(known, pattern),
                    _ => None,
                },
            },
        };
        match fits {
            Some(true) => return Some(true),
            Some(false) => {}
            None => answer = None,
        }
    }
    answer
}

/// What a value is if it fits to a pattern.
pub(super) fn case_of(pattern: Code<'_>) -> Case<'_> {
    let mut good = 0;
    let mut at = pattern;
    loop {
        at = match (at.kind(), at.is_for_good()) {
            (_, Some(false)) => return Case::bad(at.name()).in_good(good),
            (Kind::Pattern { parts, .. }, Some(true)) if parts.len() == 1 => {
                good += 1;
                at.at(parts[0])
            }
            (
                Kind::Binding {
                    inner: Some(inner), ..
                },
                _,
            ) => at.at(*inner),
            _ => break,
        };
    }
    let inside = match at.kind() {
        Kind::Literal(Literal::Bool) => Inside::Is(at.text() == "true"),
        _ if fits_always(at) => Inside::Unknown,
        _ => Inside::Fits(at),
    };
    Case::good(good, inside)
}

/// The same if it does not fit.
pub(super) fn case_without(pattern: Code<'_>) -> Case<'_> {
    match (pattern.kind(), pattern.is_for_good()) {
        (Kind::Literal(Literal::Bool), _) => Case::is(pattern.text() != "true"),
        (kind, Some(is_good)) if is_any(pattern, kind) => match is_good {
            true if pattern.name() == "Some" => Case::NONE,
            true => Case::ERR,
            false => Case::GOOD,
        },
        _ => Case::UNKNOWN,
    }
}

/// Whether a pattern is `_`, `..`, `()` or a name.
fn fits_always(pattern: Code) -> bool {
    match pattern.kind() {
        // `[]` has no parts either.
        Kind::Pattern { path: None, parts } => parts.is_empty() && !pattern.text().starts_with('['),
        Kind::Binding { inner: None, .. } => true,
        // `Login { name }`
        Kind::Named { value, .. } => {
            matches!(pattern.at(*value).kind(), Kind::Binding { inner: None, .. })
        }
        _ => false,
    }
}

/// Whether `Err(_)` or `Login { .. }` does not ask what is in there.
fn is_any(pattern: Code, kind: &Kind) -> bool {
    match kind {
        Kind::Pattern { parts, .. } => parts.iter().all(|&part| fits_always(pattern.at(part))),
        _ => true,
    }
}

/// Whether everything that fits to a pattern also fits to another one for the same value, as
/// `Event::Login(user)` does to `Event::Login(_)`.
fn fits_too(known: Code, pattern: Code) -> Option<bool> {
    let mut all = options(known).into_iter().map(|known| {
        if known.text() == pattern.text() {
            return Some(true);
        }
        let is_literal = |code: Code| matches!(code.kind(), Kind::Literal(_));
        if let (Some(one), Some(other)) = (name_of(known), name_of(pattern)) {
            return match one.name() == other.name() {
                true => is_any(pattern, pattern.kind()).then_some(true),
                // Two constants can be the same number.
                false => (is_case(one) && is_case(other)).then_some(false),
            };
        }
        let is_same = match (known.number(), pattern.number()) {
            (Some(one), Some(other)) => one == other,
            _ => known.text() == pattern.text(),
        };
        (is_literal(known) && is_literal(pattern)).then_some(is_same)
    });
    let first = all.next()?;
    first.filter(|_| all.all(|other| other == first))
}

/// The `Event::Login` in `Event::Login(user)` and `Event::Login { user }`.
fn name_of(pattern: Code<'_>) -> Option<Code<'_>> {
    match *pattern.kind() {
        Kind::Pattern { path, .. } => Some(pattern.at(path?)),
        Kind::Path { .. } => Some(pattern),
        _ => None,
    }
}

/// Whether this is a case such as `Event::Login`, and not a constant such as `MAX`.
fn is_case(path: Code) -> bool {
    let name = path.name();
    let is_variant = |code: Code| matches!(code.kind(), Kind::Variant { .. });
    name.starts_with(char::is_uppercase) && name.contains(char::is_lowercase)
        || path.definitions().into_iter().any(is_variant)
}

impl<'a> Code<'a> {
    /// The part of the pattern `(a, b)` that gets one item. `item` has its number and how many there
    /// are. `None` if a `..` stands for it, and for a variable that gets all of them.
    pub(crate) fn part_for(self, (number, count): (usize, usize)) -> Option<Code<'a>> {
        let Kind::Pattern { path: None, parts } = self.kind() else {
            return None;
        };
        // `_` fits to each of them.
        if parts.is_empty() {
            return Some(self);
        }
        let is_rest = |&part: &NodeId| self.at(part).text() == "..";
        let number = match parts.iter().position(is_rest) {
            Some(rest) if number >= rest => {
                let from_end = count - number;
                parts.len().checked_sub(from_end).filter(|&at| at > rest)?
            }
            _ => number,
        };
        parts.get(number).map(|&part| self.at(part))
    }
}
