//! Compares numbers that are written in the code, and knows what loops over ranges say.

use zeroday_ast::Kind;

use super::asked::limits_of;
use super::helpers::{Limited, compared, index_in_data};
use crate::Code;
use crate::comparison::{Value, gives_each, range_of, within};

/// What a loop such as `for i in 0..count` says. `(0..count).map(|i| ..)` is one too.
pub(super) struct Loop<'a> {
    /// That is something about the `i`, but also about the `count`. It is at least 1 if somebody
    /// gets into the loop.
    pub said: Vec<Limited<'a>>,
    /// What runs for each `i`.
    pub body: Code<'a>,
}

impl<'a> Loop<'a> {
    pub fn of(code: Code<'a>) -> Option<Self> {
        let (pattern, over, body) = match *code.kind() {
            Kind::For {
                pattern,
                over,
                body,
                ..
            } => (code.at(pattern), code.at(over), code.at(body)),
            Kind::MethodCall { receiver, .. } if gives_each(code.name()) => {
                let &[closure] = &code.args()[..] else {
                    return None;
                };
                let input = *closure.params().first()?;
                (input.pattern(), code.at(receiver), closure.body()?)
            }
            _ => return None,
        };
        if over.name() == "enumerate" && over.receiver().is_some_and(goes_through_data) {
            let index = only_first(pattern)?;
            let said = vec![index_in_data(over, index)];
            return Some(Loop { said, body });
        }
        let range = range_of(over)?;
        let is_all = matches!(
            pattern.unwrapped().kind(),
            Kind::Binding { inner: None, .. }
        );
        let uses = pattern.variable_uses();
        let number = uses.first().filter(|_| is_all);
        let asked = number.map(|&number| within(range, number, range, range));
        let asked = asked.into_iter().flatten();
        let mut said: Vec<Limited> = asked.flat_map(limits_of).collect();
        if let Some((Some(start), Some(end))) = range.range_ends() {
            said.extend(compared(range, start, end, !range.range_includes_end()));
        }
        Some(Loop { said, body })
    }
}

/// The first use of the `i` in `(i, row)`.
fn only_first(pattern: Code<'_>) -> Option<Code<'_>> {
    let Kind::Pattern { path: None, parts } = pattern.kind() else {
        return None;
    };
    let first = pattern.at(*parts.first()?);
    let is_plain = matches!(first.kind(), Kind::Binding { inner: None, .. });
    first.variable_uses().first().copied().filter(|_| is_plain)
}

/// Whether an iterator goes through something that is in memory already, as `rows.iter().rev()`
/// does. So it cannot give more than there is.
pub(super) fn goes_through_data(iterator: Code) -> bool {
    /// So that strange code does not take forever.
    const MAX_STEPS: usize = 20;

    let is_same = |code: &Code| {
        matches!(
            code.name(),
            "by_ref"
                | "cloned"
                | "copied"
                | "enumerate"
                | "filter"
                | "filter_map"
                | "inspect"
                | "map"
                | "peekable"
                | "rev"
                | "skip"
                | "skip_while"
                | "step_by"
                | "take"
                | "take_while"
                | "zip"
        )
    };
    let mut calls = std::iter::successors(Some(iterator), |code| code.receiver());
    let first = calls.by_ref().take(MAX_STEPS).find(|code| !is_same(code));
    first.is_some_and(|code| {
        let starts = matches!(
            code.name(),
            "char_indices"
                | "chars"
                | "chunks"
                | "chunks_exact"
                | "drain"
                | "iter"
                | "iter_mut"
                | "keys"
                | "values"
                | "values_mut"
                | "windows"
        );
        // A file has these too, and can go on for a long time.
        let is_of_text = || matches!(code.name(), "bytes" | "lines") && is_text(code.receiver());
        let starts = (starts && code.receiver().is_some()) || is_of_text();
        starts && code.sure_targets().is_empty()
    })
}

fn is_text(code: Option<Code>) -> bool {
    let ty = code.and_then(Code::type_of);
    ty.is_some_and(|ty| matches!(ty.name.rsplit("::").next(), Some("String" | "str")))
}

/// Whether we know that a number is not larger than another one.
pub(super) fn is_at_most(number: Code, other: Code) -> bool {
    Value::of(number) == Value::of(other)
        || largest(number)
            .zip(smallest(other))
            .is_some_and(|(number, other)| number <= other)
}

/// The largest number that some code can stand for. `None` if nobody knows one of them.
pub(super) fn largest(code: Code) -> Option<u128> {
    numbers(code)?.into_iter().max()
}

/// The same for the smallest one.
pub(super) fn smallest(code: Code) -> Option<u128> {
    numbers(code)?.into_iter().min()
}

fn numbers(code: Code) -> Option<Vec<u128>> {
    code.possible_numbers().into_iter().collect()
}
