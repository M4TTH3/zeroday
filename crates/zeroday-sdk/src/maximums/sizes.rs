//! How large a number can be because of the types in the code. In a release build, something like
//! `count * 4` starts again at zero if it is too large for its type. Then a small result says
//! nothing about the `count`.

use std::collections::{HashMap, HashSet};

use zeroday_ast::{Gives, Kind, gives};

use super::ranges::{largest_written, smallest};
use super::values::{gives_the_number, is_length, is_length_of_range, is_never_negative, is_value};
use crate::Code;
use crate::number::NumberType;

/// So that strange code does not take forever. What has more parts than this can be too large.
const MAX_PARTS: usize = 1000;

/// What we take for a number with a type that nobody wrote down, and for how long a list is. Nobody
/// has so much data that `names.len() * 4` is too large.
const NOT_MUCH: u128 = u32::MAX as u128;

/// How large some code can be.
#[derive(Clone, Copy, Debug)]
struct Size {
    most: u128,
    /// `None` for a number that is written in the code, and if nobody knows it.
    ty: Option<NumberType>,
    /// Whether nobody wrote the type of the number down, so that this is only [`NOT_MUCH`].
    is_guess: bool,
}

impl Size {
    /// Without a look at its parts.
    fn of(code: Code) -> Self {
        let known = match is_length(code) {
            true => Some((NOT_MUCH, NumberType::named("usize"))),
            false => largest_written(code).map(|number| (number, None)),
        };
        let (most, ty) = known.unwrap_or_else(|| {
            let ty = match is_length_of_range(code) {
                true => NumberType::named("usize"),
                false => NumberType::of(code),
            };
            (ty.map_or(NOT_MUCH, NumberType::largest), ty)
        });
        Size {
            most,
            ty,
            is_guess: known.is_none() && ty.is_none(),
        }
    }

    /// The same if we know the type from somewhere else, as for the `x` in `count as u64 + x`.
    fn with(self, ty: Option<NumberType>) -> Self {
        match ty {
            Some(known) if self.is_guess && self.ty.is_none() => Size {
                most: known.largest(),
                ty,
                is_guess: false,
            },
            _ => self,
        }
    }

    /// The same after `value as ty`. If nobody knows the type of the value, we take it that
    /// somebody made a small number larger, and not that they cut a large one off.
    fn cast(self, value: Code, ty: NumberType) -> Self {
        let has_sign = self.ty.is_some_and(NumberType::is_signed);
        // `-1 as u64` is the largest number of all.
        let is_huge = has_sign && !ty.is_signed() && !is_never_negative(value);
        let most = if is_huge { u128::MAX } else { self.most };
        Size {
            most: most.min(ty.largest()),
            ty: Some(ty),
            ..self
        }
    }

    /// The same for all of `x?` or a variable. With `let count: u64 = x;`, a small guess for the `x`
    /// is wrong.
    fn in_type(self, ty: Option<NumberType>) -> Self {
        match ty {
            Some(ty) if self.is_guess => Size {
                most: ty.largest(),
                ty: Some(ty),
                is_guess: false,
            },
            Some(ty) if !self.is_number() => Size {
                most: self.most.min(ty.largest()),
                ty: Some(ty),
                ..self
            },
            _ => self,
        }
    }

    /// Whether somebody wrote the number down.
    fn is_number(self) -> bool {
        self.ty.is_none() && !self.is_guess
    }
}

/// How large the parts of some code can be. It keeps what it knows, since a variable can be in there
/// more than once.
#[derive(Default)]
pub(super) struct Sizes<'a> {
    known: HashMap<Code<'a>, Size>,
    /// Each `a + b`, `a * b` and `a << b` that is never too large for its type.
    fits: HashSet<Code<'a>>,
}

impl<'a> Sizes<'a> {
    /// Whether some code is something like `count * 4` that can be too large for its type. If
    /// nobody wrote the type down, it has 64 bits, and the `count` has 32.
    pub fn can_be_too_large(&mut self, code: Code<'a>) -> bool {
        let is_sum = match *code.kind() {
            Kind::Binary { op, .. } => matches!(code.text_of(op), "+" | "*" | "<<"),
            _ => false,
        };
        if is_sum && !self.known.contains_key(&code) {
            self.look_into(code);
        }
        is_sum && !self.fits.contains(&code)
    }

    /// Finds the size of each part, from the inside to the outside.
    fn look_into(&mut self, code: Code<'a>) {
        let mut seen = HashSet::new();
        let mut todo = vec![(code, None)];
        while let Some((code, parts)) = todo.pop() {
            if self.known.contains_key(&code) {
                continue;
            }
            let Some(parts) = parts else {
                let parts = match seen.insert(code) && seen.len() < MAX_PARTS {
                    true => parts_of(code),
                    false => Vec::new(),
                };
                let inside: Vec<_> = parts.iter().map(|&part| (part, None)).collect();
                todo.push((code, Some(parts)));
                todo.extend(inside);
                continue;
            };
            let sizes = parts.iter().map(|part| match self.known.get(part) {
                Some(size) => *size,
                None => Size::of(*part),
            });
            let sizes: Vec<Size> = sizes.collect();
            let (size, fits) = joined(code, &parts, &sizes);
            self.known.insert(code, size);
            if fits {
                self.fits.insert(code);
            }
        }
    }
}

/// The parts that decide how large some code is. Empty if we only know its type.
fn parts_of(code: Code<'_>) -> Vec<Code<'_>> {
    match *code.kind() {
        _ if is_length(code) => Vec::new(),
        _ if is_value(code) => Vec::from_iter(code.always_made_from()),
        Kind::Binary { op, left, right } => match code.text_of(op) {
            "+" | "-" | "*" | "/" | "%" | "<<" | ">>" | "&" | "|" | "^" => {
                vec![code.at(left), code.at(right)]
            }
            _ => Vec::new(),
        },
        Kind::Cast { value, .. } => vec![code.at(value)],
        Kind::Unary { op, value } if code.text_of(op) == "*" => vec![code.at(value)],
        Kind::Borrow { value, .. } | Kind::OrReturn { value } | Kind::Await { value } => {
            vec![code.at(value)]
        }
        Kind::Call { .. } | Kind::MethodCall { .. } => {
            let mut parts = match (code.name(), code.receiver(), &code.args()[..]) {
                ("from" | "try_from", None, &[value]) => vec![value],
                ("max" | "min", None, &[left, right])
                | ("max" | "min" | "unwrap_or", Some(left), &[right]) => vec![left, right],
                (name, Some(value), _)
                    if gives_the_number(name)
                        && (gives(name) != Some(Gives::InsideOr)
                            || name == "unwrap_or_default") =>
                {
                    vec![value]
                }
                _ => Vec::new(),
            };
            // One of the project can do anything.
            if !parts.is_empty() && !code.sure_targets().is_empty() {
                parts.clear();
            }
            parts
        }
        _ => Vec::new(),
    }
}

/// How large some code is with these parts, and whether that always fits in its type.
fn joined(code: Code, parts: &[Code], sizes: &[Size]) -> (Size, bool) {
    let size = match (code.kind(), sizes) {
        (&Kind::Binary { op, .. }, &[left, right]) => {
            return by_operator(code.text_of(op), [left, right], parts[1]);
        }
        (&Kind::Cast { ty, .. }, &[size]) => {
            let ty = NumberType::named(code.at(ty).text());
            ty.map(|ty| size.cast(parts[0], ty))
        }
        // A number below zero fails here.
        (&Kind::Call { callee, .. }, &[size]) => {
            let ty = code.at(callee).text().rsplit("::").nth(1);
            let ty = ty.and_then(NumberType::named);
            ty.map(|ty| Size {
                most: size.most.min(ty.largest()),
                ty: Some(ty),
                ..size
            })
        }
        (_, &[left, right]) => Some(one_of(code.name(), [left, right])),
        (_, &[size]) => Some(size.in_type(NumberType::of(code))),
        _ => None,
    };
    (size.unwrap_or_else(|| Size::of(code)), false)
}

/// What `a.min(b)`, `a.max(b)` and `a.unwrap_or(b)` give.
fn one_of(method: &str, sides: [Size; 2]) -> Size {
    let ty = sides[0].ty.or(sides[1].ty);
    let sides = sides.map(|side| side.with(ty));
    let [left, right] = sides.map(|side| side.most);
    let guesses = sides.into_iter().filter(|side| side.is_guess).count();
    let is_min = method == "min";
    Size {
        most: if is_min {
            left.min(right)
        } else {
            left.max(right)
        },
        ty,
        is_guess: guesses > usize::from(is_min),
    }
}

/// What `left + right` and the like give, and whether that always fits in the type.
fn by_operator(op: &str, sides: [Size; 2], by: Code) -> (Size, bool) {
    let is_shift = matches!(op, "<<" | ">>");
    let ty = sides[0].ty.or(sides[1].ty.filter(|_| !is_shift));
    let [left, right] = sides.map(|side| if is_shift { side } else { side.with(ty) });
    let largest = ty.map_or(u128::from(u64::MAX), NumberType::largest);
    let has_sign = ty.is_none_or(NumberType::is_signed);
    let has_number = left.is_number() || right.is_number();
    let least = || smallest(by).unwrap_or(0);
    let shifted = |bits: u128| {
        u32::try_from(bits)
            .ok()
            .and_then(|bits| 1_u128.checked_shl(bits))
    };
    let most = match op {
        "+" => left.most.checked_add(right.most),
        "*" => left.most.checked_mul(right.most),
        "<<" => shifted(right.most).and_then(|by| left.most.checked_mul(by)),
        // `count - 5` is huge for a small `count`, and stays huge with a little more.
        "-" if right.is_number() => Some(left.most),
        "/" if right.is_number() || !has_sign => Some(left.most / least().max(1)),
        ">>" => Some(shifted(least()).map_or(0, |by| left.most / by)),
        "%" => Some(left.most.min(right.most)),
        "&" if has_number || !has_sign => Some(left.most.min(right.most)),
        "&" => Some(left.most.max(right.most)),
        "|" | "^" => {
            let zeros = left.most.max(right.most).leading_zeros();
            Some(u128::MAX.checked_shr(zeros).unwrap_or(0))
        }
        _ => None,
    };
    let size = Size {
        most: most.unwrap_or(largest).min(largest),
        ty,
        is_guess: left.is_guess || right.is_guess,
    };
    (size, most.is_some_and(|most| most <= largest))
}
