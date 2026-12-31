//! Finds numbers that have a maximum, as after `if count > MAX { return Err(..) }`, or a minimum,
//! as after `if count == 0 { return Err(..) }`.

mod arms;
mod asked;
mod between;
mod bounds;
mod changes;
mod checked;
mod checks;
mod copies;
mod far;
mod given;
mod helpers;
mod larger;
mod lengths;
mod lists;
mod names;
mod others;
mod promises;
mod ranges;
mod same;
mod signs;
mod sizes;
mod smaller;
mod texts;
mod unsure;
mod uses;
mod values;

use std::collections::HashMap;

use zeroday_ast::Place;

use crate::number::HUGE;
use crate::{Code, ProjectCx};
use bounds::Bound;
pub(crate) use changes::{Changes, Effect, changes_of};
use far::End;
pub(crate) use lengths::Length;
use lists::{KeptName, Length as ListLength};
pub(crate) use names::{Name, Owner, list_of_length, start};
use signs::Reads;
use texts::has_small_items;
pub(crate) use unsure::By;
use values::is_fixed;
pub(crate) use values::is_unsigned;

/// A number that cannot be larger than something else. [`ProjectCx::maximums`] finds them.
#[derive(Clone, Debug)]
pub struct Maximum<'a>(Shared<'a>);

/// A number that cannot be smaller than something else. [`ProjectCx::minimums`] finds them.
#[derive(Clone, Debug)]
pub struct Minimum<'a>(Shared<'a>);

/// What both of them have.
#[derive(Clone, Debug)]
struct Shared<'a> {
    check: Code<'a>,
    compared_with: Vec<Code<'a>>,
    uses: Vec<Code<'a>>,
    lists: Vec<Code<'a>>,
    /// The length of each list that has an item with this index.
    fits_in: Vec<KeptName>,
    says: Said,
}

#[derive(Clone, Copy, Debug)]
struct Said {
    is_most: bool,
    /// Whether the number is never on the other side of what it was compared with.
    is_by: bool,
    /// Whether it is not the same either.
    is_strict: bool,
    is_not_zero: bool,
    number: Option<u128>,
    is_constant: bool,
    is_huge: bool,
    /// Whether the number has a sign, as far as we know.
    is_signed: bool,
    can_be_negative: bool,
}

/// The same without a link to the project, so that all rules can share it.
pub(crate) struct FoundNumber {
    check: Place,
    compared_with: Vec<Place>,
    uses: Vec<Place>,
    lists: Vec<Place>,
    fits_in: Vec<KeptName>,
    says: Said,
}

/// Whether each number that something was compared with is written in the code, and whether it is
/// huge. The same one can be there for many variables.
#[derive(Default)]
struct Others(HashMap<Place, (bool, bool)>);

impl Others {
    fn of(&mut self, codes: &[Code]) -> Vec<(bool, bool)> {
        let known = codes.iter().map(|&code| {
            let known = self.0.entry(code.place);
            *known.or_insert_with(|| (is_fixed(code), code.is_huge()))
        });
        known.collect()
    }
}

impl FoundNumber {
    fn of(bound: &Bound, others: &mut Others) -> Self {
        let places = |codes: &[Code]| codes.iter().map(|code| code.place).collect();
        FoundNumber {
            check: bound.check.place,
            compared_with: places(&bound.by),
            uses: places(&bound.uses),
            lists: places(&bound.lists),
            fits_in: bound.fits_in.clone(),
            says: Said::of(bound, &others.of(&bound.by)),
        }
    }
}

impl Said {
    /// `by` says whether what it was compared with is written in the code, and whether it is huge.
    fn of(bound: &Bound, by: &[(bool, bool)]) -> Self {
        let says = bound.says;
        let (is_by, is_strict, number) = match says.end {
            End::Most(far) => {
                let (is_by, is_less) = far.below();
                (is_by, is_less, far.number)
            }
            End::Least(far) => (far.is_above(), false, far.number),
            End::NotZero => (false, false, None),
        };
        let number = number.filter(|_| says.is_sure);
        let is_by = is_by && says.is_sure && !says.is_by_changed;
        let has_fixed = by.iter().any(|&(is_fixed, _)| is_fixed);
        // One that is not huge is enough, but not if somebody can have sent that.
        let mut counted = by.iter().filter(|(is_fixed, _)| *is_fixed || !has_fixed);
        let is_huge = !by.is_empty() && counted.all(|&(_, is_huge)| is_huge);
        Said {
            is_most: says.end.is_most(),
            is_by,
            is_strict: is_by && is_strict,
            is_not_zero: says.end.only_not_zero().is_some(),
            number,
            is_constant: says.is_sure && (has_fixed || number.is_some()),
            // After `count / MB > 1024`, it is less than 1 MB more than that.
            is_huge: is_huge || number.is_some_and(|number| number >> 20 > HUGE >> 20),
            is_signed: bound.is_signed,
            can_be_negative: says.can_be_negative,
        }
    }
}

impl<'a> Shared<'a> {
    fn new(cx: &ProjectCx<'a>, found: &FoundNumber) -> Self {
        let codes = |places: &[Place]| {
            let places = places.iter();
            places.map(|&place| Code::new(cx.run, place)).collect()
        };
        Shared {
            check: Code::new(cx.run, found.check),
            compared_with: codes(&found.compared_with),
            uses: codes(&found.uses),
            lists: codes(&found.lists),
            fits_in: found.fits_in.clone(),
            says: found.says,
        }
    }

    fn by(&self) -> &[Code<'a>] {
        if self.says.is_by {
            &self.compared_with
        } else {
            &[]
        }
    }
}

impl<'a> Maximum<'a> {
    /// The code that makes sure of it. That is the comparison in `if count > MAX { return; }`,
    /// all of `count.min(MAX)`, the range in `for i in 0..count`, or the call if a function of the
    /// project does it, as in `check(count)?`. For an input of a private function that gets a small
    /// number from every call, it is that input.
    pub fn check(&self) -> Code<'a> {
        self.0.check
    }

    /// What the number is never larger than, such as `MAX`. For `a.min(b)`, that is both.
    ///
    /// It is empty if nobody can say that, although there is a maximum. After
    /// `if count / 1024 > MAX { return; }`, the count can be larger than `MAX`, and after
    /// `if size > left { return; } left = 0;`, the size can be larger than `left`.
    /// [`Maximum::compared_with`] has these.
    ///
    /// If a function of the project checks the number, this can be code of that function, such as
    /// its `MAX` or its `rows.len()`. [`Maximum::fits_in`] knows which `rows` that is here. It is
    /// empty for something like its `self.limit`, since nobody follows what happens to that
    /// afterwards. For a number that comes out of a function or an `if`, or from every caller,
    /// there is only a [`Maximum::number`].
    ///
    /// It is also empty for the `i` in `for (i, row) in rows.iter().enumerate()`, because there is
    /// no `rows.len()` in the code. Then [`Maximum::check`] is the `rows.iter().enumerate()`.
    pub fn by(&self) -> &[Code<'a>] {
        self.0.by()
    }

    /// Whether the number is always smaller than everything in [`Maximum::by`], and not the same.
    /// For an index, ask [`Maximum::fits_in`].
    pub fn is_less(&self) -> bool {
        self.0.says.is_strict
    }

    /// What the check compares, also if the number itself can be larger. That is the `MAX` in
    /// `if count / 1024 > MAX`. Empty if it is how much data there is, because `&data[..count]`
    /// stops the program if there is less.
    pub fn compared_with(&self) -> &[Code<'a>] {
        &self.0.compared_with
    }

    /// The largest number that it can be, if somebody wrote that down. It is 99 after
    /// `if count >= 100 { return; }`, and 409 for the `count` after
    /// `if count / 10 > 40 { return; }`.
    pub fn number(&self) -> Option<u128> {
        self.0.says.number
    }

    /// Every place where the number has this maximum, from top to bottom. After
    /// `let size = count * 4; if size > MAX { return; }`, these are the uses of `size` and of
    /// `count`. For `count.min(MAX)`, it is all of that.
    ///
    /// What is made of the number is here too if it cannot be larger, as `count as usize` and
    /// `u64::from(count) / 2`. That is only so for `count - 1` if the count is at least 1, because
    /// a release build gives a huge number for a zero. `count.saturating_sub(1)` always is.
    ///
    /// A variable that gets the number has a [`Maximum`] of its own with the same check. So for
    /// `let size = count.min(MAX);`, another one has the uses of `size`.
    pub fn uses(&self) -> &[Code<'a>] {
        &self.0.uses
    }

    /// If the number says how long a text or a list is, every place where that is not longer.
    /// After `if name.len() > 100 { return; }`, these are the uses of `name`, and also
    /// `name.trim()` and `String::from_utf8(name)?`. For `&name[..100]`, it is that. Empty for all
    /// other numbers.
    ///
    /// For a text, [`Maximum::number`] is about its bytes here. After
    /// `if name.chars().count() > 9 { return; }` it is 36, since a character can have up to 4.
    pub fn lists(&self) -> &[Code<'a>] {
        &self.0.lists
    }

    /// Whether `list[i]` is there if `i` is this number. After `if i >= rows.len() { return; }`, it
    /// says so for `rows`, as long as nothing took an item out of it. It is the same after
    /// `let count = rows.len();`, after `check(i, rows)?` or `self.check(i)?` if they compare the
    /// two, and for the `i` in `for (i, row) in rows.iter().enumerate()`.
    ///
    /// It does not think of an empty list, so after `i.min(rows.len() - 1)` it says yes too.
    /// After `if i + 1 < rows.len()`, it says no, because `i + 1` is zero for the largest `i`. With
    /// `i < rows.len() - 1`, it says yes.
    ///
    /// ```
    /// use zeroday_sdk::{Code, Kind, ProjectCx};
    ///
    /// /// Every `list[i]` where nobody looked if there are so many.
    /// fn unchecked<'a>(cx: &ProjectCx<'a>) -> Vec<Code<'a>> {
    ///     let maximums = cx.maximums();
    ///     cx.find(|code| match *code.kind() {
    ///         Kind::Index { of, index } => {
    ///             let (list, index) = (code.at(of), code.at(index));
    ///             let mut known = maximums.iter().filter(|one| one.uses().contains(&index));
    ///             index.number().is_none() && !known.any(|one| one.fits_in(list))
    ///         }
    ///         _ => false,
    ///     })
    /// }
    /// ```
    pub fn fits_in(&self, list: Code<'a>) -> bool {
        ListLength::of(list, &[".len()"], list)
            .is_some_and(|name| self.0.fits_in.contains(&KeptName::of(&name.real_name)))
    }

    /// Whether the maximum is written in the code, such as `100`, `MAX` or `2 * MAX`. If not, it
    /// can be another number that somebody sent, as in `if count > header.total`. The `N` of
    /// `fn read<const N: usize>()` counts as written, since nobody can send it.
    ///
    /// It is also `false` for `count` after `if count * 4 > MAX`, or with a `+` or a `<<`, if we
    /// know that this can be too large for the type of `count`. A release build starts again at
    /// zero then, and a huge `count` gets through. That does not happen with
    /// `count.checked_mul(4)` or `count.saturating_mul(4)`, or for a `u32` with
    /// `u64::from(count) * 4`.
    pub fn is_constant(&self) -> bool {
        self.0.says.is_constant
    }

    /// Whether the maximum is, or can be, more than 1 GB, such as `u32::MAX` or
    /// `usize::MAX / size_of::<Item>()`. This also says yes for the `count` after
    /// `if count >> 32 != 0 { return; }`. It makes sure that `count as u32` is fine, but not that
    /// there is enough memory. [`ProjectCx::limited_numbers`] leaves these out.
    pub fn is_huge(&self) -> bool {
        self.0.says.is_huge
    }

    /// Whether the number has a sign, and nothing makes sure that it is not less than zero. Then
    /// it has a maximum, but `-1 as usize` is huge. It is `false` if nobody wrote the type down.
    pub fn can_be_negative(&self) -> bool {
        self.0.says.can_be_negative
    }
}

impl<'a> Minimum<'a> {
    /// The code that makes sure of it, as for [`Maximum::check`].
    pub fn check(&self) -> Code<'a> {
        self.0.check
    }

    /// What the number is never smaller than, such as `MIN`. For `a.max(b)`, that is both. Empty
    /// if nobody can say that, as after `if count + 8 < MIN { return; }`. It is also empty after
    /// `if count == 0 { return; }`, which only [`Minimum::is_not_zero`] and [`Minimum::number`]
    /// know.
    pub fn by(&self) -> &[Code<'a>] {
        self.0.by()
    }

    /// The smallest number that it can be, if we know it. It is 1 after
    /// `if count == 0 { return; }`, and 3 after `if names.len() <= 2 { return; }`.
    ///
    /// For an `i32` that is not zero, this is `None`, because it can be less than that. It is
    /// the same if we do not know the type.
    pub fn number(&self) -> Option<u128> {
        self.0.says.number
    }

    /// Whether the number is surely not zero, so that something can be divided by it.
    pub fn is_not_zero(&self) -> bool {
        self.0.says.is_not_zero
    }

    /// Every place where the number has this minimum, as for [`Maximum::uses`].
    pub fn uses(&self) -> &[Code<'a>] {
        &self.0.uses
    }

    /// If the number says how long a text or a list is, every place where that is not shorter.
    /// After `if names.is_empty() { return; }`, these are the uses of `names`, so there is a
    /// `names[0]`. Empty for all other numbers.
    pub fn lists(&self) -> &[Code<'a>] {
        &self.0.lists
    }
}

impl<'a> ProjectCx<'a> {
    /// Every place where the code makes sure that a number is not larger than something else:
    ///
    /// - `if count > MAX { return Err(..) }`, also with `assert!`, `ensure!`,
    ///   `(1..=MAX).contains(&count)`, or `let is_small = count <= MAX;` before it
    /// - `match count { 0..=100 => .., _ => return }`, and `match` with `n if n > MAX => return`
    /// - `if count.checked_add(more).is_none_or(|all| all > MAX) { return }`, for both numbers
    /// - `count <= MAX && load(count)` and `(count <= MAX).then(|| load(count))`
    /// - `if count > MAX { count = MAX }`, `count.min(MAX)`, `count.clamp(1, MAX)` and
    ///   `count % MAX`
    /// - `for i in 0..names.len()` and `(0..names.len()).map(|i| ..)`, for the `i`
    /// - `check(count)?`, `if !is_small(count) { return }` and the like, for a function of the
    ///   project that does this
    /// - `wanted.filter(|&count| count <= MAX)`, for all that this gives
    /// - `&data[..count]`, which stops the program if there is less data
    /// - `for (i, row) in rows.iter().enumerate()` and `rows.iter().position(..)`
    /// - `if count > MAX { 10 } else { count }` and a `match`, if each branch has a maximum
    /// - `check(count).unwrap_or(10)`, `wanted.map_or(10, |count| count.min(100))` and
    ///   `count.min(100).max(1)`, if that is so for both numbers
    /// - `let size = check(count)?`, for a function of the project that gives such a number back
    /// - an input of a private function, if every call gives a number with a maximum. There can be
    ///   up to 20 calls, and a number can go through three functions
    ///
    /// A variable that gets such a number has the maximum too, as in
    /// `let size = count.min(left);`. The number can also be a field such as `row.size`, or an item
    /// such as `sizes[0]`, as long as nothing changes the list.
    ///
    /// A maximum that nobody uses later is not in the list, such as the one in
    /// `if count > MAX { return; }` at the end of a function. To find checks, look for the code
    /// with [`ProjectCx::find`].
    ///
    /// The maximum ends where something can change the number. For a `page` that is `mut` or a
    /// `&mut`, that is also so after `page.refill()`, if we do not know what that does.
    ///
    /// This does not know a maximum that the type has, as for a `u8`, or what is limited after a
    /// `match` where several arms go on and each has another range. A check with a `#[cfg(..)]` of
    /// its own only counts for the code in it.
    ///
    /// A number that gets smaller keeps its maximum, as after `count -= 1`. For a `u64` that was
    /// zero, a release build gives a huge number there. But all of `count - 1` only has the maximum if
    /// the count is surely not zero.
    ///
    /// Take this and [`ProjectCx::minimums`] to find out whether a number is fine, because they
    /// know functions, variables and arithmetic. For how a value was compared in one place, also
    /// with `!=` or in a rule for one file, there is [`Code::comparisons`].
    ///
    /// ```
    /// use zeroday_sdk::{Code, Kind, Maximum, ProjectCx};
    ///
    /// /// Every `count as u32` that can cut something off.
    /// fn cut_numbers<'a>(cx: &ProjectCx<'a>) -> Vec<Code<'a>> {
    ///     let mut all = cx.maximums();
    ///     let fits = |number| number <= u128::from(u32::MAX);
    ///     all.retain(|maximum| maximum.number().is_some_and(fits));
    ///     let small: Vec<Code> = all.iter().flat_map(Maximum::uses).copied().collect();
    ///     cx.find(|code| match *code.kind() {
    ///         Kind::Cast { value, ty } => {
    ///             code.at(ty).name() == "u32" && !small.contains(&code.at(value))
    ///         }
    ///         _ => false,
    ///     })
    /// }
    /// ```
    ///
    /// For [`Taint::cleaned_by`](crate::Taint::cleaned_by), [`ProjectCx::limited_numbers`] is
    /// shorter. [`ProjectCx::minimums`] is the same for the other end.
    ///
    /// # Panics
    ///
    /// For [`FileCx::project`](crate::FileCx::project), since that would look at all of them for
    /// each file.
    pub fn maximums(self) -> Vec<Maximum<'a>> {
        self.assert_whole("maximums");
        self.known_numbers(true).map(Maximum).collect()
    }

    /// Every place where the code makes sure that a number is not smaller than something else, or
    /// that it is not zero. That is the same code as for [`ProjectCx::maximums`], and it also
    /// knows these:
    ///
    /// - `if count == 0 { return Err(..) }`, also with `assert_ne!` or `match count { 0 => ..`
    /// - `if names.is_empty() { return Err(..) }`, for `names.len()`
    /// - `if count == 0 { count = 1 }`, `count.max(1)` and `names.len() + 1`
    /// - `for i in 0..count`, where the `count` is at least 1 in the loop
    /// - `assert!(N > 0)`, for a `const N: usize` of the function
    ///
    /// Every comparison is in both lists. After `if size > left { return; }`, there is a
    /// [`Maximum`] for the `size` and a [`Minimum`] for `left`.
    ///
    /// This does not know a minimum that the type has, as for a `NonZeroU32`. A number that gets
    /// larger keeps its minimum, as after `count += 1`. If that is too large for the type, a
    /// release build starts again at zero there. A `u64` also keeps it in `count as usize`, although
    /// `1 << 32` is zero there on a system with 32 bits.
    ///
    /// ```
    /// use zeroday_sdk::{Code, Kind, Minimum, ProjectCx};
    ///
    /// /// Every `total / count` where the count can be zero, as far as we know.
    /// fn risky_divisions<'a>(cx: &ProjectCx<'a>) -> Vec<Code<'a>> {
    ///     let mut all = cx.minimums();
    ///     all.retain(Minimum::is_not_zero);
    ///     let fine: Vec<Code> = all.iter().flat_map(Minimum::uses).copied().collect();
    ///     let can_be_zero = |number: Option<u128>| number.is_none_or(|number| number == 0);
    ///     cx.find(|code| match *code.kind() {
    ///         Kind::Binary { op, right, .. } if code.text_of(op) == "/" => {
    ///             let by = code.at(right).without_casts();
    ///             !fine.contains(&by) && by.possible_numbers().into_iter().any(can_be_zero)
    ///         }
    ///         _ => false,
    ///     })
    /// }
    /// ```
    ///
    /// [`Code::comparisons`] is for a single place, as [`ProjectCx::maximums`] says.
    ///
    /// # Panics
    ///
    /// For [`FileCx::project`](crate::FileCx::project), as [`ProjectCx::maximums`] does.
    pub fn minimums(self) -> Vec<Minimum<'a>> {
        self.assert_whole("minimums");
        self.known_numbers(false).map(Minimum).collect()
    }

    fn known_numbers(self, is_most: bool) -> impl Iterator<Item = Shared<'a>> {
        let find = || {
            let mut others = Others::default();
            let all = find_all(&self);
            all.iter()
                .map(|bound| FoundNumber::of(bound, &mut others))
                .collect()
        };
        let found = self.run.sources.known_numbers(find).iter();
        let found = found.filter(move |found| found.says.is_most == is_most);
        found.map(move |found| Shared::new(&self, found))
    }

    /// Every place where a number has a maximum that is written in the code. This makes data safe
    /// if it only does harm as a large number:
    ///
    /// ```
    /// use zeroday_sdk::{ProjectCx, Taint, method, value_of, web_request_params};
    ///
    /// /// A visitor can ask for all rows at once.
    /// fn endless_lists(cx: &ProjectCx) -> Taint {
    ///     Taint::new()
    ///         .source(web_request_params())
    ///         .sink(method("limit").arg(0))
    ///         // After `if count > 100 { return; }`, and in `count.min(MAX)`.
    ///         .cleaned_by(value_of(cx.limited_numbers()))
    /// }
    /// ```
    ///
    /// A maximum that is a variable or a field does not count, because somebody could have sent
    /// that too. Only something like `left.min(100)` does, since that is never more than 100. One of
    /// more than 1 GB does not count either, as [`Maximum::is_huge`] says, and neither does
    /// `if count * 4 > MAX`, if that can be too large for the type of `count`, as
    /// [`Maximum::is_constant`] says.
    /// [`ProjectCx::maximums`] has these, and says what counts at all. For how long a text or a
    /// list is, as in `if ids.len() > 100 { return; }`, there is [`ProjectCx::limited_texts`].
    ///
    /// A number such as an `i32` that can be less than zero is left out where it can get to
    /// something like `count as usize`, because `-1` is huge after that. After `count -= 1`, a
    /// `u64` still counts as limited, as [`ProjectCx::maximums`] says. If zero does harm there, look
    /// for the subtraction itself.
    pub fn limited_numbers(self) -> Vec<Code<'a>> {
        let reads = Reads::new(self);
        let is_safe = |says: Said, code: Code<'a>| {
            !says.is_signed || !reads.can_become_huge(code, says.can_be_negative)
        };
        let safe = self.limits().flat_map(|Maximum(known)| {
            let mut uses = known.uses;
            uses.retain(|&code| is_safe(known.says, code));
            uses
        });
        without_doubles(safe.collect())
    }

    /// Every place where a text or a list is not longer than a maximum that is written in the
    /// code. A list such as a `Vec` counts like a text, as after `if ids.len() > 100 { return; }`.
    /// This makes data safe if it only does harm when there is a lot of it:
    ///
    /// ```
    /// use zeroday_sdk::{ProjectCx, Taint, call, value_of, web_request_params};
    ///
    /// /// A long pattern of a visitor takes a lot of memory.
    /// fn long_patterns(cx: &ProjectCx) -> Taint {
    ///     Taint::new()
    ///         .source(web_request_params())
    ///         .sink(call("regex::Regex::new").arg(0))
    ///         // After `if pattern.len() > 200 { return; }`, and in `&pattern[..200]`.
    ///         .cleaned_by(value_of(cx.limited_texts()))
    /// }
    /// ```
    ///
    /// These are the [`Maximum::lists`] of [`ProjectCx::maximums`], so `check(&pattern)?` counts
    /// too if that function looks at the length. It does not matter whether somebody asks for
    /// `len()` or for `chars().count()`. The `len()` of a type of the project does not count,
    /// and neither does a maximum that somebody could have sent, or one of more than 1 GB. One
    /// from your settings, such as `self.max_count()`, does not count either. For that, take
    /// [`Maximum::lists`] of the maximums that you want.
    ///
    /// A list only counts if its items are small, such as the bytes in a `Vec<u8>`. That can also be
    /// a `bool`, a `Uuid`, a `[u8; 32]`, or an `Option` or a tuple of them, and both types of a map.
    /// Five texts can still be very long, so a short `Vec<String>` is not here, and neither is
    /// `text.lines().take(5)`. A type of yours, and one that we do not know, is not here either.
    ///
    /// It only says how much there is, and not what is in it. For a SQL command, a short text is
    /// as bad as a long one.
    pub fn limited_texts(self) -> Vec<Code<'a>> {
        let all = self.limits().flat_map(|maximum| maximum.0.lists);
        let mut all = without_doubles(all.collect());
        all.retain(|&code| has_small_items(code));
        all
    }

    /// Every maximum that is no danger for the memory.
    fn limits(self) -> impl Iterator<Item = Maximum<'a>> {
        let all = self.maximums().into_iter();
        all.filter(|maximum| maximum.is_constant() && !maximum.is_huge())
    }
}

fn without_doubles(mut codes: Vec<Code<'_>>) -> Vec<Code<'_>> {
    codes.sort_unstable_by_key(|code| code.place);
    codes.dedup();
    codes
}

fn find_all<'a>(cx: &ProjectCx<'a>) -> Vec<Bound<'a>> {
    let changes = Changes::default();
    between::all_bounds(promises::checked(cx, &changes), &changes)
}
