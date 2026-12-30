//! What has to be so if a check said yes.

use zeroday_ast::Place;

use crate::{Code, Kind};

/// What somebody knows about a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct Says {
    /// How many `Ok(..)` or `Some(..)` are around it for sure. For `x?` that goes well, `x` has
    /// one more than what comes out.
    pub good: usize,
    /// What is in there, if somebody asked for `true` or `false`.
    pub is: Option<bool>,
    /// Whether this is about what comes out of a future after an `.await`.
    pub is_awaited: bool,
}

impl Says {
    pub const GOOD: Says = Says {
        good: 1,
        is: None,
        is_awaited: false,
    };

    pub fn is(is: bool) -> Self {
        Says {
            good: 0,
            is: Some(is),
            ..Says::GOOD
        }
    }

    /// What a value is if this pattern fits, and the part inside of each `Ok(..)`. `None` if it
    /// does not say anything, or something bad.
    pub fn of_pattern(pattern: Code) -> Option<(Self, Code)> {
        let mut good = 0;
        let mut at = pattern;
        while let (Some(true), Kind::Pattern { parts, .. }) = (at.is_for_good(), at.kind()) {
            good += 1;
            match parts[..] {
                [part] => at = at.at(part),
                _ => break,
            }
        }
        let is = match at.text() {
            "true" => Some(true),
            "false" => Some(false),
            _ if at.is_for_good() == Some(false) || good == 0 => return None,
            _ => None,
        };
        let says = Says {
            good,
            is,
            ..Says::GOOD
        };
        Some((says, at))
    }

    /// The same in one more `Ok(..)`.
    pub fn in_good(self) -> Self {
        Says {
            good: self.good + 1,
            ..self
        }
    }

    /// The same for what comes out of a future.
    pub fn after_await(self) -> Self {
        Says {
            is_awaited: true,
            ..self
        }
    }

    /// What this says about the `x` in `Ok(x)`.
    pub fn inside(self) -> Self {
        Says {
            good: self.good.saturating_sub(1),
            ..self
        }
    }

    pub fn is_good(self) -> bool {
        self.good > 0
    }

    /// The opposite of a `true` or `false`. There is none for an `Ok(user)`.
    pub fn opposite(self) -> Option<Self> {
        let is = Some(!self.is?);
        Some(Says { is, ..self })
    }
}

/// Something that only can be so after a check said yes.
#[derive(Clone, Copy, Debug)]
pub(super) enum Goal<'a> {
    /// This code runs.
    Runs(Code<'a>),
    /// This value says something.
    Value(Code<'a>, Says),
    /// The value of a branch says something. Both what it is and how somebody got there count.
    Exit(Code<'a>, Says),
    /// This function or closure says something, on each way out of it.
    Gives(Code<'a>, Says),
}

impl Goal<'_> {
    /// The same for two goals that ask the same.
    pub fn key(&self) -> (Place, Option<(Says, bool)>) {
        match self {
            Goal::Runs(code) => (code.place, None),
            Goal::Value(value, says) | Goal::Gives(value, says) => {
                (value.place, Some((*says, false)))
            }
            Goal::Exit(value, says) => (value.place, Some((*says, true))),
        }
    }
}

/// What has to hold for a goal.
pub(super) enum Needs<'a> {
    All(Vec<Goal<'a>>),
    Any(Vec<Goal<'a>>),
}

impl Needs<'_> {
    pub const NOTHING: Self = Needs::All(Vec::new());
    pub const NEVER: Self = Needs::Any(Vec::new());
}
