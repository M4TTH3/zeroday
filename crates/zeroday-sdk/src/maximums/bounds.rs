//! Everything that we know about the numbers of one function, with the places where that is so.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use super::changes::{ChangesIn, Effect};
use super::checked::{Checked, end_of, own_code};
use super::checks::Check;
use super::copies::{Copied, What, copied};
use super::far::End;
use super::helpers::Limited;
use super::names::Name;
use super::others::Known;
use super::values::{is_signed, is_unsigned, is_value};
use crate::Code;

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
    /// Where the text or list is used that has this length.
    pub lists: Vec<Code<'a>>,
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
            lists: Vec::new(),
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
    changes: ChangesIn<'a>,
    /// Where each number is used.
    uses: HashMap<Name<'a>, Vec<Code<'a>>>,
    /// The variables that are the same number as another one, by the name of that.
    copies: HashMap<Name<'a>, Vec<Copied<'a>>>,
    /// What we found out before, since many checks can be about one number. The first is whether
    /// a number surely has a sign, and whether it surely has none.
    signs: RefCell<HashMap<Code<'a>, [bool; 2]>>,
    next: RefCell<HashMap<(Code<'a>, What), Option<Copied<'a>>>>,
    /// How many places can still follow.
    left: usize,
    found: Vec<Bound<'a>>,
}

pub(super) fn bounds<'a>(checked: &Checked<'a>, changes: ChangesIn<'a>) -> Vec<Bound<'a>> {
    let mut search = Search {
        checked,
        changes,
        uses: HashMap::new(),
        copies: HashMap::new(),
        signs: RefCell::default(),
        next: RefCell::default(),
        left: MAX_USES,
        found: Vec::new(),
    };
    for code in own_code(checked.function).filter(|&code| is_value(code)) {
        let name = Name::of(code);
        let copy = copied(code, What::Least).filter(|copy| copy.is_same && copy.target.is_none());
        if let Some(copy) = copy {
            search.copies.entry(name.clone()).or_default().push(copy);
        }
        search.uses.entry(name).or_default().push(code);
    }
    for is_most in [true, false] {
        search.left = MAX_USES;
        let given = checked.given.iter();
        for limited in given.filter(|one| one.end.is_most() == is_most) {
            search.follow_given(limited);
        }
        let checks = checked.checks.iter();
        for check in checks.filter(|check| check.limited.end.is_most() == is_most) {
            search.follow(check);
        }
    }
    search.found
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
        let places = if is_list {
            &mut bound.lists
        } else {
            &mut bound.uses
        };
        places.push(code);
        self.add(bound);
        if let Some(check) = self.next(limited, code, says) {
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
        let mut found: BTreeMap<Says, Bound> = BTreeMap::new();
        let mut next = Vec::new();
        let by_end = self.end_of_by(check);
        for known in check.limited.names() {
            let Some(part) = self.part(check, &known) else {
                continue;
            };
            let list = known.name.without_length(known.parts_of_length);
            let names = [(Some(&known.name), false), (list.as_ref(), true)];
            for (name, is_list) in names {
                let all = name.and_then(|name| self.uses.get(name));
                let all = all.into_iter().flatten().copied();
                let all = all.filter(|one| part.range.contains(&one.range().start));
                for one in all.collect::<Vec<_>>() {
                    self.left = self.left.saturating_sub(1);
                    let at = one.range().start;
                    let is_by_changed = check.limited.is_by_changed || at >= by_end;
                    let says = Says {
                        end: known.end,
                        is_sure: known.is_sure,
                        can_be_negative: self.can_be_negative(check, &part, at),
                        is_by_changed,
                    };
                    let bound = found.entry(says);
                    let bound = bound.or_insert_with(|| Bound::new(&check.limited, says));
                    let places = if is_list {
                        &mut bound.lists
                    } else {
                        &mut bound.uses
                    };
                    places.push(one);
                    let limited = Limited {
                        parts_of_length: if is_list { 1 } else { 0 },
                        ..check.limited.clone()
                    };
                    next.extend(self.next(&limited, one, says));
                }
            }
            next.extend(self.earlier_copies(check, &known));
        }
        for mut bound in found.into_values() {
            for places in [&mut bound.uses, &mut bound.lists] {
                places.sort_unstable_by_key(|code| code.range().start);
            }
            self.add(bound);
        }
        next
    }

    fn add(&mut self, bound: Bound<'a>) {
        let same_check = self.found.iter_mut().rev().take(MAX_PARTS);
        let mut same_check = same_check.take_while(|one| one.check == bound.check);
        match same_check.find(|one| one.is_part_of(&bound)) {
            Some(one) => one.add(bound),
            None => self.found.push(bound),
        }
    }

    /// Where a check says something about one of the numbers.
    fn part(&self, check: &Check<'a>, known: &Known<'a>) -> Option<Part> {
        let mut check = check.clone();
        let between = &mut check.limited.between;
        between.start = known
            .since
            .map_or(between.start, |since| since.min(between.start));
        let harmless = harmless(known.end, || self.signs(check.limited.number)[0]);
        let end = end_of(&check, &known.name, &self.changes, harmless)?;
        // After `let all = n * 4; if all < 0 { return; }`, `n -= 1` does not change `all`.
        let is_own = known.name == check.limited.name() && !check.limited.is_positive;
        let same_sign = match is_own {
            true => Some(end),
            false => end_of(&check, &known.name, &self.changes, Some(Effect::Written)),
        };
        Some(Part {
            range: check.region.start..end,
            same_sign: same_sign.unwrap_or(0),
        })
    }

    fn signs(&self, number: Code<'a>) -> [bool; 2] {
        let known = self.signs.borrow().get(&number).copied();
        known.unwrap_or_else(|| {
            let signs = [is_signed(number), is_unsigned(number)];
            self.signs.borrow_mut().insert(number, signs);
            signs
        })
    }

    fn can_be_negative(&self, check: &Check<'a>, part: &Part, at: usize) -> bool {
        self.checked.can_be_negative(&check.limited, at)
            || check.limited.is_signed && at >= part.same_sign
    }

    /// Where the number is another one that the check compared with. From there on,
    /// `count <= left` says nothing about `left`.
    fn end_of_by(&self, check: &Check<'a>) -> usize {
        let Some(by) = check.limited.by else {
            return usize::MAX;
        };
        let harmless = match check.limited.end {
            End::Most(_) => self.signs(by)[1].then_some(Effect::Larger),
            End::Least(_) | End::NotZero => Some(Effect::Smaller),
        };
        let parts = by.inside().filter(|&part| is_value(part));
        let ends = parts.map(|part| {
            // In `left - size`, a larger `size` makes all of it smaller.
            let harmless = harmless.filter(|_| part == by.without_casts());
            let name = Name::of(part);
            let end = end_of(check, &name, &self.changes, harmless);
            let is_over = |&end: &usize| end < check.region.end();
            end.map_or(0, |end| Some(end).filter(is_over).unwrap_or(usize::MAX))
        });
        ends.min().unwrap_or(usize::MAX)
    }

    /// The same check for the variable that gets this number.
    fn next(&self, limited: &Limited<'a>, code: Code<'a>, says: Says) -> Option<Check<'a>> {
        let what = match limited.parts_of_length {
            0 => What::of(says.end, says.can_be_negative),
            _ => What::List,
        };
        let mut known = self.next.borrow_mut();
        let copy = (*known
            .entry((code, what))
            .or_insert_with(|| copied(code, what)))?;
        // In `left = count.min(left - 1)`, it is compared with what was there before.
        let is_by_changed = || {
            let (target, by) = (Name::of(copy.target?), limited.by?);
            let mut parts = by.inside().filter(|&part| is_value(part));
            Some(parts.any(|part| Name::of(part).is_same_variable(&target)))
        };
        let limited = Limited {
            number: copy.variable,
            field: match what {
                What::List => vec![".len()"],
                _ => Vec::new(),
            },
            end: says.end,
            is_sure: says.is_sure,
            is_positive: !says.can_be_negative,
            is_by_changed: says.is_by_changed || is_by_changed() == Some(true),
            is_copy: true,
            between: 0..0,
            ..limited.clone()
        };
        Some(Check {
            limited,
            region: copy.region,
            ways: Vec::new(),
        })
    }

    /// The same check for the `size` in
    /// `let size = names.len(); if names.is_empty() { return; }`.
    fn earlier_copies(&self, check: &Check<'a>, known: &Known<'a>) -> Vec<Check<'a>> {
        let copies = self.copies.get(&known.name).into_iter().flatten();
        let start = check.region.start;
        let copies = copies.filter(|copy| {
            copy.region.start <= check.limited.between.start.min(start) && start < copy.region.end()
        });
        let checks = copies.rev().take(MAX_COPIES).filter_map(|copy| {
            let since = known.since.unwrap_or(copy.region.start);
            let mut check = check.clone();
            check.limited.between.start = since.min(copy.region.start);
            // The number has to be the same from there on.
            end_of(&check, &known.name, &self.changes, None)?;
            check.limited = Limited {
                number: copy.variable,
                field: Vec::new(),
                parts_of_length: 0,
                is_copy: true,
                end: known.end,
                is_sure: known.is_sure,
                ..check.limited
            };
            Some(check)
        });
        checks.collect()
    }
}

/// From where to where a check says something about a number.
struct Part {
    range: Range<usize>,
    /// From here on, it can be less than zero.
    same_sign: usize,
}

/// A change that keeps this maximum or minimum. If there is a sign, `count += size` can make it
/// smaller. Only then we ask whether it is zero, and not how large it is.
pub(super) fn harmless(end: End, is_signed: impl FnOnce() -> bool) -> Option<Effect> {
    match end {
        End::Most(_) => Some(Effect::Smaller),
        End::Least(_) => (!is_signed()).then_some(Effect::Larger),
        End::NotZero => None,
    }
}

impl<'a> Bound<'a> {
    /// Adds the other side of `a.min(b)`.
    fn add(&mut self, other: Bound<'a>) {
        self.by.extend(other.by);
        self.says.end = match (self.says.end, other.says.end) {
            (End::Most(far), End::Most(other)) => End::Most(far.closer(other, u128::min)),
            (End::Least(far), End::Least(other)) => End::Least(far.closer(other, u128::max)),
            (end, _) => end,
        };
    }
}
