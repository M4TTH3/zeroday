//! What the range of a loop says about its variable.

use zeroday_ast::Kind;

use super::value::{Value, only_creator, without_wrappers};
use super::{Asked, Side, Sign};
use crate::Code;

/// So that strange code does not take forever.
const MAX_STEPS: usize = 20;

/// What `for i in 0..count` and `(0..count).map(|i| ..)` say about the `i`.
pub(super) fn in_loop<'a>(value: &Value<'a>) -> Vec<Asked<'a>> {
    let variable = without_wrappers(value.code());
    let by = only_creator(variable);
    let by = by.filter(|by| matches!(by.pattern().kind(), Kind::Binding { inner: None, .. }));
    let range = by.and_then(|by| match *by.kind() {
        Kind::For { over, .. } => range_of(by.at(over)),
        Kind::Param { .. } => range_of(goes_over(by)?),
        _ => None,
    });
    range.map_or_else(Vec::new, |range| within(range, variable, range, range))
}

/// What a range says about a value in it.
pub(super) fn within<'a>(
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
    let Some((start, Some(end))) = range.range_ends() else {
        return Sign::AtMost;
    };
    let from = start.map_or(range.range().start, |start| start.range().end);
    let between = &range.source().tree.source()[from..end.range().start];
    match between.contains("..=") || between.contains("...") {
        true => Sign::AtMost,
        false => Sign::Less,
    }
}

/// What a closure goes over, if this is its only input. That is the `list` in `list.map(|x| ..)`.
fn goes_over(input: Code<'_>) -> Option<Code<'_>> {
    let closure = input.parent()?;
    let call = closure.parent()?;
    let gives_each = matches!(
        call.name(),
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
    );
    let is_closure = matches!(closure.kind(), Kind::Closure { .. }) && closure.params().len() == 1;
    let is_library = call.sure_targets().is_empty();
    call.receiver()
        .filter(|_| gives_each && is_closure && is_library)
}

/// The range that gives each item, as `0..count` does in `(0..count).rev()`.
fn range_of(code: Code<'_>) -> Option<Code<'_>> {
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
            Kind::MethodCall { receiver, .. } if is_same && at.sure_targets().is_empty() => {
                at.at(*receiver)
            }
            Kind::Path { .. } => at.always_made_from()?,
            _ => return None,
        };
    }
    None
}
