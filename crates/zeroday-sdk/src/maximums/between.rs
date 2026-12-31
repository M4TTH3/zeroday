//! Numbers that come out of an `if`, out of a function, or from everybody who calls one.
//!
//! In `let by = if count == 0 { 1 } else { count };`, each of the two is not zero, so `by` is not
//! zero either. `count.unwrap_or(1)` is an `if` too. It is the same for a function that gives a
//! number back, and for an input of a private function. Then all calls have to agree.

use std::collections::{BTreeSet, HashMap};

use zeroday_ast::Kind;

use super::bounds::Bound;
use super::changes::Changes;
use super::checked::Checked;
use super::checks::{Check, Region};
use super::far::{End, Far};
use super::given::sides_of;
use super::helpers::{Limited, Outcome, limited};
use super::promises::{can_be, value};
use super::values::is_signed;
use crate::Code;
use crate::number::MAX_FUNCTIONS;

/// So that strange code does not take forever.
const MAX_WRAPPERS: usize = 9;

/// How small and how large a number can be. Something that nobody knows is `None`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Between {
    least: Option<u128>,
    most: Option<u128>,
    is_not_zero: bool,
    below_zero: BelowZero,
}

/// Whether a number can be less than zero. `-1 as usize` is huge, so a maximum is not enough.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
enum BelowZero {
    Never,
    /// Nobody wrote its type down.
    #[default]
    Unknown,
    /// Its type has a sign, and nobody looked at that.
    Possible,
}

impl BelowZero {
    /// If both are so for one number.
    fn and(self, other: Self) -> Self {
        match self.min(other) {
            BelowZero::Never => BelowZero::Never,
            _ => self.max(other),
        }
    }
}

impl Between {
    /// The numbers that are written in some code, if we know all of them.
    fn written(code: Code) -> Option<Self> {
        let numbers: Option<Vec<u128>> = code.possible_numbers().into_iter().collect();
        let numbers = numbers?;
        let least = numbers.iter().copied().min();
        Some(Between {
            least,
            most: numbers.into_iter().max(),
            is_not_zero: least > Some(0),
            below_zero: BelowZero::Never,
        })
    }

    /// What a check says. `None` if that is no number.
    fn of(bound: &Bound) -> Option<Self> {
        let says = bound.says;
        let nothing = Between::default();
        match says.end {
            End::Most(far) => far.number.filter(|_| says.is_sure).map(|most| Between {
                most: Some(most),
                below_zero: match says.can_be_negative {
                    true => BelowZero::Possible,
                    false => BelowZero::Unknown,
                },
                ..nothing
            }),
            End::Least(far) => far.number.map(|least| Between {
                least: Some(least),
                is_not_zero: least > 0,
                below_zero: BelowZero::Never,
                ..nothing
            }),
            End::NotZero => Some(Between {
                is_not_zero: true,
                ..nothing
            }),
        }
    }

    /// If both are so for one number.
    fn and(self, other: Self) -> Self {
        let most = [self, other].into_iter();
        Between {
            least: self.least.max(other.least),
            most: most.filter_map(|one| one.most).min(),
            below_zero: self.below_zero.and(other.below_zero),
            is_not_zero: self.is_not_zero || other.is_not_zero,
        }
    }

    /// If only one of them is so, and nobody knows which.
    fn or(self, other: Self) -> Self {
        let both = |one: Option<u128>, other: Option<u128>| one.zip(other);
        Between {
            least: both(self.least, other.least).map(|(one, other)| one.min(other)),
            most: both(self.most, other.most).map(|(one, other)| one.max(other)),
            is_not_zero: self.is_not_zero && other.is_not_zero,
            below_zero: self.below_zero.max(other.below_zero),
        }
    }

    /// The larger one of both numbers. `given.rs` knows its minimum.
    fn larger(self, other: Self) -> Self {
        Between {
            most: self.or(other).most,
            below_zero: self.below_zero.and(other.below_zero),
            ..Between::default()
        }
    }

    /// What is so for each of them. `None` if that is nothing.
    fn of_each(all: impl IntoIterator<Item = Option<Self>>) -> Option<Self> {
        let mut all = all.into_iter();
        let mut found = all.next()??;
        for one in all {
            found = found.or(one?);
            if !found.says_something() {
                return None;
            }
        }
        found.says_something().then_some(found)
    }

    fn says_something(self) -> bool {
        self.least.is_some() || self.most.is_some() || self.is_not_zero
    }

    /// The same as limits of some code.
    pub fn limits<'a>(self, code: Code<'a>) -> Vec<Limited<'a>> {
        // Each number without a sign is at least zero.
        let least = self.least.filter(|&least| least > 0 || is_signed(code));
        let least = least.map(|least| End::Least(Far::only(least)));
        let not_zero = (self.is_not_zero && self.least.is_none()).then_some(End::NotZero);
        let most = self.most.map(|most| End::Most(Far::only(most)));
        let ends = [least, not_zero, most].into_iter().flatten();
        let all = ends.map(|end| Limited {
            is_signed: end.is_most() && (self.below_zero == BelowZero::Possible || is_signed(code)),
            is_positive: self.below_zero == BelowZero::Never,
            ..limited(code, code, None, end)
        });
        all.collect()
    }
}

/// What we know so far about the numbers of the whole project.
#[derive(Default)]
pub(super) struct KnownNumbers<'a> {
    known: HashMap<Code<'a>, Between>,
    /// What each function gives back.
    results: HashMap<Code<'a>, Between>,
    /// The calls of these in each function.
    calls: HashMap<Code<'a>, HashMap<Code<'a>, Between>>,
}

impl<'a> KnownNumbers<'a> {
    pub fn add(&mut self, bound: &Bound<'a>) {
        let Some(between) = Between::of(bound) else {
            return;
        };
        for &code in &bound.uses {
            let known = self.known.entry(code);
            let known = known.and_modify(|known| *known = known.and(between));
            known.or_insert(between);
        }
        for code in &bound.not_negative {
            if let Some(known) = self.known.get_mut(code) {
                known.below_zero = BelowZero::Never;
            }
        }
    }

    fn of(&self, code: Code<'a>) -> Option<Between> {
        self.checked(code).or_else(|| Between::written(code))
    }

    /// The same without numbers that are written in the code. This one takes no time.
    fn checked(&self, code: Code<'a>) -> Option<Between> {
        let inside = std::iter::successors(Some(code), |code| code.unwrapped_once());
        let mut inside = inside.take(MAX_WRAPPERS);
        inside.find_map(|code| self.known.get(&code)).copied()
    }

    /// The code in a function where we have to look again. That is everything that [`is_choice`]
    /// knows, and each call that gives a number that we know. The inner ones come first.
    pub fn sources(&self, checked: &Checked<'a>) -> Vec<Code<'a>> {
        let calls = self.calls.get(&checked.function).into_iter().flatten();
        let calls = calls.map(|(&call, _)| call);
        let mut all: Vec<Code> = checked.choices.iter().copied().chain(calls).collect();
        all.sort_by_key(|code| code.end_in_text());
        all
    }

    /// Whether one of these gives something, if the function has no check of its own. To look at
    /// everything that changes in it takes longer.
    pub fn has_sources(&self, checked: &Checked<'a>) -> bool {
        let mut sources = self.sources(checked).into_iter();
        sources.any(|code| self.of_source(checked.function, code).is_some())
    }

    /// What one of these gives.
    pub fn of_source(&self, function: Code<'a>, code: Code<'a>) -> Option<Between> {
        let calls = self.calls.get(&function);
        let given = calls.and_then(|calls| calls.get(&code)).copied();
        given.or_else(|| match code.kind() {
            Kind::Call { .. } | Kind::MethodCall { .. } => {
                let between = self.of_method(code)?;
                // One of the project can do anything.
                code.sure_targets().is_empty().then_some(between)
            }
            _ => self.of_branches(code.branches()?),
        })
    }

    /// What `check(count).unwrap_or(5)`, `limit.map_or(20, |limit| limit.min(100))` and the like
    /// give.
    fn of_method(&self, code: Code<'a>) -> Option<Between> {
        let args = code.args();
        // Most of these have nothing to do with a number that we know, so we ask that first.
        let is_checked = |code| self.checked(without_ok(code)).is_some();
        let receiver = || code.receiver().filter(|&code| is_checked(code));
        let gives_checked = |closure: &Code<'a>| {
            let mut last = closure.body().into_iter().flat_map(Code::last_values);
            last.any(is_checked)
        };
        let mut values = match (code.name(), &args[..]) {
            ("max", _) => {
                let &[one, other] = &sides_of(code)[..] else {
                    return None;
                };
                return Some(self.of(one)?.larger(self.of(other)?));
            }
            ("unwrap_or_default", []) => {
                let zero = Between {
                    least: Some(0),
                    most: Some(0),
                    is_not_zero: false,
                    below_zero: BelowZero::Never,
                };
                return Between::of_each([self.checked(receiver()?), Some(zero)]);
            }
            ("unwrap_or" | "unwrap_or_else", &[_]) => vec![receiver()?],
            ("and_then" | "map", &[_]) | ("map_or" | "map_or_else", &[_, _])
                if args.iter().any(gives_checked) =>
            {
                Vec::new()
            }
            _ => return None,
        };
        for &arg in &args {
            match arg.kind() {
                Kind::Closure { .. } => values.extend(good_ends(arg)),
                _ => values.push(arg),
            }
        }
        self.of_branches(values)
    }

    /// What is so for each of these, without the ones that never give anything.
    fn of_branches(&self, values: Vec<Code<'a>>) -> Option<Between> {
        // It takes time to find out whether something like `fail()` never comes back.
        let all = values.into_iter().filter_map(|value| match self.of(value) {
            None if value.always_leaves() => None,
            between => Some(between),
        });
        Between::of_each(all)
    }

    fn of_each(&self, codes: Vec<Code<'a>>) -> Option<Between> {
        Between::of_each(codes.into_iter().map(|code| self.of(code)))
    }

    /// What a function gives back if it goes well.
    fn given_back(&self, function: Code<'a>) -> Option<Between> {
        function.result()?;
        let is_known = |code| self.of(without_ok(code)).is_some();
        // To find all ends takes longer.
        let last = function.body()?.branches()?;
        if !last.into_iter().any(is_known) {
            return None;
        }
        self.of_each(good_ends(function))
    }
}

/// Everything that a function or a closure gives back if it goes well.
fn good_ends(function: Code<'_>) -> Vec<Code<'_>> {
    let exits = function.exits_without(|_| false).into_iter();
    let good = exits.filter(|exit| can_be(*exit, Outcome::Good));
    good.map(|exit| value(exit, Outcome::True)).collect()
}

/// Whether something gets the value of this `if` or `match`, or of a method that is like one. One
/// that is the last thing in another one, or in a function, belongs to that.
pub(super) fn is_choice(code: Code) -> bool {
    let is_part = |around: Code| {
        matches!(
            around.kind(),
            Kind::Arm { .. }
                | Kind::Block { .. }
                | Kind::Closure { .. }
                | Kind::Function { .. }
                | Kind::If { .. }
                | Kind::Match { .. }
        )
    };
    match code.kind() {
        Kind::If { .. } | Kind::Match { .. } => !code.parent().is_none_or(is_part),
        Kind::Call { .. } | Kind::MethodCall { .. } => matches!(
            code.name(),
            "and_then"
                | "map"
                | "map_or"
                | "map_or_else"
                | "max"
                | "unwrap_or"
                | "unwrap_or_default"
                | "unwrap_or_else"
        ),
        _ => false,
    }
}

/// The `x` in `Ok(x)`.
fn without_ok(code: Code<'_>) -> Code<'_> {
    match (code.name(), &code.args()[..]) {
        ("Ok" | "Some", &[inside]) => inside,
        _ => code,
    }
}

/// An input of a private function, and what each call gives to it.
struct Input<'a> {
    /// The first use of its variable.
    variable: Code<'a>,
    input: Code<'a>,
    /// Which function it is.
    number: usize,
    given: Vec<Code<'a>>,
    known: Option<Between>,
}

impl<'a> Input<'a> {
    fn all_of(function: Code<'a>, number: usize) -> impl Iterator<Item = Self> {
        function.params().into_iter().filter_map(move |input| {
            let pattern = input.pattern();
            let is_plain = matches!(pattern.kind(), Kind::Binding { inner: None, .. });
            let uses = pattern.variable_uses();
            let variable = uses.first().copied().filter(|_| is_plain)?;
            Some(Input {
                variable,
                input,
                number,
                given: input.each_given()?,
                known: None,
            })
        })
    }

    /// What the function can be sure of from its first line on.
    fn checks(&self, function: Code<'a>, between: Between) -> Vec<Check<'a>> {
        let Some(body) = function.body() else {
            return Vec::new();
        };
        let limits = between.limits(self.variable).into_iter();
        let limits = limits.map(|limited| Check {
            limited: Limited {
                check: self.input,
                since: function,
                by_since: function,
                untouched: None,
                is_copy: true,
                ..limited
            },
            region: Region::all_of(body),
        });
        limits.collect()
    }
}

/// Everything that we know about the numbers of all functions.
pub(super) fn all_bounds<'a>(
    mut checked: Vec<Checked<'a>>,
    changes: &Changes<'a>,
) -> Vec<Bound<'a>> {
    let functions = checked.iter().enumerate();
    let mut inputs: Vec<Input> = functions
        .clone()
        .flat_map(|(number, checked)| Input::all_of(checked.function, number))
        .collect();
    let numbers: HashMap<Code, usize> = functions
        .map(|(number, checked)| (checked.function, number))
        .collect();
    let mut known_numbers = KnownNumbers::default();
    let mut found: Vec<Vec<Bound>> = checked.iter().map(|_| Vec::new()).collect();
    let mut todo: BTreeSet<usize> = (0..checked.len()).collect();
    for depth in 0..=MAX_FUNCTIONS {
        for &number in &todo {
            found[number] = checked[number].bounds(changes, &mut known_numbers);
        }
        if depth == MAX_FUNCTIONS {
            break;
        }
        let mut next = BTreeSet::new();
        for function in todo.iter().map(|&number| checked[number].function) {
            let Some(between) = known_numbers.given_back(function) else {
                continue;
            };
            if known_numbers.results.insert(function, between) == Some(between) {
                continue;
            }
            let mut calls = function.sure_callers();
            // With one function for each system, it can be the other one.
            calls.retain(|call| call.sure_targets() == [function]);
            for call in calls {
                let caller = call.function();
                let number = caller.and_then(|caller| Some((caller, *numbers.get(&caller)?)));
                if let Some((caller, number)) = number {
                    known_numbers
                        .calls
                        .entry(caller)
                        .or_default()
                        .insert(call, between);
                    next.insert(number);
                }
            }
        }
        for input in &mut inputs {
            let between = known_numbers.of_each(input.given.clone());
            if between.is_none() || between == input.known {
                continue;
            }
            input.known = between;
            next.insert(input.number);
        }
        for &number in &next {
            checked[number].from_callers.clear();
        }
        for input in &inputs {
            let function = &mut checked[input.number];
            if let Some(between) = input.known.filter(|_| next.contains(&input.number)) {
                let checks = input.checks(function.function, between);
                function.from_callers.extend(checks);
            }
        }
        todo = next;
        if todo.is_empty() {
            break;
        }
    }
    found.into_iter().flatten().collect()
}
