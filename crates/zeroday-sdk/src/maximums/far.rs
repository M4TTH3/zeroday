//! How far a number can be from what it was compared with.

use zeroday_ast::Kind;

use super::ranges::{largest, smallest};
use super::values::is_unsigned;
use crate::Code;

/// If nobody knows how large `MAX` is, `count / 1024 <= MAX` still says something about `count`.
/// With a larger number than this, it does not. It is 1 MB for bytes.
const SMALL: u128 = 1 << 20;

/// What a comparison says about a number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum End {
    /// It is not larger than this.
    Most(Far),
    /// It is not smaller than this.
    Least(Far),
    /// It is not zero. If it has a sign, it can be less than that.
    NotZero,
}

impl End {
    pub fn is_most(self) -> bool {
        matches!(self, End::Most(_))
    }

    /// What it says about zero, if that is anything.
    pub fn only_not_zero(self) -> Option<Self> {
        let is_it = match self {
            End::Most(_) => false,
            End::Least(far) => far.number.is_some_and(|number| number > 0),
            End::NotZero => true,
        };
        is_it.then_some(End::NotZero)
    }

    /// The same for this value. Without a sign, everything that is not zero is at least 1.
    pub fn of(self, value: Code) -> Self {
        match self {
            End::NotZero if is_unsigned(value) => End::Least(Far::only(1)),
            _ => self,
        }
    }

    /// The same for an input of a function, once we know what somebody gives it to compare with.
    pub fn with(self, by: Code) -> Self {
        match self {
            End::Most(far) => End::Most(far.of(largest(by))),
            End::Least(far) => End::Least(far.at_least(by)),
            End::NotZero => End::NotZero,
        }
    }
}

/// The largest or the smallest that a number can be. That is `times * by + more`, where `by` is
/// what it was compared with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Far {
    times: u128,
    more: i128,
    /// How much that is, if we know it.
    pub number: Option<u128>,
}

impl Far {
    /// `by` itself.
    pub const SAME: Self = Far {
        times: 1,
        more: 0,
        number: None,
    };
    /// One less, as `count` is after `count < MAX`.
    pub const LESS: Self = Far {
        more: -1,
        ..Self::SAME
    };
    /// One more, as `count` is after `count > MIN`.
    pub const MORE: Self = Far {
        more: 1,
        ..Self::SAME
    };

    /// Nobody knows how much more than `by` this is.
    pub const UNKNOWN: Self = Far {
        times: u128::MAX,
        ..Self::SAME
    };

    /// The same, now that we may know the number of `by`.
    pub fn of(self, by: Option<u128>) -> Self {
        // This one has nothing to do with `by`.
        if self.times == 0 {
            return self;
        }
        let number = by.map(|by| {
            by.saturating_mul(self.times)
                .saturating_add_signed(self.more)
        });
        Far { number, ..self }
    }

    /// The same for the smallest number. After `a < b`, the `b` is at least 1 if `a` has no sign.
    pub fn at_least(self, by: Code) -> Self {
        let far = self.of(smallest(by));
        // `0.5` and `-1` are no numbers that we know.
        let is_value = !matches!(by.kind(), Kind::Literal(_) | Kind::Unary { .. });
        match self.more > 0 && far.number.is_none() && is_value && is_unsigned(by) {
            true => self.of(Some(0)),
            false => far,
        }
    }

    /// How large `count` can be if this is for `count / 10`.
    pub fn times(self, by: u128) -> Self {
        let signed = i128::try_from(by).unwrap_or(i128::MAX);
        Far {
            times: self.times.saturating_mul(by),
            more: self.more.saturating_mul(signed),
            number: self.number.map(|number| number.saturating_mul(by)),
        }
    }

    pub fn plus(self, more: u128) -> Self {
        let signed = i128::try_from(more).unwrap_or(i128::MAX);
        Far {
            more: self.more.saturating_add(signed),
            number: self.number.map(|number| number.saturating_add(more)),
            ..self
        }
    }

    /// How small `count` can be if this is for `count + 10`.
    pub fn minus(self, less: u128) -> Self {
        let signed = i128::try_from(less).unwrap_or(i128::MAX);
        Far {
            more: self.more.saturating_sub(signed),
            number: self.number.and_then(|number| number.checked_sub(less)),
            ..self
        }
    }

    /// The same if it can also be this number, as in `count.max(10)`.
    pub fn or(self, other: u128) -> Self {
        Far {
            number: self.number.map(|number| number.max(other)),
            ..self.plus(other)
        }
    }

    /// Exactly this, whatever `by` is.
    pub fn only(number: u128) -> Self {
        Far {
            times: 0,
            more: 0,
            number: Some(number),
        }
    }

    /// The same if there is another limit too, and `choose` says which number is closer.
    pub fn closer(self, other: Self, choose: fn(u128, u128) -> u128) -> Self {
        let both = self.number.zip(other.number);
        let number = both.map(|(one, other)| choose(one, other));
        Far {
            number: number.or(self.number).or(other.number),
            ..self
        }
    }

    /// Whether it can be a lot, although nobody knows how large `by` is.
    pub fn is_vague(self) -> bool {
        let more = u128::try_from(self.more).unwrap_or(0);
        self.number.is_none() && self.times.max(more) > SMALL
    }

    /// Whether a number with this maximum is never larger than `by`, and whether it is always
    /// smaller.
    pub fn below(self) -> (bool, bool) {
        let is_it = self.times == 1;
        (is_it && self.more <= 0, is_it && self.more < 0)
    }

    /// Whether a number with this minimum is never smaller than `by`.
    pub fn is_above(self) -> bool {
        self.times >= 1 && self.more >= 0
    }
}
