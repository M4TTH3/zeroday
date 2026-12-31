//! What the comparisons around some code say about a value.

mod changed;
mod known;
mod places;
mod questions;
mod ranges;
mod value;

use std::collections::HashSet;

use crate::sources::SharedCompared;
use crate::{Code, Kind};
use changed::{ChangeOf, IsChanged};
pub(crate) use known::Compared;

/// Something that is known about a value, such as the `count <= MAX` after
/// `if count > MAX { return; }`. See [`Code::comparisons`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Comparison<'a> {
    /// The code that says so. That is a comparison such as `count > MAX`, a call such as
    /// `list.is_empty()`, an `assert_eq!(a, b)`, the pattern of a `match`, or the `0..count` of a
    /// loop.
    pub code: Code<'a>,
    /// How the value compares to the other side. The value is always on the left.
    pub sign: Sign,
    /// The other side, such as `MAX`. `None` if nobody wrote it down, as in `list.is_empty()`. Then
    /// only [`Comparison::number`] knows it.
    pub other: Option<Code<'a>>,
    number: Option<u128>,
}

/// How a value compares to something else, in [`Comparison`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sign {
    /// `<`
    Less,
    /// `<=`
    AtMost,
    /// `==`
    Equal,
    /// `!=`
    NotEqual,
    /// `>=`
    AtLeast,
    /// `>`
    More,
}

impl Sign {
    /// From whether it can be less, the same, and more.
    fn new(can_be: [bool; 3]) -> Option<Self> {
        match can_be {
            [true, false, false] => Some(Sign::Less),
            [true, true, false] => Some(Sign::AtMost),
            [false, true, false] => Some(Sign::Equal),
            [true, false, true] => Some(Sign::NotEqual),
            [false, true, true] => Some(Sign::AtLeast),
            [false, false, true] => Some(Sign::More),
            _ => None,
        }
    }

    fn of(operator: &str) -> Option<Self> {
        Some(match operator {
            "<" => Sign::Less,
            "<=" => Sign::AtMost,
            "==" => Sign::Equal,
            "!=" => Sign::NotEqual,
            ">=" => Sign::AtLeast,
            ">" => Sign::More,
            _ => return None,
        })
    }

    /// What is so if this is not.
    fn opposite(self) -> Self {
        match self {
            Sign::Less => Sign::AtLeast,
            Sign::AtMost => Sign::More,
            Sign::Equal => Sign::NotEqual,
            Sign::NotEqual => Sign::Equal,
            Sign::AtLeast => Sign::Less,
            Sign::More => Sign::AtMost,
        }
    }

    /// The same with both sides swapped.
    fn turned(self) -> Self {
        match self {
            Sign::Less => Sign::More,
            Sign::AtMost => Sign::AtLeast,
            Sign::AtLeast => Sign::AtMost,
            Sign::More => Sign::Less,
            same => same,
        }
    }

    fn is_order(self) -> bool {
        !matches!(self, Sign::Equal | Sign::NotEqual)
    }
}

impl<'a> Comparison<'a> {
    /// The number on the other side, as [`Code::number`] knows it. `None` for something like
    /// `list.len()`.
    pub fn number(&self) -> Option<u128> {
        self.number.or_else(|| self.other?.number())
    }

    /// The smallest number that the value can be, which is 1 after `count > 0`. `None` if this does
    /// not say it.
    pub fn least(&self) -> Option<u128> {
        let numbers = self.numbers()?.into_iter();
        match self.sign {
            Sign::Equal | Sign::AtLeast => numbers.min(),
            Sign::More => numbers.min()?.checked_add(1),
            _ => None,
        }
    }

    /// The largest number that the value can be, which is 9 after `count < 10`. `None` if this does
    /// not say it, also for `count < list.len()`.
    pub fn most(&self) -> Option<u128> {
        let numbers = self.numbers()?.into_iter();
        match self.sign {
            Sign::Equal | Sign::AtMost => numbers.max(),
            Sign::Less => numbers.max()?.checked_sub(1),
            _ => None,
        }
    }

    /// Whether the value can still be this number, as far as this comparison says. After
    /// `count != 0` and after `count > 3`, it cannot be `0`. If nobody knows the other side, it can.
    pub fn allows(&self, number: u128) -> bool {
        let Some(others) = self.numbers() else {
            return true;
        };
        others.into_iter().any(|other| match self.sign {
            Sign::Less => number < other,
            Sign::AtMost => number <= other,
            Sign::Equal => number == other,
            Sign::NotEqual => number != other,
            Sign::AtLeast => number >= other,
            Sign::More => number > other,
        })
    }

    /// Each number that the other side can be. `None` if we do not know one of them.
    fn numbers(&self) -> Option<Vec<u128>> {
        match self.other {
            Some(other) => other.possible_numbers().into_iter().collect(),
            None => self.number.map(|number| vec![number]),
        }
    }
}

/// One side of a comparison.
#[derive(Clone, Copy)]
enum Side<'a> {
    Code(Code<'a>),
    /// How much is in this, for `list.is_empty()`.
    LengthOf(Code<'a>),
    Number(u128),
}

/// What the code says about two values.
#[derive(Clone, Copy)]
struct Asked<'a> {
    code: Code<'a>,
    /// The last code that runs before somebody knows it. After a change below that, it is not so
    /// any more.
    since: Code<'a>,
    left: Side<'a>,
    sign: Sign,
    right: Side<'a>,
}

impl<'a> Asked<'a> {
    fn turned(self) -> Self {
        Asked {
            left: self.right,
            right: self.left,
            sign: self.sign.turned(),
            ..self
        }
    }
}

/// The `b` in `a.cmp(&b)`.
fn without_borrow(code: Code<'_>) -> Code<'_> {
    match *code.kind() {
        Kind::Borrow { value, .. } => code.at(value),
        _ => code,
    }
}

impl<'a> Code<'a> {
    /// What is known about a value each time that this code runs, from the comparisons that lead
    /// here. The value is always on the left, so after `if MAX < count { return; }`, the `count`
    /// is [`Sign::AtMost`] `MAX`. Ask the value where somebody uses it:
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx, Kind};
    ///
    /// /// Every `a / b` where nothing says that `b` is not zero.
    /// fn risky<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let is_risky = |code: Code| match *code.kind() {
    ///         Kind::Binary { op, right, .. } if code.text_of(op) == "/" => {
    ///             let by = code.at(right);
    ///             by.number().is_none() && by.comparisons().iter().all(|one| one.allows(0))
    ///         }
    ///         _ => false,
    ///     };
    ///     cx.find(is_risky)
    /// }
    /// ```
    ///
    /// It knows these, also after a `return`, with a `!`, in an `assert!` and in a guard:
    ///
    /// - `a < b` and the like, `a.eq(&b)`, `a.cmp(&b)`, `assert_eq!` and `assert_ne!`
    /// - the numbers and ranges in a `match` or `matches!`, and `(1..=9).contains(&count)`
    /// - `list.is_empty()` for `list.len()`
    /// - `for i in 0..count` and `(0..count).map(|i| ..)`
    /// - `let small = count < MAX; if small { .. }`, and a copy as in `let i = count;`
    ///
    /// The value can also be a field, an item such as `rows[i].count`, or `start + 4`. A `count as
    /// u64` is the same as `count` if each number fits into the new type.
    ///
    /// It is only in the list if both sides are surely still the same. So after `page.refill()`, for a
    /// `page` that is `mut` or a `&mut`, nothing is known about `page.size` if `refill` is not a
    /// function of the project. The same goes for `lib::fill(page)`, and for reading twice, as with
    /// two `input.u32()?`. After `count -= 1`, a `count < MAX` is still there if something says that
    /// `count` was not zero. Otherwise it can be the largest number of all in a release build.
    ///
    /// What others change at the same time is not seen if the name does not show it. `flag.load(..)`
    /// and `cell.get()` are another value each time, and so is a function of the project that calls
    /// them. But for the `queue.len()` of a library, for a `static mut` that another function changes,
    /// and for a pointer to a variable, a comparison stays in the list.
    ///
    /// For an `f64`, `!(a > b)` does not say that `a` is at most `b`, because of NaN. If there are
    /// hundreds of comparisons before this code, only the last ones are in the list.
    ///
    /// To follow data that must not be zero, tell a [`Taint`](crate::Taint) which places are fine.
    /// This also works if the check is in one function, and the division in another one:
    ///
    /// ```
    /// use zeroday_sdk::{Code, ProjectCx, Taint, any_of, value_of};
    ///
    /// fn zeros(cx: &ProjectCx, divisors: Vec<Code>) -> Taint {
    ///     let is_not_zero = |code: Code| code.comparisons().iter().any(|one| !one.allows(0));
    ///     let fine = cx.find(is_not_zero);
    ///     let taint = Taint::new()
    ///         .source(any_of(cx.calls("crate::read_count")))
    ///         .sink(value_of(divisors));
    ///     match fine.is_empty() {
    ///         true => taint,
    ///         false => taint.cleaned_by(value_of(fine)),
    ///     }
    /// }
    /// ```
    ///
    /// It does not look into a function such as `check_size(count)?`. For that, and for
    /// `count.min(MAX)`, use [`ProjectCx::maximums`](crate::ProjectCx::maximums). So an empty list
    /// only means that no comparison here says something.
    pub fn comparisons(self) -> Vec<Comparison<'a>> {
        // Rules ask this for all code, and most of it is no value that somebody compares.
        let can_have_some = matches!(
            self.kind(),
            Kind::Await { .. }
                | Kind::Binary { .. }
                | Kind::Borrow { .. }
                | Kind::Call { .. }
                | Kind::Cast { .. }
                | Kind::Field { .. }
                | Kind::Index { .. }
                | Kind::MethodCall { .. }
                | Kind::OrReturn { .. }
                | Kind::Path { .. }
                | Kind::Unary { .. }
        );
        if !can_have_some {
            return Vec::new();
        }
        let Some(function) = self.function() else {
            return Vec::new();
        };
        let compared = function.compared();
        let compared = compared.get();
        compared.map_or_else(Vec::new, |all| all.comparisons(self, function))
    }

    fn compared(self) -> SharedCompared {
        self.sources()
            .compared_in(self.place, || Compared::of(self))
    }

    /// Whether something in the function changes this variable, which is not `mut`.
    pub(crate) fn changes_of_variable(self) -> IsChanged {
        let Some(function) = self.function() else {
            return IsChanged::default();
        };
        let compared = function.compared();
        let changes = compared.get().map(|all| all.changes(function));
        let changes = changes.and_then(|all| all.get(&changed::variable(self)));
        changes.map_or_else(IsChanged::default, |all| IsChanged::of(all, function))
    }

    /// Every `wanted` place in this function that surely changes a variable, or a part of one. A
    /// store into a `Cell` or an atomic counts too.
    pub(crate) fn changes_inside(self, wanted: impl Fn(Code<'a>) -> bool) -> Vec<ChangeOf<'a>> {
        let compared = self.compared();
        let Some(compared) = compared.get() else {
            return Vec::new();
        };
        let mut found = changed::sure_changes(compared.changes(self), self, &wanted);
        let known: HashSet<Code> = found.iter().map(|change| change.at).collect();
        let is_new = |at: Code<'a>| !known.contains(&at) && wanted(at);
        found.extend(compared.places(self).stores(self, is_new));
        found
    }

    /// Whether two pieces of code name the same variable, or the same part of one, such as both
    /// `header.count` in `if header.count > MAX { header.count = MAX; }`. A `&`, `*`, `?` or
    /// `.clone()` around it does not matter. After `let target = &tmp;`, the `target` is the `tmp`
    /// too, as long as `target` cannot become something else. After `let target = tmp;` it is not,
    /// because that can be a copy. [`Code::is_same_value`] is for those.
    ///
    /// Two variables can have the same name, and then this is `false`. For an item such as
    /// `rows[i]`, the `i` has to be the same variable too. Constants and `static`s work as well,
    /// also in two files. A method that only looks is a part of the variable, so two `rows.len()` are
    /// the same. For anything else, such as `load()`, `random.gen()` or `list.lock()`, it is `false`.
    ///
    /// **It does not say that the value is the same.** Something can have changed the variable in
    /// between. For numbers, [`Code::comparisons`] knows that.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx};
    ///
    /// /// Every `copy(a, a)`.
    /// fn onto_itself<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let mut copies = cx.calls("crate::copy");
    ///     copies.retain(|copy| match copy.args()[..] {
    ///         [from, to] => from.is_same_variable(to),
    ///         _ => false,
    ///     });
    ///     copies
    /// }
    /// ```
    pub fn is_same_variable(self, other: Code<'a>) -> bool {
        value::is_same_variable(self, other)
    }
}
