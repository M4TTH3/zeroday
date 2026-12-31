//! Numbers that come out of an `if`, out of a function, or from everybody who calls one.
//!
//! In `let by = if count == 0 { 1 } else { count };`, each of the two is not zero, so `by` is not
//! zero either. It is the same for a function that gives a number back, and for an input of a
//! private function. Then all calls have to agree.

use std::collections::{BTreeSet, HashMap};

use zeroday_ast::Kind;

use super::bounds::Bound;
use super::changes::Changes;
use super::checked::Checked;
use super::checks::{Check, Region};
use super::far::{End, Far};
use super::helpers::{Limited, Outcome, limited};
use super::promises::{can_be, value};
use super::values::is_signed;
use crate::Code;
use crate::number::MAX_FUNCTIONS;

/// So that strange code does not take forever.
const MAX_WRAPPERS: usize = 9;

/// How small and how large a number can be. Something that nobody knows is `None`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Span {
    least: Option<u128>,
    most: Option<u128>,
    is_not_zero: bool,
    can_be_negative: bool,
}

impl Span {
    /// The numbers that are written in some code, if we know all of them.
    fn written(code: Code) -> Option<Self> {
        let numbers: Option<Vec<u128>> = code.possible_numbers().into_iter().collect();
        let numbers = numbers?;
        let least = numbers.iter().copied().min();
        Some(Span {
            least,
            most: numbers.into_iter().max(),
            is_not_zero: least > Some(0),
            can_be_negative: false,
        })
    }

    /// What a check says. `None` if that is no number.
    fn of(bound: &Bound) -> Option<Self> {
        let says = bound.says;
        let nothing = Span::default();
        match says.end {
            End::Most(far) => far.number.filter(|_| says.is_sure).map(|most| Span {
                most: Some(most),
                can_be_negative: says.can_be_negative,
                ..nothing
            }),
            End::Least(far) => far.number.map(|least| Span {
                least: Some(least),
                is_not_zero: least > 0,
                ..nothing
            }),
            End::NotZero => Some(Span {
                is_not_zero: true,
                ..nothing
            }),
        }
    }

    /// If both are so for one number.
    fn and(self, other: Self) -> Self {
        let most = [self, other].into_iter().filter(|one| one.most.is_some());
        Span {
            least: self.least.max(other.least),
            can_be_negative: most.clone().all(|one| one.can_be_negative)
                && most.clone().count() > 0,
            most: most.filter_map(|one| one.most).min(),
            is_not_zero: self.is_not_zero || other.is_not_zero,
        }
    }

    /// If only one of them is so, and nobody knows which.
    fn or(self, other: Self) -> Self {
        let both = |one: Option<u128>, other: Option<u128>| one.zip(other);
        Span {
            least: both(self.least, other.least).map(|(one, other)| one.min(other)),
            most: both(self.most, other.most).map(|(one, other)| one.max(other)),
            is_not_zero: self.is_not_zero && other.is_not_zero,
            can_be_negative: self.can_be_negative || other.can_be_negative,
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
            is_signed: end.is_most() && self.can_be_negative,
            is_positive: !self.can_be_negative,
            ..limited(code, code, None, end)
        });
        all.collect()
    }
}

/// What we know so far about the numbers of the whole project.
#[derive(Default)]
pub(super) struct Spans<'a> {
    known: HashMap<Code<'a>, Span>,
    /// What each function gives back.
    results: HashMap<Code<'a>, Span>,
    /// The calls of these in each function.
    calls: HashMap<Code<'a>, HashMap<Code<'a>, Span>>,
}

impl<'a> Spans<'a> {
    pub fn add(&mut self, bound: &Bound<'a>) {
        let Some(span) = Span::of(bound) else {
            return;
        };
        for &code in &bound.uses {
            let known = self.known.entry(code);
            let known = known.and_modify(|known| *known = known.and(span));
            known.or_insert(span);
        }
    }

    fn of(&self, code: Code<'a>) -> Option<Span> {
        let inside = std::iter::successors(Some(code), |code| code.unwrapped_once());
        let mut inside = inside.take(MAX_WRAPPERS);
        let known = inside.find_map(|code| self.known.get(&code)).copied();
        known.or_else(|| Span::written(code))
    }

    /// The code in a function where we have to look again. That is each `if` and `match` that gives
    /// a value, and each call that gives a number that we know. The inner ones come first.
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
    pub fn of_source(&self, function: Code<'a>, code: Code<'a>) -> Option<Span> {
        let calls = self.calls.get(&function);
        let given = calls.and_then(|calls| calls.get(&code)).copied();
        given.or_else(|| {
            let values = code.branches()?.into_iter();
            // It takes time to find out whether something like `fail()` never comes back.
            let spans = values.filter_map(|value| match self.of(value) {
                None if value.always_leaves() => None,
                span => Some(span),
            });
            Span::of_each(spans)
        })
    }

    fn of_each(&self, codes: Vec<Code<'a>>) -> Option<Span> {
        Span::of_each(codes.into_iter().map(|code| self.of(code)))
    }

    /// What a function gives back if it goes well.
    fn given_back(&self, function: Code<'a>) -> Option<Span> {
        function.result()?;
        let is_known = |code| self.of(without_ok(code)).is_some();
        // To find all ends takes longer.
        let last = function.body()?.branches()?;
        if !last.into_iter().any(is_known) {
            return None;
        }
        let exits = function.exits_without(|_| false).into_iter();
        let good = exits.filter(|exit| can_be(*exit, Outcome::Good));
        let values = good.map(|exit| value(exit, Outcome::True));
        self.of_each(values.collect())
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
    known: Option<Span>,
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
    fn checks(&self, function: Code<'a>, span: Span) -> Vec<Check<'a>> {
        let Some(body) = function.body() else {
            return Vec::new();
        };
        let limits = span.limits(self.variable).into_iter();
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
    let mut spans = Spans::default();
    let mut found: Vec<Vec<Bound>> = checked.iter().map(|_| Vec::new()).collect();
    let mut todo: BTreeSet<usize> = (0..checked.len()).collect();
    for depth in 0..=MAX_FUNCTIONS {
        for &number in &todo {
            found[number] = checked[number].bounds(changes, &mut spans);
        }
        if depth == MAX_FUNCTIONS {
            break;
        }
        let mut next = BTreeSet::new();
        for function in todo.iter().map(|&number| checked[number].function) {
            let Some(span) = spans.given_back(function) else {
                continue;
            };
            if spans.results.insert(function, span) == Some(span) {
                continue;
            }
            let mut calls = function.sure_callers();
            // With one function for each system, it can be the other one.
            calls.retain(|call| call.sure_targets() == [function]);
            for call in calls {
                let caller = call.function();
                let number = caller.and_then(|caller| Some((caller, *numbers.get(&caller)?)));
                if let Some((caller, number)) = number {
                    spans.calls.entry(caller).or_default().insert(call, span);
                    next.insert(number);
                }
            }
        }
        for input in &mut inputs {
            let span = spans.of_each(input.given.clone());
            if span.is_none() || span == input.known {
                continue;
            }
            input.known = span;
            next.insert(input.number);
        }
        for &number in &next {
            checked[number].from_callers.clear();
        }
        for input in &inputs {
            let function = &mut checked[input.number];
            if let Some(span) = input.known.filter(|_| next.contains(&input.number)) {
                let checks = input.checks(function.function, span);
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
