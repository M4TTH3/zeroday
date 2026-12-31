//! Functions that check a number for somebody else, such as `check(count)?`.

use std::cell::Cell;
use std::collections::HashMap;

use zeroday_ast::{Gives, Kind, gives};

use super::far::{End, Far};
use super::lists::Length;
use super::names::{Field, Name};
use super::others::{Known, Missing, known_names};
use super::ranges::largest;
use super::values::{is_fixed, is_signed, is_value};
use crate::Code;
use crate::comparison::Harmful;

/// So that a function with thousands of conditions does not take forever, because each question
/// about one goes through what is above it. Real functions have a few hundred. What comes after
/// that limits nothing.
const MAX_QUESTIONS: usize = 2000;

/// A number that is not larger than something else, or not smaller.
#[derive(Clone, Debug)]
pub(super) struct Limited<'a> {
    pub number: Code<'a>,
    /// What comes after `number`. For `header.check()?`, that can be `.count`.
    pub field: Field<'a>,
    /// If the number says how long something is, this is how many parts of `field` have to go
    /// for that. In `name.len()`, it is the last one.
    pub parts_of_length: usize,
    /// What it was compared with. `None` if a maximum is how much data there is, or if somebody
    /// asked for a zero without writing one.
    pub by: Option<Code<'a>>,
    /// The list that has at least as many items, if `by` cannot say that. It is in another
    /// function for `check(i, names)?`, and there is none in `for (i, name) in
    /// names.iter().enumerate()`.
    pub by_length: Option<Length<'a>>,
    pub end: End,
    /// What makes sure of it, such as `count > MAX` or `check(count)`.
    pub check: Code<'a>,
    /// Whether nothing else decides how large it can be.
    pub is_sure: bool,
    /// Whether it has a sign, as far as we know. Only a maximum says so.
    pub is_signed: bool,
    /// Whether we know that it is not less than zero, without any other check.
    pub is_positive: bool,
    /// Whether `by` was another value before that, as in `let size = count.min(left); left = 0;`.
    pub is_by_changed: bool,
    /// Whether it is about the `size` in `let size = count.min(left);`. What that comes from is
    /// known already.
    pub is_copy: bool,
    /// The last code that ran before this was so. After a change below that, nobody knows.
    pub since: Code<'a>,
    /// The same for `by`. For the `size` in `let size = count.min(left);`, that is all of
    /// `count.min(left)`.
    pub by_since: Code<'a>,
    /// Nothing in here may change the number. That is the comparison itself, since nobody knows
    /// which number it saw otherwise.
    pub untouched: Option<Code<'a>>,
    /// Whether the check also went well without a number.
    pub missing: Missing<'a>,
}

/// What a check says about a number, without what else it knows.
pub(super) fn limited<'a>(
    check: Code<'a>,
    number: Code<'a>,
    by: Option<Code<'a>>,
    end: End,
) -> Limited<'a> {
    Limited {
        number,
        field: Field::new(),
        parts_of_length: 0,
        by,
        by_length: None,
        end,
        check,
        is_sure: true,
        is_signed: end.is_most() && is_value(number) && is_signed(number),
        is_positive: false,
        is_by_changed: false,
        is_copy: false,
        since: check,
        by_since: check,
        untouched: Some(check),
        missing: Missing::Never,
    }
}

/// What a check says about both numbers if `low` is not larger than `high`. With `is_less`, they
/// are not the same either.
pub(super) fn compared<'a>(
    check: Code<'a>,
    low: Code<'a>,
    high: Code<'a>,
    is_less: bool,
) -> [Limited<'a>; 2] {
    let [most, least] = match is_less {
        true => [Far::LESS, Far::MORE],
        false => [Far::SAME; 2],
    };
    [
        limited(check, low, Some(high), End::Most(most.of(largest(high)))),
        limited(check, high, Some(low), End::Least(least.at_least(low))),
    ]
}

/// A number that is not zero. `zero` is where somebody wrote that.
pub(super) fn not_zero<'a>(
    check: Code<'a>,
    number: Code<'a>,
    zero: Option<Code<'a>>,
) -> Limited<'a> {
    limited(check, number, zero, End::NotZero)
}

/// The `count` in `&data[..count]`, which stops the program if there is less data.
pub(super) fn in_data<'a>(check: Code<'a>, count: Code<'a>) -> Limited<'a> {
    limited(check, count, None, End::Most(Far::SAME))
}

/// The `i` in `for (i, row) in rows.iter().enumerate()`, which is less than how many there are.
pub(super) fn index_in_data<'a>(check: Code<'a>, index: Code<'a>) -> Limited<'a> {
    Limited {
        by_length: Length::behind(check),
        ..limited(check, index, None, End::Most(Far::LESS))
    }
}

/// What a check says about the length of a text or list.
pub(super) fn length<'a>(
    check: Code<'a>,
    of: Code<'a>,
    by: Option<Code<'a>>,
    end: End,
) -> Limited<'a> {
    Limited {
        field: vec![".len()"],
        parts_of_length: 1,
        ..limited(check, of, by, end)
    }
}

/// What some code says about the number that it gives, as `count.min(MAX)` does.
pub(super) fn given<'a>(code: Code<'a>, by: Code<'a>, end: End) -> Limited<'a> {
    limited(code, code, Some(by), end)
}

/// The same for the length of the text or list that it gives, as for `text[..100]`.
pub(super) fn given_length<'a>(code: Code<'a>, by: Code<'a>, end: End) -> Limited<'a> {
    length(code, code, Some(by), end)
}

impl<'a> Limited<'a> {
    /// All lists that have at least as many items as what the number was compared with.
    pub fn lengths(&self) -> Vec<Length<'a>> {
        match (&self.by_length, self.by) {
            (Some(length), _) => vec![length.clone()],
            (None, Some(by)) => Length::at_least(by, self.by_since),
            (None, None) => Vec::new(),
        }
    }

    /// All numbers that we know something about because of this.
    pub fn names(&self) -> Vec<Known<'a>> {
        let mut names = match &self.field[..] {
            [] if !self.is_copy => known_names(self.number, self.end, self.missing),
            field => vec![Known {
                name: self.name(),
                cast_to: None,
                end: match field.is_empty() {
                    true => self.end.of(self.number),
                    false => self.end,
                },
                is_sure: true,
                is_signed: self.is_signed,
                is_positive: self.is_positive,
                since: None,
                parts_of_length: self.parts_of_length,
                can_be_missing: self.missing != Missing::Never,
            }],
        };
        names.retain(|known| known.since.is_some() || self.missing.has(&known.name));
        let own = self.name();
        for known in &mut names {
            known.is_sure &= self.is_sure;
            // A function that checks a number can know more about it.
            if known.name == own && known.cast_to.is_none() {
                known.is_signed |= self.is_signed;
                known.is_positive |= self.is_positive;
            }
        }
        names
    }

    /// Whether the check does not change the number itself, if these are all of its changes.
    pub fn is_untouched(&self, changes: &Harmful) -> bool {
        !self.untouched.is_some_and(|code| changes.is_inside(code))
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
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Promise<'a> {
    pub outcome: Outcome,
    pub input: Code<'a>,
    /// What comes after the input in the name of the number, such as `.count`.
    pub field: Field<'a>,
    /// See [`Limited::parts_of_length`].
    pub parts_of_length: usize,
    pub by: By<'a>,
    pub end: End,
    /// The check in the function.
    pub check: Code<'a>,
    pub is_sure: bool,
    pub is_signed: bool,
    /// Whether the function makes sure that it is not less than zero.
    pub is_positive: bool,
    /// See [`Known::can_be_missing`].
    pub can_be_missing: bool,
}

impl Promise<'_> {
    /// Whether the same check says this about the same number.
    pub fn is_same(&self, other: &Self) -> bool {
        let parts = |one: &Self| (one.input, one.check, one.end);
        parts(self) == parts(other) && self.field == other.field && self.by == other.by
    }
}

/// What a number in a function was compared with.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum By<'a> {
    /// See [`Limited::by`].
    Nothing,
    /// Another input, as in `check(count, MAX)`.
    Input(Code<'a>),
    /// How long a list in an input is, as in `check(index, names)`. The field is what comes after
    /// the input, with the `.len()`.
    Length {
        by: Code<'a>,
        input: Code<'a>,
        field: Field<'a>,
        /// See [`Length::is_more`].
        is_more: bool,
    },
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
        let call = match outcome {
            Outcome::Any => code,
            Outcome::Good => with_same_answer(code),
            Outcome::False | Outcome::True => with_answer_inside(code),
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
        let all = promises.filter_map(|promise| {
            let (by, end) = match promise.by {
                By::Nothing => (None, promise.end),
                By::Input(input) => {
                    let by = given(input)?;
                    (Some(by), promise.end.with(by))
                }
                By::Length { by, .. } | By::Code(by) => (Some(by), promise.end),
            };
            let by_length = match promise.by {
                By::Length {
                    input,
                    ref field,
                    is_more,
                    ..
                } => Length::of(given(input)?, field, call).map(|one| Length { is_more, ..one }),
                _ => None,
            };
            // Nobody knows what the `self.limit` of the other function is here.
            let is_far_away = match promise.by {
                By::Length { .. } => by_length.is_none(),
                By::Code(code) => !is_fixed(code),
                By::Nothing | By::Input(_) => false,
            };
            Some(Limited {
                field: promise.field.clone(),
                parts_of_length: promise.parts_of_length,
                is_sure: promise.is_sure,
                is_signed: promise.is_signed,
                is_positive: promise.is_positive,
                is_by_changed: is_far_away,
                by_length,
                // A function that changes the number after its own check promises nothing.
                untouched: None,
                missing: match promise.can_be_missing {
                    true => Missing::Number,
                    false => Missing::Never,
                },
                ..limited(call, given(promise.input)?, by, end)
            })
        });
        all.collect()
    }
}

/// The `is_small(x)` in `is_small(x).await?`, for a function that gives a `Result<bool, Error>`.
fn with_answer_inside(mut code: Code) -> Code {
    loop {
        code = match *code.kind() {
            Kind::Await { value } | Kind::OrReturn { value } => code.at(value),
            Kind::MethodCall { receiver, .. } if code.gives() == Some(Gives::Inside) => {
                code.at(receiver)
            }
            _ => return code,
        }
    }
}

/// The `check(x)` in `check(x).await.map_err(Error::Size)`, which is only `Ok` if that one is. It
/// can also be in a variable.
fn with_same_answer(mut code: Code) -> Code {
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
            Kind::Path { .. } => match code.only_value() {
                Some(value) => value,
                None => return code,
            },
            _ => return code,
        }
    }
}
