//! Finds numbers that have a maximum, as after `if count > MAX { return Err(..) }`.

mod arms;
mod changes;
mod checked;
mod checks;
mod helpers;
mod names;
mod promises;
mod ranges;
mod signs;
mod smaller;
mod uses;
mod values;

use zeroday_ast::Place;

use crate::{Code, ProjectCx};
use changes::Changes;
pub(crate) use changes::changes_of;
use signs::Reads;
use values::is_fixed;

/// A number that cannot be larger than something else. [`ProjectCx::maximums`] finds them.
#[derive(Clone, Debug)]
pub struct Maximum<'a> {
    check: Code<'a>,
    by: Vec<Code<'a>>,
    uses: Vec<Code<'a>>,
    /// Whether the number has a sign, as far as we know.
    is_signed: bool,
    can_be_negative: bool,
    /// Whether nothing that is not in `by` decides how large it can be.
    is_sure: bool,
}

/// The same without a link to the project, so that all rules can share it.
pub(crate) struct FoundMaximum {
    check: Place,
    by: Vec<Place>,
    uses: Vec<Place>,
    is_signed: bool,
    can_be_negative: bool,
    is_sure: bool,
}

impl FoundMaximum {
    fn of(maximum: &Maximum) -> Self {
        let places = |codes: &[Code]| codes.iter().map(|code| code.place).collect();
        FoundMaximum {
            check: maximum.check.place,
            by: places(&maximum.by),
            uses: places(&maximum.uses),
            is_signed: maximum.is_signed,
            can_be_negative: maximum.can_be_negative,
            is_sure: maximum.is_sure,
        }
    }
}

impl<'a> Maximum<'a> {
    fn new(cx: &ProjectCx<'a>, found: &FoundMaximum) -> Self {
        let code = |&place: &Place| Code::new(cx.run, place);
        Maximum {
            check: code(&found.check),
            by: found.by.iter().map(code).collect(),
            uses: found.uses.iter().map(code).collect(),
            is_signed: found.is_signed,
            can_be_negative: found.can_be_negative,
            is_sure: found.is_sure,
        }
    }

    /// The code that makes sure of it. That is the comparison in `if count > MAX { return; }`,
    /// all of `count.min(MAX)`, or the call if a function of the project does it, as in
    /// `check(count)?`.
    pub fn check(&self) -> Code<'a> {
        self.check
    }

    /// What the number cannot be larger than, such as `MAX`. For `a.min(b)`, that is both.
    /// Empty if it is how much data there is, because `&data[..count]` stops the program if
    /// there is less.
    pub fn by(&self) -> &[Code<'a>] {
        &self.by
    }

    /// Every place where the number has this maximum, from top to bottom. After
    /// `let size = count * 4; if size > MAX { return; }`, these are the uses of `size` and of
    /// `count`. For `count.min(MAX)`, it is all of that.
    pub fn uses(&self) -> &[Code<'a>] {
        &self.uses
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
        self.is_sure && self.by.iter().any(|&by| is_fixed(by))
    }

    /// Whether the number has a sign, and nothing makes sure that it is not less than zero. Then
    /// it has a maximum, but `-1 as usize` is huge. It is `false` if nobody wrote the type down.
    pub fn can_be_negative(&self) -> bool {
        self.can_be_negative
    }
}

impl<'a> ProjectCx<'a> {
    /// Every place where the code makes sure that a number is not larger than something else:
    ///
    /// - `if count > MAX { return Err(..) }`, also with `assert!`, `ensure!`,
    ///   `(1..=MAX).contains(&count)`, or `let is_small = count <= MAX;` before it
    /// - `match count { 0..=100 => .., _ => return }`, and `match` with `n if n > MAX => return`
    /// - `if count > MAX { count = MAX }`, `count.min(MAX)`, `count.clamp(1, MAX)` and
    ///   `count % MAX`
    /// - `check(count)?`, `if !is_small(count) { return }` and the like, for a function of the
    ///   project that does this
    /// - `wanted.filter(|&count| count <= MAX)`, for all that this gives
    /// - `&data[..count]`, which stops the program if there is less data
    ///
    /// More than 1 GB, such as `u32::MAX`, is no maximum. That is also so for `count` after
    /// `if count >> 32 != 0 { return; }` or `if count / GB > MAX { return; }`. It also does not
    /// know a maximum that the type has, as for a `u8`, or what is limited after a `match` where several arms go on
    /// and each has another range. A check with a `#[cfg(..)]` of its own only counts for the code
    /// in it.
    ///
    /// A number that gets smaller keeps its maximum, as after `count -= 1` or in `count - 1`. For
    /// a `u64` that was zero, a release build gives a huge number there.
    ///
    /// ```
    /// use zeroday_sdk::{Code, Maximum, ProjectCx};
    ///
    /// /// Where a number is surely at most 1000.
    /// fn small_numbers<'a>(cx: &ProjectCx<'a>) -> Vec<Code<'a>> {
    ///     let is_small = |by: &Code| by.number().is_some_and(|number| number <= 1000);
    ///     let mut all = cx.maximums();
    ///     all.retain(|maximum| maximum.is_constant() && maximum.by().iter().any(is_small));
    ///     all.iter().flat_map(Maximum::uses).copied().collect()
    /// }
    /// ```
    ///
    /// For [`Taint::cleaned_by`], [`ProjectCx::limited_numbers`] is shorter.
    ///
    /// # Panics
    ///
    /// For [`FileCx::project`](crate::FileCx::project), since that would look at all of them for
    /// each file.
    pub fn maximums(self) -> Vec<Maximum<'a>> {
        self.assert_whole("maximums");
        let find = || find_all(&self).iter().map(FoundMaximum::of).collect();
        let found = self.run.sources.maximums(find).iter();
        found.map(|found| Maximum::new(&self, found)).collect()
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
    /// that too. Neither does `if count * 4 > MAX`, if that can be too large for the type of
    /// `count`, as [`Maximum::is_constant`] says. [`ProjectCx::maximums`] has these, and says what
    /// counts at all.
    ///
    /// A number such as an `i32` that can be less than zero is left out where it can get to
    /// something like `count as usize`, because `-1` is huge after that. For a `u64`, `count - 1`
    /// still counts as limited, as [`ProjectCx::maximums`] says. If zero does harm there, look for
    /// the subtraction itself.
    pub fn limited_numbers(self) -> Vec<Code<'a>> {
        let reads = Reads::new(self);
        let is_safe = |maximum: &Maximum<'a>, code: Code<'a>| {
            !maximum.is_signed || !reads.can_become_huge(code, maximum.can_be_negative)
        };
        let all = self.maximums().into_iter().filter(Maximum::is_constant);
        let safe = all.flat_map(|maximum| {
            let mut uses = maximum.uses.clone();
            uses.retain(|&code| is_safe(&maximum, code));
            uses
        });
        let mut safe: Vec<Code> = safe.collect();
        safe.sort_unstable_by_key(|code| code.place);
        safe.dedup();
        safe
    }
}

fn find_all<'a>(cx: &ProjectCx<'a>) -> Vec<Maximum<'a>> {
    let changes = Changes::default();
    let mut all: Vec<Maximum> = promises::checked(cx, &changes)
        .iter()
        .flat_map(|function| function.maximums(&changes))
        .collect();
    all.retain_mut(|maximum| {
        let is_data = maximum.by.is_empty();
        maximum.by.retain(|by| !by.is_huge());
        is_data || !maximum.by.is_empty()
    });
    all
}
