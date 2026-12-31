//! Everything that we know about the numbers of one function, with the places where that is so.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use zeroday_ast::Kind;

use super::between::KnownNumbers;
use super::checked::{Checked, own_code};
use super::checks::{Check, Region};
use super::copies::{Copied, Followed, What, followed};
use super::far::{End, Far};
use super::helpers::Limited;
use super::lists::{KeptName, Length};
use super::names::Name;
use super::others::Known;
use super::same::Same;
use super::values::{is_never_negative, is_signed, is_unsigned, is_value};
use crate::Code;
use crate::comparison::{ChangedIn, Harmful, Harmless};

/// So that strange code does not take forever. What is over this has no limit.
const MAX_USES: usize = 100_000;

/// If the same code says more than this, there can be several entries that say the same.
const MAX_PARTS: usize = 50;

/// The same for the variables that got a number before somebody checked it. The last ones count.
const MAX_COPIES: usize = 20;

/// A number that is not larger or not smaller than something else.
#[derive(Clone, Debug)]
pub(super) struct Bound<'a> {
    pub check: Code<'a>,
    /// What it was compared with.
    pub by: Vec<Code<'a>>,
    pub says: Says,
    pub is_signed: bool,
    /// Where the number is used.
    pub uses: Vec<Code<'a>>,
    /// The uses with a maximum that are surely not less than zero.
    pub not_negative: Vec<Code<'a>>,
    /// Where the text or list is used that has this length.
    pub lists: Vec<Code<'a>>,
    /// The length of each list that surely has an item with this index.
    pub fits_in: Vec<KeptName>,
}

/// What we know about a number in some places.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Says {
    pub end: End,
    /// Whether nothing that is not in `by` decides how large it can be.
    pub is_sure: bool,
    pub can_be_negative: bool,
    /// Whether `by` was another number at that time.
    pub is_by_changed: bool,
}

impl<'a> Bound<'a> {
    fn new(limited: &Limited<'a>, says: Says) -> Self {
        Bound {
            check: limited.check,
            by: limited.by.into_iter().collect(),
            says,
            is_signed: limited.is_signed,
            uses: Vec::new(),
            not_negative: Vec::new(),
            lists: Vec::new(),
            fits_in: Vec::new(),
        }
    }

    /// Whether this is another part of what the same code says, as for both sides of
    /// `a.min(b)`.
    fn is_part_of(&self, other: &Self) -> bool {
        let what = |one: &Self| {
            let Says { end, .. } = one.says;
            let kind = match end {
                End::Most(far) => (0, far.below()),
                End::Least(far) => (1, (far.is_above(), false)),
                End::NotZero => (2, (false, false)),
            };
            (
                kind,
                one.says.is_sure,
                one.says.can_be_negative,
                one.says.is_by_changed,
            )
        };
        self.check == other.check
            && what(self) == what(other)
            && self.uses == other.uses
            && self.lists == other.lists
    }
}

/// Looks for the places where the checks of a function say something.
struct Search<'c, 'a> {
    checked: &'c Checked<'a>,
    same: Same<'a>,
    /// Where each number is used.
    uses: HashMap<Name<'a>, Rc<Vec<Code<'a>>>>,
    /// The uses where a new variable gets the number, or something that is made from it.
    copies: HashMap<Name<'a>, Vec<Code<'a>>>,
    /// What we found out before, since many checks can be about one number. The first is whether
    /// a number surely has a sign, and whether it surely has none.
    signs: RefCell<HashMap<Code<'a>, [bool; 2]>>,
    next: RefCell<HashMap<(Code<'a>, What), Rc<Followed<'a>>>>,
    /// The smallest number that some code can be, if we know it already.
    least: HashMap<Code<'a>, u128>,
    /// How many places can still follow.
    left: usize,
    found: Vec<Bound<'a>>,
}

pub(super) fn bounds<'a>(
    checked: &Checked<'a>,
    changed: Rc<ChangedIn>,
    known_numbers: &mut KnownNumbers<'a>,
) -> Vec<Bound<'a>> {
    let mut uses: HashMap<Name, Vec<Code>> = HashMap::new();
    let mut copies: HashMap<Name, Vec<Code>> = HashMap::new();
    for code in own_code(checked.function).filter(|&code| is_value(code)) {
        let name = Name::of(code);
        if is_copied(code) {
            copies.entry(name.clone()).or_default().push(code);
        }
        uses.entry(name).or_default().push(code);
    }
    let uses = uses.into_iter();
    let mut search = Search {
        checked,
        same: Same::new(checked.function, changed),
        uses: uses.map(|(name, uses)| (name, Rc::new(uses))).collect(),
        copies,
        signs: RefCell::default(),
        next: RefCell::default(),
        least: HashMap::new(),
        left: MAX_USES,
        found: Vec::new(),
    };
    // To know that `count - 1` has the maximum too, we need the minimum first.
    for is_most in [false, true] {
        search.left = MAX_USES;
        let given = checked.given.iter();
        for limited in given.filter(|one| one.end.is_most() == is_most) {
            search.follow_given(limited);
        }
        let checks = checked.checks.iter().chain(&checked.from_callers);
        for check in checks.filter(|check| check.limited.end.is_most() == is_most) {
            search.follow(check);
        }
    }
    search.left = MAX_USES;
    let mut seen = 0;
    for code in known_numbers.sources(checked) {
        let new = search.found[seen..].iter();
        new.for_each(|bound| known_numbers.add(bound));
        seen = search.found.len();
        let given = known_numbers.of_source(checked.function, code);
        for limited in given.into_iter().flat_map(|given| given.limits(code)) {
            search.follow_given(&limited);
        }
    }
    let new = search.found[seen..].iter();
    new.for_each(|bound| known_numbers.add(bound));
    search.found
}

/// Whether a new variable gets a number, or something that has the same maximum or minimum.
fn is_copied(code: Code) -> bool {
    let most = What::Most {
        is_not_negative: true,
        number: Some(0),
    };
    let is_new = |copy: &Copied| !matches!(copy.variable.since.kind(), Kind::Assign { .. });
    [most, What::Least].into_iter().any(|what| {
        let followed = followed(code, what, None, |_| true);
        followed.copied.iter().any(is_new)
    })
}

impl<'a> Search<'_, 'a> {
    /// The same for something like `count.min(MAX)`.
    fn follow_given(&mut self, limited: &Limited<'a>) {
        let code = limited.number;
        let is_list = limited.parts_of_length > 0;
        let says = Says {
            end: limited.end,
            is_sure: limited.is_sure,
            can_be_negative: limited.is_signed && !limited.is_positive,
            is_by_changed: false,
        };
        let mut bound = Bound::new(limited, says);
        bound.fits_in = self.lengths_of(limited).that_fit(self, says, code);
        let places = if is_list {
            &mut bound.lists
        } else {
            &mut bound.uses
        };
        let region = Region::end_of(code);
        let followed = self.followed(limited, code, says, region);
        places.push(code);
        places.extend(&followed.made);
        if !is_list && self.is_surely_not_negative(limited, code, says, region) {
            bound.not_negative.clone_from(&bound.uses);
        }
        self.note_least(says, code);
        self.add(bound);
        for check in next(limited, says, &followed) {
            self.follow(&check);
        }
    }

    /// Finds everything that a check says something about, also through variables.
    fn follow(&mut self, check: &Check<'a>) {
        if self.left == 0 {
            return;
        }
        // The same variable can have several uses that lead to the next one.
        let mut seen = HashSet::new();
        let mut todo = self.places_of(check);
        while let Some(check) = todo.pop()
            && self.left > 0
        {
            if seen.insert((check.limited.number, check.region.start)) {
                self.left -= 1;
                todo.extend(self.places_of(&check));
            }
        }
    }

    /// Adds what a check says, and gives the same for every variable that gets such a number.
    fn places_of(&mut self, check: &Check<'a>) -> Vec<Check<'a>> {
        let mut found: BTreeMap<(Says, Vec<KeptName>), Bound> = BTreeMap::new();
        let mut todo = Vec::new();
        let by = self.changes_of_by(&check.limited);
        let lengths = self.lengths_of(&check.limited);
        for known in check.limited.names() {
            let harmless = known.harmless();
            let changes = self.same.changes(&known.name, harmless);
            if !check.limited.is_untouched(&changes) {
                continue;
            }
            let since = known.since.unwrap_or(check.limited.since);
            // `100 - 200` is still at most 100, but `(100 - 200) as usize` is huge.
            let signs = known
                .is_positive
                .then(|| self.same.changes(&known.name, Harmless::Nothing));
            let list = known.name.without_length(known.parts_of_length);
            let names = [(Some(&known.name), false), (list.as_ref(), true)];
            for (name, is_list) in names {
                let Some(all) = name.and_then(|name| self.uses.get(name)) else {
                    continue;
                };
                let uses = (all, is_list);
                let uses = self.same.uses_since(&known.name, harmless, since, uses);
                let range = check.region.start..check.region.end();
                let uses = uses.iter().copied();
                let uses = uses.filter(|one| range.contains(&one.range().start));
                for one in uses.filter_map(|one| known.at(one)) {
                    self.left = self.left.saturating_sub(1);
                    let is_signed = self.has_sign(&known, one);
                    let is_same = |changes| self.same.is_same(changes, since, one);
                    let is_positive = signs.as_deref().is_some_and(is_same)
                        || known.cast_to.is_none()
                            && self.checked.is_not_negative(&known.name, one);
                    let by_since = check.limited.by_since;
                    let is_changed = |by: &Arc<_>| !self.same.is_same(by, by_since, one);
                    let says = Says {
                        end: match is_list && known.name.counts_characters() {
                            true => in_bytes(known.end),
                            false => known.end,
                        },
                        is_sure: known.is_sure,
                        can_be_negative: is_signed && !is_positive,
                        is_by_changed: check.limited.is_by_changed || by.iter().any(is_changed),
                    };
                    let fits_in = lengths.that_fit(self, says, one);
                    let bound = found.entry((says, fits_in.clone()));
                    let bound = bound.or_insert_with(|| Bound {
                        fits_in,
                        ..Bound::new(&check.limited, says)
                    });
                    let places = if is_list {
                        &mut bound.lists
                    } else {
                        &mut bound.uses
                    };
                    let limited = Limited {
                        parts_of_length: if is_list { 1 } else { 0 },
                        is_signed,
                        is_positive,
                        ..check.limited.clone()
                    };
                    if !is_list {
                        self.note_least(says, one);
                    }
                    let region = Region::end_of(one);
                    let followed = self.followed(&limited, one, says, region);
                    places.push(one);
                    places.extend(&followed.made);
                    if !is_list && self.is_surely_not_negative(&limited, one, says, region) {
                        bound.not_negative.push(one);
                        bound.not_negative.extend(&followed.made);
                    }
                    todo.extend(next(&limited, says, &followed));
                }
            }
            todo.extend(self.earlier_copies(check, &known));
        }
        for mut bound in found.into_values() {
            for places in [&mut bound.uses, &mut bound.lists] {
                places.sort_unstable_by_key(|code| (code.range().start, code.range().end));
                places.dedup();
            }
            self.add(bound);
        }
        todo
    }

    fn add(&mut self, bound: Bound<'a>) {
        let same_check = self.found.iter_mut().rev().take(MAX_PARTS);
        let mut same_check = same_check.take_while(|one| one.check == bound.check);
        match same_check.find(|one| one.is_part_of(&bound)) {
            Some(one) => one.add(bound),
            None => self.found.push(bound),
        }
    }

    /// Everything after that the number is another one that the check compared with. From there on,
    /// `count <= left` says nothing about `left`.
    fn changes_of_by(&self, limited: &Limited<'a>) -> Vec<Arc<Harmful>> {
        let harmless = match limited.end {
            End::Most(_) => Harmless::Larger { surely: false },
            End::Least(_) | End::NotZero => Harmless::Smaller { surely: false },
        };
        let mut changes = Vec::new();
        if let Some(length) = &limited.by_length {
            changes.push(self.same.changes(&length.name, harmless));
        } else if let Some(by) = limited.by {
            // The `names` of a `names.len()` is not a part of its own.
            let mut end = 0;
            let parts = by.inside().filter(|&part| {
                let is_new = is_value(part) && part.range().start >= end;
                if is_new {
                    end = part.range().end;
                }
                is_new
            });
            changes.extend(parts.map(|part| {
                // In `left - size`, a larger `size` makes all of it smaller.
                let is_all = part == by.without_casts();
                let harmless = if is_all { harmless } else { Harmless::Nothing };
                self.same.changes(&Name::of(part), harmless)
            }));
        }
        changes.retain(|changes| !changes.never());
        changes
    }

    fn lengths_of(&self, limited: &Limited<'a>) -> Lengths<'a> {
        let lengths = limited.lengths().into_iter().map(|length| {
            let changes = [&length.name, &length.real_name].map(|name| {
                let harmless = Harmless::Larger { surely: false };
                self.same.changes(name, harmless)
            });
            (KeptName::of(&length.real_name), length, changes)
        });
        Lengths(lengths.collect())
    }

    /// Whether we know that a number has a sign, and whether we know that it has none.
    fn signs(&self, number: Code<'a>) -> [bool; 2] {
        let known = self.signs.borrow().get(&number).copied();
        known.unwrap_or_else(|| {
            let signs = [is_signed(number), is_unsigned(number)];
            self.signs.borrow_mut().insert(number, signs);
            signs
        })
    }

    /// Whether something with this maximum can be less than zero, as long as nobody checks that. In
    /// `let left: i64 = count;`, the type is only there for the second one.
    fn has_sign(&self, known: &Known<'a>, at: Code<'a>) -> bool {
        known.end.is_most() && (known.is_signed || self.signs(at)[0])
    }

    fn note_least(&mut self, says: Says, code: Code<'a>) {
        if let End::Least(Far {
            number: Some(number),
            ..
        }) = says.end
        {
            let least = self.least.entry(code).or_default();
            *least = number.max(*least);
        }
    }

    /// What some code with this maximum or minimum goes on to. It is for a region.
    fn followed(
        &self,
        limited: &Limited<'a>,
        code: Code<'a>,
        says: Says,
        region: Region<'a>,
    ) -> Rc<Followed<'a>> {
        let what = match says.end {
            end if limited.parts_of_length > 0 => What::List {
                is_most: end.is_most(),
            },
            End::Most(far) => What::Most {
                is_not_negative: self.starts_not_negative(limited, code, says, region),
                number: far.number.filter(|_| says.is_sure),
            },
            End::Least(_) => What::Least,
            End::NotZero => What::NotZero,
        };
        let is_not_negative = |other: Code<'a>| {
            is_never_negative(other) || self.checked.is_not_negative(&Name::of(other), other)
        };
        let mut known = self.next.borrow_mut();
        let least = self.least.get(&code).copied();
        let found = known
            .entry((code, what))
            .or_insert_with(|| Rc::new(followed(code, what, least, is_not_negative)));
        Rc::clone(found)
    }

    fn is_surely_not_negative(
        &self,
        limited: &Limited<'a>,
        code: Code<'a>,
        says: Says,
        region: Region<'a>,
    ) -> bool {
        says.end.is_most() && self.starts_not_negative(limited, code, says, region)
    }

    /// Whether a number that has this maximum is surely not less than zero, also if nobody wrote its
    /// type down.
    fn starts_not_negative(
        &self,
        limited: &Limited<'a>,
        code: Code<'a>,
        says: Says,
        region: Region<'a>,
    ) -> bool {
        match self.signs(code) {
            [true, _] => !says.can_be_negative,
            [_, true] => true,
            _ => {
                limited.is_positive && !says.can_be_negative
                    || self
                        .checked
                        .is_not_negative_in(&Name::of(code), code, region)
            }
        }
    }

    /// The same check for the `size` in
    /// `let size = names.len(); if names.is_empty() { return; }`.
    fn earlier_copies(&self, check: &Check<'a>, known: &Known<'a>) -> Vec<Check<'a>> {
        if known.cast_to.is_some() {
            return Vec::new();
        }
        let copies = self.copies.get(&known.name).into_iter().flatten();
        let start = check.region.start;
        let copies = copies.filter(|copy| copy.range().start < start);
        let checks = copies.rev().take(MAX_COPIES).flat_map(|&copy| {
            // The number has to be the same from there on.
            let changes = self.same.changes(&known.name, Harmless::Nothing);
            let since = known.since.unwrap_or(check.limited.since);
            if !self.same.is_same(&changes, copy, since) {
                return Vec::new();
            }
            let is_signed = self.has_sign(known, copy);
            let checked = self.checked;
            let is_positive =
                known.is_positive || checked.is_not_negative_in(&known.name, copy, check.region);
            let says = Says {
                end: known.end,
                is_sure: known.is_sure,
                can_be_negative: is_signed && !is_positive,
                is_by_changed: check.limited.is_by_changed,
            };
            let limited = Limited {
                parts_of_length: 0,
                is_signed,
                is_positive,
                ..check.limited.clone()
            };
            let followed = self.followed(&limited, copy, says, check.region);
            let next = next(&limited, says, &followed).into_iter();
            let next = next.filter(|next| next.region.start <= start && start < next.region.end());
            let next = next.map(|next| Check {
                region: check.region,
                ..next
            });
            next.collect()
        });
        checks.collect()
    }
}

/// The lists that a number is compared with, and what can make them shorter.
struct Lengths<'a>(Vec<(KeptName, Length<'a>, [Arc<Harmful>; 2])>);

impl<'a> Lengths<'a> {
    /// The ones that surely have an item with the index `at`.
    fn that_fit(&self, search: &Search<'_, 'a>, says: Says, at: Code<'a>) -> Vec<KeptName> {
        let End::Most(far) = says.end else {
            return Vec::new();
        };
        let (is_by, is_less) = far.below();
        let fits = self.0.iter().filter(|(_, length, changes)| {
            let mut changes = changes.iter();
            is_by
                && says.is_sure
                && (is_less || length.is_more)
                && changes.all(|changes| search.same.is_same(changes, length.since, at))
        });
        fits.map(|(name, ..)| name.clone()).collect()
    }
}

/// The same check for each variable that gets a number.
fn next<'a>(limited: &Limited<'a>, says: Says, followed: &Followed<'a>) -> Vec<Check<'a>> {
    let checks = followed.copied.iter().map(|copy| {
        let is_not_negative = match copy.what {
            What::Most {
                is_not_negative, ..
            } => is_not_negative,
            _ => false,
        };
        let limited = Limited {
            number: copy.variable.code,
            field: match copy.what {
                What::List { .. } => vec![".len()"],
                _ => Vec::new(),
            },
            end: match copy.what {
                What::NotZero => End::NotZero,
                _ => says.end,
            },
            is_sure: says.is_sure,
            is_signed: copy.is_signed.unwrap_or(limited.is_signed) && says.end.is_most(),
            is_positive: is_not_negative,
            is_by_changed: says.is_by_changed,
            is_copy: true,
            since: copy.variable.since,
            untouched: None,
            ..limited.clone()
        };
        Check {
            limited,
            region: copy.variable.region,
        }
    });
    checks.collect()
}

/// The maximum of a text in bytes, if this is for its characters.
fn in_bytes(end: End) -> End {
    match end {
        End::Most(far) => End::Most(far.times(4)),
        _ => end,
    }
}

impl<'a> Bound<'a> {
    /// Adds the other side of `a.min(b)`.
    fn add(&mut self, other: Bound<'a>) {
        self.by.extend(other.by);
        self.not_negative.extend(other.not_negative);
        self.fits_in.extend(other.fits_in);
        self.says.end = match (self.says.end, other.says.end) {
            (End::Most(far), End::Most(other)) => End::Most(far.closer(other, u128::min)),
            (End::Least(far), End::Least(other)) => End::Least(far.closer(other, u128::max)),
            (end, _) => end,
        };
    }
}
