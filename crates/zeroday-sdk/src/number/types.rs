//! The types of numbers, and what is left of a number after `value as ty`.

use zeroday_ast::Kind;

use crate::Code;

/// The type of a number, such as `u32`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NumberType {
    name: &'static str,
    /// How many bits it has for sure, and at most.
    least_bits: u32,
    most_bits: u32,
}

const fn ty(name: &'static str, least_bits: u32, most_bits: u32) -> NumberType {
    NumberType {
        name,
        least_bits,
        most_bits,
    }
}

const TYPES: &[NumberType] = &[
    ty("u8", 8, 8),
    ty("u16", 16, 16),
    ty("u32", 32, 32),
    ty("u64", 64, 64),
    ty("u128", 128, 128),
    // Nobody runs this on something smaller.
    ty("usize", 32, 64),
    ty("i8", 8, 8),
    ty("i16", 16, 16),
    ty("i32", 32, 32),
    ty("i64", 64, 64),
    ty("i128", 128, 128),
    ty("isize", 32, 64),
];

impl NumberType {
    pub fn named(name: &str) -> Option<Self> {
        TYPES.iter().find(|ty| ty.name == name).copied()
    }

    /// The type of a value, if somebody wrote it down. For something like `input.read_u32()?`, the
    /// name says it.
    pub fn of(value: Code) -> Option<Self> {
        type_of(value, Self::named)
    }

    /// Whether it has a sign, so that a number can be less than zero.
    pub fn is_signed(self) -> bool {
        self.name.starts_with('i')
    }

    /// The largest number of the type.
    pub fn largest(self) -> u128 {
        self.largest_with(self.most_bits)
    }

    fn largest_with(self, bits: u32) -> u128 {
        let bits = bits - u32::from(self.is_signed());
        u128::MAX >> (u128::BITS - bits)
    }

    /// Whether it has 64 bits or more, on some system.
    pub fn is_wide(self) -> bool {
        self.most_bits >= 64
    }

    /// Whether each number of this type is the same one in the other type.
    pub fn always_fits(self, other: Self) -> bool {
        match (self.is_signed(), other.is_signed()) {
            (false, true) => self.most_bits < other.least_bits,
            (true, false) => false,
            _ => self.has_room(other),
        }
    }

    /// Whether `value as other` keeps all bits.
    fn has_room(self, other: Self) -> bool {
        self.most_bits <= other.least_bits || self.name == other.name
    }
}

/// The type of a value, if it is one of the types that `named` knows.
fn type_of<T>(value: Code, named: impl Fn(&str) -> Option<T>) -> Option<T> {
    let own = value.type_of().and_then(|ty| named(&ty.name));
    own.or_else(|| {
        /// So that strange code does not take forever.
        const MAX_STEPS: usize = 9;

        let mut from = value;
        for _ in 0..MAX_STEPS {
            from = match *from.kind() {
                Kind::Path { .. } => first_value(from).or_else(|| from.always_made_from())?,
                Kind::OrReturn { value } | Kind::Await { value } => from.at(value),
                _ => break,
            };
        }
        from.name().split('_').find_map(named)
    })
}

/// The `value` of `let count = value;`. If somebody changes the count later, it still has the same
/// type.
fn first_value(variable: Code<'_>) -> Option<Code<'_>> {
    let by = variable.created_by()?;
    match *by.kind() {
        Kind::Let {
            pattern,
            value: Some(value),
            ..
        } if matches!(by.at(pattern).kind(), Kind::Binding { inner: None, .. }) => {
            Some(by.at(value))
        }
        _ => None,
    }
}

/// The cast in `value as ty`. What it says has to be so for each value. If nobody wrote the type of
/// the value down, it has to be so for each type.
#[derive(Clone, Copy)]
pub(crate) struct Cast {
    from: Option<NumberType>,
    /// Whether the value is an `f32` or `f64`.
    is_float: bool,
    to: NumberType,
}

/// What a cast keeps of a minimum.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kept {
    All,
    /// Only that the number is not zero.
    NotZero,
    Nothing,
}

impl Cast {
    /// `None` if the new type is not one of a number, such as `f64`.
    pub fn of(value: Code, ty: Code) -> Option<Self> {
        let to = NumberType::named(ty.text())?;
        let from = NumberType::of(value);
        let float = |name: &str| matches!(name, "f32" | "f64").then_some(());
        Some(Cast {
            from,
            is_float: from.is_none() && type_of(value, float).is_some(),
            to,
        })
    }

    pub fn has_sign(self) -> bool {
        self.to.is_signed()
    }

    /// Whether the result is always the same number.
    pub fn keeps_number(self) -> bool {
        self.from.is_some_and(|from| from.always_fits(self.to))
    }

    /// Whether the result is never larger than the value. Cutting something off makes a number
    /// smaller, but `-1 as usize` is huge.
    pub fn keeps_maximum(self, is_not_negative: bool) -> bool {
        let is_unsigned = self.from.is_some_and(|from| !from.is_signed());
        is_not_negative || is_unsigned || self.keeps_number() || self.to.name == "i128"
    }

    /// Whether the result can be less than zero, for a value of at most `most`. `u64::MAX as i64` is
    /// `-1`.
    pub fn can_be_negative(self, is_not_negative: bool, most: Option<u128>) -> bool {
        let is_unsigned = self.from.is_some_and(|from| !from.is_signed());
        let largest = self.to.largest_with(self.to.least_bits);
        let is_small = || most.is_some_and(|most| most <= largest);
        let stays = (is_not_negative || is_unsigned) && (self.keeps_number() || is_small());
        self.has_sign() && !stays
    }

    /// What is left of a minimum of the value. This takes `usize` for 64 bits, and a type that
    /// nobody wrote down for one with 64 bits or less. For why, see [`Cast::says_maximum`].
    pub fn keeps_minimum(self) -> Kept {
        let is_cut = match self.from {
            Some(from) => from.most_bits > self.to.most_bits,
            None => !self.to.is_wide(),
        };
        // A number below zero gets a large one, and a large one can get below zero.
        let is_other = self.has_sign() && self.from.is_none_or(|from| !from.is_signed());
        match is_cut {
            true => Kept::Nothing,
            false if is_other && !self.keeps_number() => Kept::NotZero,
            false => Kept::All,
        }
    }

    /// The other way around: whether the value is not larger than a maximum of the result. This
    /// takes `usize` for 64 bits. On a smaller system, `count as usize > MAX` looks at less of the
    /// count, and so does the code that uses it. A number with more bits has a type that somebody
    /// wrote down.
    pub fn says_maximum(self) -> bool {
        let is_as_wide = |from: NumberType| match (from.is_signed(), self.to.is_signed()) {
            (false, true) => from.always_fits(self.to),
            _ => from.most_bits <= self.to.most_bits,
        };
        self.from
            .map_or(self.to.is_wide() && !self.has_sign(), is_as_wide)
    }

    /// Whether a result of at most `most` says that the value is not less than zero, because
    /// `-1 as usize` is huge. But `-1.0 as usize` is zero.
    pub fn says_not_negative(self, most: u128) -> bool {
        // Something with fewer bits gets even larger, so this is right for each type.
        let from = self.from.or(NumberType::named("i32"));
        let largest = from.map_or(0, |from| from.largest_with(from.least_bits));
        !self.is_float && !self.has_sign() && self.says_maximum() && most <= largest
    }

    /// What a minimum of the result says about the value. If that is zero, so is the result.
    pub fn says_minimum(self) -> Kept {
        match self.from {
            // The result is never larger, or it is below zero.
            Some(from) if !from.is_signed() || from.always_fits(self.to) => Kept::All,
            None if self.to.name == "i128" => Kept::All,
            _ => Kept::NotZero,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cast(from: &str, to: &str) -> Cast {
        Cast {
            from: NumberType::named(from),
            is_float: from == "f64",
            to: NumberType::named(to).unwrap(),
        }
    }

    /// What `value as i128` gives, for a value that has this type.
    fn run(value: i128, to: NumberType, bits: u32) -> i128 {
        let cut = value << (128 - bits);
        match to.is_signed() {
            true => cut >> (128 - bits),
            false => ((cut as u128) >> (128 - bits)) as i128,
        }
    }

    /// Tries the numbers where something can happen, for each type up to 64 bits. `usize` has 32
    /// bits, and then 64.
    #[test]
    fn a_cast_keeps_what_it_says() {
        let small = |ty: &&NumberType| ty.most_bits <= 64;
        for from in TYPES.iter().filter(small) {
            for to in TYPES.iter().filter(small) {
                for bits in [32, 64] {
                    let bits_of = |ty: &NumberType| ty.most_bits.min(ty.least_bits.max(bits));
                    check(*from, *to, bits_of(from), bits_of(to));
                }
            }
        }
    }

    fn check(from: NumberType, to: NumberType, from_bits: u32, to_bits: u32) {
        let cast = Cast {
            from: Some(from),
            is_float: false,
            to,
        };
        let edges = [7, 8, 15, 16, 31, 32, 63, 64].map(|bits| 1_i128 << bits);
        let numbers = edges.into_iter().flat_map(|one| [one - 1, one, one + 1]);
        let numbers = numbers.chain([0, 1, 5]).flat_map(|one| [one, -one]);
        let fits = |value: &i128| run(*value, from, from_bits) == *value;
        for value in numbers.filter(fits) {
            let result = run(value, to, to_bits);
            let what = format!("{value}_{} as {} is {result}", from.name, to.name);
            if cast.keeps_number() {
                assert_eq!(result, value, "{what}");
            }
            for is_not_negative in [false, value >= 0] {
                if cast.keeps_maximum(is_not_negative) {
                    assert!(result <= value, "{what}");
                }
                let most = u128::try_from(value).ok();
                for most in [None, most] {
                    let can_be = cast.can_be_negative(is_not_negative, most);
                    assert!(result >= 0 || can_be, "{what}");
                }
            }
            if cast.says_minimum() == Kept::All {
                assert!(value >= result, "{what}");
            }
            let is_same_system = from_bits == from.most_bits && to_bits == to.most_bits;
            match cast.keeps_minimum() {
                Kept::All if is_same_system => assert!(result >= value, "{what}"),
                Kept::NotZero if is_same_system => {
                    assert!(result != 0 || value == 0, "{what}");
                }
                _ => {}
            }
            if cast.says_maximum() && is_same_system {
                assert!(value <= result, "{what}");
            }
            let most = u128::try_from(result).ok();
            if most.is_some_and(|most| cast.says_not_negative(most)) && is_same_system {
                assert!(value >= 0, "{what}");
            }
        }
    }

    #[test]
    fn a_type_that_nobody_knows_can_be_any() {
        for (to, minimum) in [
            ("u8", Kept::Nothing),
            ("u32", Kept::Nothing),
            ("i32", Kept::Nothing),
            ("u64", Kept::All),
            ("usize", Kept::All),
            ("i64", Kept::NotZero),
        ] {
            let cast = cast("Unknown", to);
            assert!(!cast.keeps_number() && !cast.keeps_maximum(false), "{to}");
            assert_eq!(cast.keeps_minimum(), minimum, "{to}");
            assert_eq!(cast.says_minimum(), Kept::NotZero, "{to}");
        }
        assert!(cast("Unknown", "usize").says_maximum());
        assert!(!cast("Unknown", "i64").says_maximum());
        assert!(!cast("Unknown", "u32").says_maximum());
        assert_eq!(cast("Unknown", "u128").keeps_minimum(), Kept::All);
        assert_eq!(cast("u64", "usize").keeps_minimum(), Kept::All);
        assert_eq!(cast("u128", "usize").keeps_minimum(), Kept::Nothing);
        assert_eq!(cast("usize", "u32").keeps_minimum(), Kept::Nothing);
        assert!(cast("Unknown", "usize").says_not_negative(100));
        assert!(!cast("Unknown", "usize").says_not_negative(1 << 63));
        assert!(!cast("Unknown", "i64").says_not_negative(100));
        assert!(!cast("Unknown", "u32").says_not_negative(100));
    }

    #[test]
    fn a_small_result_says_that_nothing_was_negative() {
        assert!(cast("i32", "usize").says_not_negative(100));
        assert!(cast("i32", "u32").says_not_negative(i32::MAX as u128));
        // `i32::MIN as u32`
        assert!(!cast("i32", "u32").says_not_negative(1 << 31));
        // `-4294967196 as u32` is 100.
        assert!(!cast("i64", "u32").says_not_negative(100));
        assert!(!cast("i32", "i64").says_not_negative(100));
        // `-5.0 as usize` is zero.
        assert!(!cast("f64", "usize").says_not_negative(100));
        assert!(cast("f64", "usize").says_maximum());
    }

    #[test]
    fn a_small_maximum_stays_above_zero() {
        assert!(!cast("u64", "i32").can_be_negative(false, Some(100)));
        assert!(cast("u64", "i32").can_be_negative(false, Some(1 << 31)));
        // An `isize` can have 32 bits.
        assert!(cast("u64", "isize").can_be_negative(false, Some(1 << 31)));
        assert!(!cast("u64", "isize").can_be_negative(false, Some(100)));
        assert!(cast("i64", "i32").can_be_negative(false, Some(100)));
        assert!(!cast("u32", "i64").can_be_negative(false, None));
        assert!(!cast("i64", "usize").can_be_negative(true, None));
    }

    #[test]
    fn each_type_has_a_largest_number() {
        let largest = |name| NumberType::named(name).unwrap().largest();
        assert_eq!(largest("u8"), 255);
        assert_eq!(largest("i16"), 32_767);
        assert_eq!(largest("i128"), i128::MAX as u128);
        assert_eq!(largest("u128"), u128::MAX);
        assert_eq!(largest("usize"), u128::from(u64::MAX));
    }
}
