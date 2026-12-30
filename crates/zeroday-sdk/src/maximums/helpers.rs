//! Functions that check a number for somebody else, such as `check(count)?`.

use std::cell::Cell;
use std::collections::HashMap;
use std::ops::Range;

use zeroday_ast::{Gives, Kind, gives};

use super::names::{Field, Name};
use super::smaller::smaller_names;
use super::values::{is_signed, is_value};
use crate::Code;

/// So that a function with thousands of conditions does not take forever, because each question
/// about one goes through what is above it. Real functions have a few hundred. What comes after
/// that limits nothing.
const MAX_QUESTIONS: usize = 2000;

/// A number that is not larger than something else.
#[derive(Clone, Debug)]
pub(super) struct Limited<'a> {
    pub number: Code<'a>,
    /// What comes after `number`. For `header.check()?`, that can be `.count`.
    pub field: Field<'a>,
    /// What it is not larger than. `None` if that is how much data there is.
    pub by: Option<Code<'a>>,
    /// What makes sure of it, such as `count > MAX` or `check(count)`.
    pub check: Code<'a>,
    /// Whether nothing else decides how large it can be.
    pub is_sure: bool,
    /// Whether it has a sign, as far as we know.
    pub is_signed: bool,
    /// What runs between the comparison and what it decides, as the `count = 9` does in
    /// `if count <= MAX && { count = 9; true }`. After a change in there, nothing is limited.
    pub between: Range<usize>,
}

/// A `number` that a check compares with something.
pub(super) fn compared<'a>(check: Code<'a>, number: Code<'a>, by: Option<Code<'a>>) -> Limited<'a> {
    Limited {
        number,
        field: Field::new(),
        by,
        check,
        is_sure: true,
        is_signed: is_value(number) && is_signed(number),
        between: 0..0,
    }
}

impl<'a> Limited<'a> {
    /// The names of all numbers that this limits, and whether nothing else decides how large
    /// they can be.
    pub fn names(&self) -> HashMap<Name<'a>, bool> {
        let mut names = match &self.field[..] {
            [] => smaller_names(self.number, self.by),
            field => HashMap::from([(
                Name::of(self.number.without_casts()).with_field(field),
                true,
            )]),
        };
        names
            .values_mut()
            .for_each(|is_sure| *is_sure &= self.is_sure);
        names
    }

    /// The `count` in `0 < count`. That is as if `count` limits the zero.
    pub fn not_negative(&self) -> Option<Name<'a>> {
        let by = self.by.filter(|_| self.number.is_known_number())?;
        is_value(by).then(|| Name::of(by))
    }

    /// The name of the number itself.
    pub fn name(&self) -> Name<'a> {
        match &self.field[..] {
            [] => Name::of(self.number),
            field => Name::of(self.number.without_casts()).with_field(field),
        }
    }
}

/// How a call has to end, so that a number is fine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    /// Anything, as long as it does not panic.
    Any,
    /// `Ok` or `Some`
    Good,
    True,
    False,
}

/// What the outcome of a call says about one of its inputs.
#[derive(Clone, Debug)]
pub(super) struct Promise<'a> {
    pub outcome: Outcome,
    pub input: Code<'a>,
    /// What comes after the input in the name of the number, such as `.count`.
    pub field: Field<'a>,
    pub by: By<'a>,
    /// The check in the function.
    pub check: Code<'a>,
    pub is_sure: bool,
    pub is_signed: bool,
}

impl Promise<'_> {
    /// Whether the same check says this about the same number.
    pub fn is_same(&self, other: &Self) -> bool {
        let parts = |one: &Self| (one.input.place, one.check.place);
        parts(self) == parts(other) && self.field == other.field
    }
}

/// What a number in a function is not larger than.
#[derive(Clone, Debug)]
pub(super) enum By<'a> {
    Data,
    /// Another input, as in `check(count, MAX)`.
    Input(Code<'a>),
    Code(Code<'a>),
}

/// All functions that check a number for somebody else.
#[derive(Default)]
pub(super) struct CheckHelpers<'a> {
    promises: HashMap<Code<'a>, Vec<Promise<'a>>>,
    /// The calls that go to one of them, and to nothing else.
    calls: HashMap<Code<'a>, Code<'a>>,
    /// How many questions there were about the function that we look at.
    questions: Cell<usize>,
}

impl<'a> CheckHelpers<'a> {
    pub fn add(&mut self, function: Code<'a>, promises: Vec<Promise<'a>>, calls: &[Code<'a>]) {
        self.promises.insert(function, promises);
        self.calls
            .extend(calls.iter().map(|&call| (call, function)));
    }

    /// Has to be called before the questions about the next function.
    pub fn start_function(&self) {
        self.questions.set(0);
    }

    /// Whether there can be one more question about the parts of a condition.
    pub fn can_ask(&self) -> bool {
        self.questions.update(|count| count + 1);
        self.questions.get() <= MAX_QUESTIONS
    }

    pub fn has(&self, function: Code<'a>) -> bool {
        self.promises.contains_key(&function)
    }

    /// The numbers that are limited after some code had this outcome.
    pub fn limited_after(&self, code: Code<'a>, outcome: Outcome) -> Vec<Limited<'a>> {
        let end = code.range().end;
        let (call, since) = match outcome {
            Outcome::Any => (code, None),
            Outcome::Good => with_same_answer(code),
            Outcome::False | Outcome::True => (with_answer_inside(code), None),
        };
        // An `async fn` does nothing until somebody waits for it, as in `spawn(check(count));`.
        let is_awaited = || {
            let parent = call.parent();
            parent.is_some_and(|parent| matches!(parent.kind(), Kind::Await { .. }))
        };
        let function = self.calls.get(&call);
        let function = function.filter(|function| !function.is_async() || is_awaited());
        let promises = function.and_then(|function| self.promises.get(function));
        let inputs = match (function, promises) {
            (Some(&function), Some(_)) => call.args_for(function),
            _ => Vec::new(),
        };
        // What the call gives to an input. A call such as `Header::check(&header)` has it too.
        let given = |input| {
            let pair = inputs.iter().find(|(one, _)| *one == input);
            pair.map(|&(_, given)| given)
        };
        let promises = promises.into_iter().flatten();
        let promises = promises.filter(|promise| promise.outcome == outcome);
        let limited = promises.filter_map(|promise| {
            let by = match promise.by {
                By::Data => None,
                By::Input(input) => Some(given(input)?),
                By::Code(code) => Some(code),
            };
            Some(Limited {
                number: given(promise.input)?,
                field: promise.field.clone(),
                by,
                check: call,
                is_sure: promise.is_sure,
                is_signed: promise.is_signed,
                between: since.unwrap_or(end)..end,
            })
        });
        limited.collect()
    }
}

/// The `is_small(x)` in `is_small(x).await?`, for a function that gives a `Result<bool, Error>`.
fn with_answer_inside(mut code: Code) -> Code {
    loop {
        code = match *code.kind() {
            Kind::Await { value } | Kind::OrReturn { value } => code.at(value),
            Kind::MethodCall { receiver, .. } if gives(code.name()) == Some(Gives::Inside) => {
                code.at(receiver)
            }
            _ => return code,
        }
    }
}

/// The `check(x)` in `check(x).await.map_err(Error::Size)`, which is only `Ok` if that one is. It
/// can also be in a variable, and then this says where that was made.
fn with_same_answer(mut code: Code) -> (Code, Option<usize>) {
    let mut since = None;
    let is_same = |method: &str| {
        // After an `unwrap` it is about what was in there.
        let is_same = matches!(gives(method), Some(Gives::OtherError | Gives::Itself));
        is_same || matches!(method, "and_then" | "map")
    };
    loop {
        code = match *code.kind() {
            Kind::Await { value } => code.at(value),
            Kind::MethodCall { receiver, .. }
                if is_same(code.name()) && code.sure_targets().is_empty() =>
            {
                code.at(receiver)
            }
            Kind::Path { .. } => {
                let Some(value) = code.only_value() else {
                    return (code, since);
                };
                since = Some(value.range().end);
                value
            }
            _ => return (code, since),
        }
    }
}
