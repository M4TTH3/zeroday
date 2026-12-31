//! What the range of a loop says about its variable.

use zeroday_ast::Kind;

use super::value::{only_creator, without_wrappers};
use super::{Asked, Side, Sign};
use crate::Code;

/// So that strange code does not take forever.
const MAX_STEPS: usize = 20;

/// What `for i in 0..count` and `(0..count).map(|i| ..)` say about the `i`.
pub(super) fn in_loop(value: Code<'_>) -> Vec<Asked<'_>> {
    let variable = without_wrappers(value);
    let by = only_creator(variable);
    let is_all = |code: Code| matches!(code.kind(), Kind::Binding { inner: None, .. });
    let by = by.filter(|by| is_all(by.pattern().unwrapped()));
    let range = by.and_then(|by| match *by.kind() {
        Kind::For { over, .. } => range_of(by.at(over)),
        Kind::Param { .. } => range_of(goes_over(by)?),
        _ => None,
    });
    range.map_or_else(Vec::new, |range| within(range, variable, range, range))
}

/// What a range says about a value in it.
pub(crate) fn within<'a>(
    range: Code<'a>,
    value: Code<'a>,
    code: Code<'a>,
    since: Code<'a>,
) -> Vec<Asked<'a>> {
    let (start, end) = range.range_ends().unwrap_or_default();
    let ends = [
        start.map(|start| (Sign::AtLeast, start)),
        end.map(|end| (end_sign(range), end)),
    ];
    let ends = ends.into_iter().flatten();
    let asked = ends.map(|(sign, end)| Asked {
        code,
        since,
        left: Side::Code(value),
        sign,
        right: Side::Code(end),
    });
    asked.collect()
}

/// How a value in a range compares to its end.
pub(super) fn end_sign(range: Code) -> Sign {
    match range.range_includes_end() {
        true => Sign::AtMost,
        false => Sign::Less,
    }
}

/// What a closure goes over, if this is its only input. That is the `list` in `list.map(|x| ..)`.
fn goes_over(input: Code<'_>) -> Option<Code<'_>> {
    let closure = input.parent()?;
    let call = closure.parent()?;
    let is_closure = matches!(closure.kind(), Kind::Closure { .. }) && closure.params().len() == 1;
    call.receiver()
        .filter(|_| gives_each(call.name()) && is_closure)
}

/// Whether a method gives each item of a range or list to a closure.
pub(crate) fn gives_each(method: &str) -> bool {
    matches!(
        method,
        "all"
            | "any"
            | "filter"
            | "filter_map"
            | "find"
            | "find_map"
            | "flat_map"
            | "for_each"
            | "inspect"
            | "map"
            | "map_while"
            | "position"
            | "skip_while"
            | "take_while"
            | "try_for_each"
    )
}

/// The range that gives each item, as `0..count` does in `(0..count).rev()`.
pub(crate) fn range_of(code: Code<'_>) -> Option<Code<'_>> {
    let mut at = code;
    for _ in 0..MAX_STEPS {
        if at.range_ends().is_some() {
            return Some(at);
        }
        // These leave some out, or change the order.
        let is_same = matches!(
            at.name(),
            "by_ref"
                | "clone"
                | "filter"
                | "fuse"
                | "inspect"
                | "into_iter"
                | "into_par_iter"
                | "peekable"
                | "rev"
                | "skip"
                | "skip_while"
                | "step_by"
                | "take"
                | "take_while"
        );
        at = match at.kind() {
            Kind::MethodCall { receiver, .. } if is_same => at.at(*receiver),
            Kind::Path { .. } => at.always_made_from()?,
            _ => return None,
        };
    }
    None
}
