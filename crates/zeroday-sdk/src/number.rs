//! What number some code stands for.

use zeroday_ast::{Kind, Literal};

use crate::Code;

/// So that strange code does not take forever.
const MAX_PARTS: usize = 100;

/// More than this is no limit. It is 1 GB for bytes.
const HUGE: u128 = 1 << 30;

/// The largest number of each type.
const TYPES: &[(&str, u128)] = &[
    ("i8", i8::MAX as u128),
    ("i16", i16::MAX as u128),
    ("i32", i32::MAX as u128),
    ("i64", i64::MAX as u128),
    ("i128", i128::MAX as u128),
    ("isize", i64::MAX as u128),
    ("u8", u8::MAX as u128),
    ("u16", u16::MAX as u128),
    ("u32", u32::MAX as u128),
    ("u64", u64::MAX as u128),
    ("u128", u128::MAX),
    ("usize", u64::MAX as u128),
];

/// What is left to do to know a number.
enum Step<'a> {
    Read(Code<'a>),
    /// Takes the last two numbers, and does something such as `+`.
    Join(&'a str),
    /// The number has to fit in this type.
    Fit(&'a str),
    /// Only keeps the largest of the last ones.
    Largest(usize),
}

impl<'a> Code<'a> {
    /// The number that this code stands for, if somebody wrote it down. That is 4096 for
    /// `4 * 1024`, 255 for `0xff_usize` and 65535 for `u16::MAX`. It also looks up a constant of
    /// the project, and a variable without `mut`. If a constant has one value for each system,
    /// this is the largest.
    ///
    /// `None` for everything else, such as `count + 1`, a constant of a library, `-1` or `0.5`.
    ///
    /// ```
    /// use zeroday_sdk::{Code, ProjectCx};
    ///
    /// /// Every `sleep_ms(..)` of more than a minute, also for `sleep_ms(5 * MINUTE)`.
    /// fn long_waits<'a>(cx: &ProjectCx<'a>) -> Vec<Code<'a>> {
    ///     let mut waits = cx.calls("crate::sleep_ms");
    ///     waits.retain(|wait| {
    ///         let time = wait.args().first().and_then(|time| time.number());
    ///         time.is_some_and(|time| time > 60_000)
    ///     });
    ///     waits
    /// }
    /// ```
    pub fn number(self) -> Option<u128> {
        let mut parts = 0;
        let mut numbers: Vec<u128> = Vec::new();
        let mut todo = vec![Step::Read(self)];
        while let Some(step) = todo.pop() {
            let number = match step {
                Step::Read(code) => {
                    parts += 1;
                    match simple_number(code) {
                        Some(number) => number,
                        None => {
                            let steps = steps(code).filter(|_| parts <= MAX_PARTS)?;
                            todo.extend(steps);
                            continue;
                        }
                    }
                }
                Step::Join(sign) => {
                    let right = numbers.pop()?;
                    join(sign, numbers.pop()?, right)?
                }
                Step::Fit(ty) => {
                    let number = numbers.pop()?;
                    let fits = largest(ty).is_none_or(|max| number <= max);
                    fits.then_some(number)?
                }
                Step::Largest(count) => {
                    let start = numbers.len().checked_sub(count)?;
                    numbers.drain(start..).max()?
                }
            };
            numbers.push(number);
        }
        numbers.pop()
    }

    /// Whether it can be such a large number that it limits nothing.
    pub(crate) fn is_huge(self) -> bool {
        let mut todo = vec![self];
        for _ in 0..MAX_PARTS {
            let Some(code) = todo.pop() else { break };
            let is_huge = match code.number() {
                Some(number) => number > HUGE,
                // In `usize::MAX / size_of::<Item>()`, we do not know all of it.
                None => code
                    .inside()
                    .any(|part| largest_of_type(part).is_some_and(|number| number > HUGE)),
            };
            if is_huge {
                return true;
            }
            match *code.kind() {
                Kind::Cast { value, .. } => todo.push(code.at(value)),
                _ => todo.extend(code.fixed_values()),
            }
        }
        false
    }

    /// What a name that never changes stands for: the value of a variable without `mut`, or each
    /// value that a constant can have. Empty for other code.
    fn fixed_values(self) -> Vec<Code<'a>> {
        if !matches!(self.kind(), Kind::Path { .. }) {
            return Vec::new();
        }
        if self.created_by().is_some() {
            return self.made_from().into_iter().collect();
        }
        let constants = self.definitions().into_iter();
        let constants =
            constants.filter(|code| matches!(code.kind(), Kind::Global { mutable: false, .. }));
        constants.filter_map(Code::value).collect()
    }
}

/// What has to be known first. `None` if the number of some code cannot be known.
fn steps(code: Code<'_>) -> Option<Vec<Step<'_>>> {
    Some(match *code.kind() {
        Kind::Binary { op, left, right } => {
            let [left, right] = [left, right].map(|side| Step::Read(code.at(side)));
            vec![Step::Join(code.text_of(op)), right, left]
        }
        Kind::Cast { value, ty } => {
            vec![Step::Fit(code.at(ty).name()), Step::Read(code.at(value))]
        }
        Kind::Borrow { value, .. } => vec![Step::Read(code.at(value))],
        Kind::Unary { op, value } if code.text_of(op) == "*" => vec![Step::Read(code.at(value))],
        Kind::Path { .. } => {
            let values = code.fixed_values();
            // Each type can have its own value for the constant of a trait.
            let is_of_trait = |value: &Code| {
                let around = value.around().nth(1).map(Code::kind);
                matches!(around, Some(Kind::Interface { .. }))
            };
            if values.is_empty() || values.iter().any(is_of_trait) {
                return None;
            }
            let largest = Step::Largest(values.len());
            let values = values.into_iter().map(Step::Read);
            std::iter::once(largest).chain(values).collect()
        }
        _ => return None,
    })
}

/// The number if there is nothing more to look up, as for `4_096` and `u32::MAX`.
fn simple_number(code: Code) -> Option<u128> {
    match code.kind() {
        Kind::Literal(Literal::Number) => written_number(code.text()),
        _ => largest_of_type(code),
    }
}

/// The number in `u32::MAX`, also as `std::u32::MAX`.
fn largest_of_type(code: Code) -> Option<u128> {
    if !matches!(code.kind(), Kind::Path { .. }) {
        return None;
    }
    let ty = code.text().strip_suffix("::MAX")?.rsplit("::").next();
    largest(ty?)
}

fn largest(ty: &str) -> Option<u128> {
    let ty = TYPES.iter().find(|(name, _)| *name == ty);
    ty.map(|&(_, number)| number)
}

/// The number in `4_096`, `0xffusize` or `0b11`.
fn written_number(text: &str) -> Option<u128> {
    let text = text.replace('_', "");
    let bases = [("0x", 16), ("0o", 8), ("0b", 2)].into_iter();
    let mut others = bases.filter_map(|(start, base)| Some((text.strip_prefix(start)?, base)));
    let (digits, base) = others.next().unwrap_or((&text, 10));
    let end = digits.find(|c: char| !c.is_digit(base));
    let (digits, ty) = digits.split_at(end.unwrap_or(digits.len()));
    // What comes after it can also be the rest of `0.5` or `1e9`.
    let is_whole = ty.is_empty() || largest(ty).is_some();
    let number = u128::from_str_radix(digits, base).ok();
    number.filter(|_| is_whole)
}

/// What `4 * 1024` gives. If it is too large for all types, that is the largest number.
fn join(sign: &str, left: u128, right: u128) -> Option<u128> {
    let shift = u32::try_from(right).unwrap_or(u32::MAX);
    Some(match sign {
        "+" => left.saturating_add(right),
        "-" => left.checked_sub(right)?,
        "*" => left.saturating_mul(right),
        "/" => left.checked_div(right)?,
        "%" => left.checked_rem(right)?,
        "<<" if left == 0 => 0,
        "<<" if shift > left.leading_zeros() => u128::MAX,
        "<<" => left << shift,
        ">>" => left.checked_shr(shift).unwrap_or(0),
        "&" => left & right,
        "|" => left | right,
        "^" => left ^ right,
        _ => return None,
    })
}
