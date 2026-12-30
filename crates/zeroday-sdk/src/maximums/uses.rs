//! Says whether somebody needs what a call gives, or only wants to know if it went well.

use std::collections::HashSet;

use zeroday_ast::{Kind, gives};

use crate::Code;

/// So that strange code does not take forever. Over this, nobody knows if it is used.
const MAX_STEPS: usize = 100;

/// Whether somebody uses what a call gives as a value. Nobody would write `header.load()?;` or
/// `drop(header.load());` if that did nothing.
pub(super) fn is_used(call: Code) -> bool {
    let mut seen = HashSet::new();
    let mut todo = vec![call];
    while let Some(code) = todo.pop()
        && seen.len() < MAX_STEPS
    {
        if !seen.insert(code) {
            continue;
        }
        let Some(next) = goes_to(code) else {
            return true;
        };
        todo.extend(next);
    }
    false
}

/// The code that has a value next. Empty if nobody needs more than whether it went well, and
/// `None` if something works with the value.
fn goes_to(code: Code<'_>) -> Option<Vec<Code<'_>>> {
    let Some(parent) = code.parent() else {
        return Some(Vec::new());
    };
    let is_it = |node| parent.at(node) == code;
    match *parent.kind() {
        Kind::Block { value, .. } if !value.is_some_and(is_it) => Some(Vec::new()),
        Kind::Loop { .. } => Some(Vec::new()),
        Kind::While { body, .. } | Kind::For { body, .. } if is_it(body) => Some(Vec::new()),
        Kind::Function { .. } => gives_nothing(parent).then(Vec::new),
        Kind::Return { .. } => {
            let is_end = |code: &Code| {
                let kind = code.kind();
                matches!(
                    kind,
                    Kind::Function { .. } | Kind::Closure { .. } | Kind::Async { .. }
                )
            };
            let ends = parent.around().find(is_end)?;
            let is_function = matches!(ends.kind(), Kind::Function { .. });
            (is_function && gives_nothing(ends)).then(Vec::new)
        }
        Kind::Let { pattern, .. } | Kind::LetCondition { pattern, .. } => {
            taken_by(parent.at(pattern))
        }
        Kind::Match { on, ref arms } if is_it(on) => {
            let patterns = arms.iter().map(|&arm| parent.at(arm).pattern());
            let taken = patterns.map(taken_by).collect::<Option<Vec<_>>>()?;
            Some(taken.concat())
        }
        Kind::Assign { target, .. } => (parent.at(target).text() == "_").then(Vec::new),
        Kind::MethodCall { receiver, .. } if is_it(receiver) => by_method(parent),
        Kind::Call { .. } if parent.name() == "drop" => Some(Vec::new()),
        Kind::Call { .. } if matches!(parent.name(), "Ok" | "Some" | "block_on" | "timeout") => {
            Some(vec![parent])
        }
        Kind::If { condition, .. } if is_it(condition) => None,
        Kind::Arm { body, .. } if !is_it(body) => None,
        Kind::Block { .. }
        | Kind::If { .. }
        | Kind::Match { .. }
        | Kind::Arm { .. }
        | Kind::Async { .. }
        | Kind::Await { .. }
        | Kind::OrReturn { .. } => Some(vec![parent]),
        _ => None,
    }
}

/// The same for what a method is called on.
fn by_method(call: Code<'_>) -> Option<Vec<Code<'_>>> {
    match call.name() {
        "err" | "expect_err" | "is_err" | "is_ok" | "unwrap_err" => Some(Vec::new()),
        "or_else" => Some(vec![call]),
        // `header.load().map(|_| ())?;`
        "and_then" | "map" => {
            let inputs = call.args().first()?.params();
            taken_by(inputs.first()?.pattern())
        }
        name => gives(name).map(|_| vec![call]),
    }
}

/// The same for what fits to a pattern. That is every use of the variables in it.
fn taken_by(pattern: Code<'_>) -> Option<Vec<Code<'_>>> {
    let mut found = Vec::new();
    let mut todo = vec![pattern];
    while let Some(pattern) = todo.pop() {
        match pattern.kind() {
            Kind::Binding { .. } if pattern.text().starts_with('_') => {}
            Kind::Binding { .. } => {
                let mut uses = pattern.variable_uses();
                // `debug!("{loaded:?}")` only shows it, but `loaded?` after that says more.
                let is_shown = |used: &Code| {
                    let by = used.parent();
                    by.is_some_and(|by| by.library_macro().is_some())
                };
                uses.retain(|used| !is_shown(used));
                if uses.is_empty() {
                    return None;
                }
                found.extend(uses);
            }
            Kind::AnyOf { options } => todo.extend(options.iter().map(|&one| pattern.at(one))),
            // `_`, `()` or `..`, but not `[]`.
            Kind::Pattern { path: None, parts } if parts.is_empty() => {
                if pattern.text().starts_with('[') {
                    return None;
                }
            }
            _ if pattern.is_for_good() == Some(false) => {}
            Kind::Pattern {
                path: Some(_),
                parts,
            } if pattern.is_for_good() == Some(true) => {
                let parts: Vec<_> = parts.iter().map(|&part| pattern.at(part)).collect();
                // `Some(_)` asks if there is a value, as `is_some` does.
                let is_any = |part: &Code| part.text() == "_";
                if pattern.text().starts_with("Some") && parts.iter().any(is_any) {
                    return None;
                }
                todo.extend(parts);
            }
            _ => return None,
        }
    }
    Some(found)
}

/// Whether the result of a function is nothing, or something like `Result<(), Error>`.
fn gives_nothing(function: Code) -> bool {
    let Some(result) = function.result() else {
        return true;
    };
    let value = match result.kind() {
        Kind::NamedType { types, .. } => types.first().map(|&first| result.at(first)),
        _ => None,
    };
    value.unwrap_or(result).text() == "()"
}
