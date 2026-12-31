//! Compares numbers that are written in the code, and knows what ranges say.

use zeroday_ast::{Kind, Literal};

use super::helpers::{Limited, compared, not_zero};
use super::values::is_unsigned;
use crate::Code;

/// Methods that only leave out or turn around what a range gives.
const SAME_ITEMS: &[&str] = &[
    "by_ref",
    "filter",
    "inspect",
    "into_iter",
    "into_par_iter",
    "peekable",
    "rev",
    "skip",
    "skip_while",
    "step_by",
    "take",
    "take_while",
];

/// Methods that give each item to a closure.
const EACH: &[&str] = &[
    "all",
    "any",
    "filter",
    "filter_map",
    "find",
    "find_map",
    "flat_map",
    "for_each",
    "inspect",
    "map",
    "map_while",
    "position",
    "skip_while",
    "take_while",
    "try_for_each",
];

/// The smallest and the largest number that fits to a pattern or a range. `None` for an end that
/// nobody knows.
#[derive(Clone, Copy)]
struct Ends<'a> {
    min: Option<Code<'a>>,
    max: Option<Code<'a>>,
    /// Whether `max` itself fits.
    with_max: bool,
}

impl<'a> Ends<'a> {
    fn of(code: Code<'a>) -> Option<Self> {
        if let Kind::Literal(Literal::Number) = code.kind() {
            return Some(Ends {
                min: Some(code),
                max: Some(code),
                with_max: true,
            });
        }
        let (min, max) = code.range_ends()?;
        Some(Ends {
            min,
            max,
            with_max: code.range_includes_end(),
        })
    }

    /// What fits to one of both.
    fn or(self, other: Self) -> Self {
        let order = |a: Option<Code<'a>>, b: Option<Code<'a>>| in_order(a?, b?);
        let min = order(self.min, other.min).map(|[least, _]| least);
        let max = order(self.max, other.max).map(|[_, most]| most);
        let is_last = |one: Code| max.is_some_and(|max| is_at_most(max, one));
        let mut both = [self, other].into_iter();
        let with_max = both.any(|one| one.with_max && one.max.is_some_and(is_last));
        Ends { min, max, with_max }
    }

    /// What a number says that is in there.
    fn say(self, check: Code<'a>, number: Code<'a>) -> Vec<Limited<'a>> {
        let mut found = Vec::new();
        if let Some(min) = self.min {
            found.extend(compared(check, min, number, false));
        }
        if let Some(max) = self.max {
            found.extend(compared(check, number, max, !self.with_max));
        }
        found
    }

    /// The same for one that is not in there. After `0..=9`, that is more than 9, and after
    /// `100..` it is less than 100.
    fn say_not(self, check: Code<'a>, number: Code<'a>) -> Vec<Limited<'a>> {
        let is_zero = |code: Code| code.number() == Some(0);
        match (self.min, self.max) {
            (Some(min), Some(max)) if min == max && is_zero(min) => {
                vec![not_zero(check, number, Some(min))]
            }
            (Some(min), None) => compared(check, number, min, true).into(),
            (min, Some(max)) if min.is_none_or(|min| is_zero(min) && is_unsigned(number)) => {
                compared(check, max, number, self.with_max).into()
            }
            _ => Vec::new(),
        }
    }
}

/// What `1..=100`, `n @ 1..=100` or `0 | 5..=100` says about a value, if it fits or if it does
/// not.
pub(super) fn in_pattern<'a>(pattern: Code<'a>, on: Code<'a>, fits: bool) -> Vec<Limited<'a>> {
    let mut options = Vec::new();
    let mut todo = vec![pattern];
    while let Some(part) = todo.pop() {
        match part.kind() {
            Kind::Binding {
                inner: Some(inner), ..
            } => todo.push(part.at(*inner)),
            Kind::AnyOf { options } => todo.extend(options.iter().map(|&one| part.at(one))),
            _ => options.push(Ends::of(part)),
        }
    }
    if !fits {
        // It is none of them.
        let known = options.into_iter().flatten();
        return known.flat_map(|ends| ends.say_not(pattern, on)).collect();
    }
    let all: Option<Vec<Ends>> = options.into_iter().collect();
    let all = all.and_then(|all| all.into_iter().reduce(Ends::or));
    all.map_or(Vec::new(), |ends| ends.say(pattern, on))
}

/// The same for `(1..=100).contains(&count)`.
pub(super) fn in_range<'a>(
    check: Code<'a>,
    range: Code<'a>,
    number: Code<'a>,
    is_in: bool,
) -> Vec<Limited<'a>> {
    match Ends::of(range) {
        Some(ends) if is_in => ends.say(check, number),
        Some(ends) => ends.say_not(check, number),
        None => Vec::new(),
    }
}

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
            Kind::MethodCall { receiver, .. } if EACH.contains(&code.name()) => {
                let &[closure] = &code.args()[..] else {
                    return None;
                };
                let input = *closure.params().first()?;
                (input.pattern(), code.at(receiver), closure.body()?)
            }
            _ => return None,
        };
        let mut range = over;
        while let Kind::MethodCall { receiver, .. } = *range.kind() {
            let is_same = SAME_ITEMS.contains(&range.name());
            range = is_same.then(|| range.at(receiver))?;
        }
        range.range_ends()?;
        let ends = Ends::of(range)?;
        let is_new = |part: &Code| matches!(part.kind(), Kind::Binding { .. });
        // In `for (i, j) in ..` it is no range of numbers.
        let is_plain = pattern.inside().filter(is_new).take(2).count() == 1;
        let number = pattern.variable_uses().first().copied();
        let number = number.filter(|_| is_plain);
        let mut said = number.map_or(Vec::new(), |number| ends.say(range, number));
        let both = ends.min.zip(ends.max);
        let both = both.map(|(min, max)| compared(range, min, max, !ends.with_max));
        said.extend(both.into_iter().flatten());
        Some(Loop { said, body })
    }
}

/// Two numbers with the larger one at the end, if we know which one that is.
fn in_order<'a>(a: Code<'a>, b: Code<'a>) -> Option<[Code<'a>; 2]> {
    match (is_at_most(a, b), is_at_most(b, a)) {
        (true, _) => Some([a, b]),
        (_, true) => Some([b, a]),
        _ => None,
    }
}

/// Whether we know that a number is not larger than another one.
pub(super) fn is_at_most(number: Code, other: Code) -> bool {
    number.text() == other.text()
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
