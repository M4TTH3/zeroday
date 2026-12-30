//! Functions that check a number for somebody else, such as `check(count)?`.

use std::collections::HashMap;

use zeroday_ast::{Gives, Kind, gives};

use super::names::Name;
use super::smaller::smaller_names;
use super::values::is_value;
use crate::Code;

/// A number that is not larger than something else.
#[derive(Clone, Debug)]
pub(super) struct Limited<'a> {
    pub number: Code<'a>,
    /// What comes after `number`. For `header.check()?`, that can be `.count`.
    pub field: String,
    /// What it is not larger than. `None` if that is how much data there is.
    pub by: Option<Code<'a>>,
    /// What makes sure of it, such as `count > MAX` or `check(count)`.
    pub check: Code<'a>,
    /// Whether nothing else decides how large it can be.
    pub is_sure: bool,
    /// Whether it has a sign, as far as we know.
    pub is_signed: bool,
    /// Where the number was compared, if that was in `let is_small = count <= MAX;`. It can be
    /// another one before somebody asks for `is_small`.
    pub since: Option<usize>,
}

impl<'a> Limited<'a> {
    /// The names of all numbers that this limits, and whether nothing else decides how large
    /// they can be.
    pub fn names(&self) -> HashMap<Name<'a>, bool> {
        let mut names = match &*self.field {
            "" => smaller_names(self.number),
            field => HashMap::from([(Name::of(plain(self.number)).with_field(field), true)]),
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
        match &*self.field {
            "" => Name::of(self.number),
            field => Name::of(plain(self.number)).with_field(field),
        }
    }
}

/// What a function has to answer, so that a number is fine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Answer {
    /// Anything, as long as it does not panic.
    Any,
    /// `Ok` or `Some`
    Good,
    True,
    False,
}

/// What an answer of a function says about one of its inputs.
#[derive(Clone, Debug)]
pub(super) struct Promise<'a> {
    pub answer: Answer,
    /// The number of the input.
    pub input: usize,
    /// What comes after the input in the name of the number, such as `.count`.
    pub field: String,
    pub by: By<'a>,
    /// The check in the function.
    pub check: Code<'a>,
    pub is_sure: bool,
    pub is_signed: bool,
}

impl Promise<'_> {
    /// Whether the same check says this about the same number.
    pub fn is_same(&self, other: &Self) -> bool {
        let parts = |one: &Self| (one.input, one.check.place);
        parts(self) == parts(other) && self.field == other.field
    }
}

/// What a number in a function is not larger than.
#[derive(Clone, Debug)]
pub(super) enum By<'a> {
    Data,
    /// Another input, as in `check(count, MAX)`.
    Input(usize),
    Code(Code<'a>),
}

/// All functions that check a number for somebody else.
#[derive(Default)]
pub(super) struct Helpers<'a> {
    promises: HashMap<Code<'a>, Vec<Promise<'a>>>,
    /// The calls that go to one of them, and to nothing else.
    calls: HashMap<Code<'a>, Code<'a>>,
}

impl<'a> Helpers<'a> {
    pub fn add(&mut self, function: Code<'a>, promises: Vec<Promise<'a>>, calls: &[Code<'a>]) {
        self.promises.insert(function, promises);
        self.calls
            .extend(calls.iter().map(|&call| (call, function)));
    }

    pub fn has(&self, function: Code<'a>) -> bool {
        self.promises.contains_key(&function)
    }

    /// The numbers that are limited after some code gave this answer.
    pub fn limited_after(&self, code: Code<'a>, answer: Answer) -> Vec<Limited<'a>> {
        let call = match answer {
            Answer::Good => with_same_answer(code),
            _ => code,
        };
        let promises = self.calls.get(&call).and_then(|to| self.promises.get(to));
        let promises = promises.into_iter().flatten();
        let promises = promises.filter(|promise| promise.answer == answer);
        let limited = promises.filter_map(|promise| {
            let by = match promise.by {
                By::Data => None,
                By::Input(number) => Some(input(call, number)?),
                By::Code(code) => Some(code),
            };
            Some(Limited {
                number: input(call, promise.input)?,
                field: promise.field.clone(),
                by,
                check: call,
                is_sure: promise.is_sure,
                is_signed: promise.is_signed,
                since: None,
            })
        });
        limited.collect()
    }
}

/// The `check(x)` in `check(x).await.map_err(Error::Size)`, which is only `Ok` if that one is.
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
            _ => return code,
        }
    }
}

/// What a call gives to an input of a function. The first one of a method is `self`.
fn input(call: Code<'_>, number: usize) -> Option<Code<'_>> {
    match (call.receiver(), number) {
        (Some(receiver), 0) => Some(receiver),
        (Some(_), _) => call.args().get(number - 1).copied(),
        (None, _) => call.args().get(number).copied(),
    }
}

/// The `header` in `&header`.
pub(super) fn plain(code: Code) -> Code {
    let mut code = code.unwrapped();
    while let Kind::Cast { value, .. } = *code.kind() {
        code = code.at(value).unwrapped();
    }
    code
}
