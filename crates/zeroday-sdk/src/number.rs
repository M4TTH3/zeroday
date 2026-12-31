//! What number some code stands for.

mod types;

use zeroday_ast::{Kind, Literal};

use crate::Code;
pub(crate) use types::{Cast, Kept, NumberType};

/// So that strange code does not take forever.
const MAX_PARTS: usize = 100;

/// If there are more, one of them is `None`.
const MAX_NUMBERS: usize = 20;

/// How many functions a number can go through. In a long chain of functions, each one would look
/// through all of them.
pub(crate) const MAX_FUNCTIONS: usize = 3;

/// More than this is no limit. It is 1 GB for bytes.
pub(crate) const HUGE: u128 = 1 << 30;

/// What is left to do to know a number.
enum Step<'a> {
    Read(Code<'a>),
    /// Takes the last two numbers, and does something such as `+`.
    Join(&'a str),
    /// The number has to fit in the type with this largest number.
    Fit(Option<u128>),
    /// Each of the last ones is possible.
    Any(usize),
    /// Nobody knows the last number if this goes to a function of the project.
    Call(Code<'a>),
}

impl<'a> Code<'a> {
    /// The number that this code stands for, if somebody wrote it down. That is 4096 for
    /// `4 * 1024`, 255 for `0xff_usize` and 65535 for `u16::MAX`. It also looks up a constant of
    /// the project, a variable without `mut`, and a function such as `fn block() -> u64 { 512 }`.
    /// An input of a private function has the number that every call gives. Another type does not
    /// matter, as in `u64::from(MAX)`.
    ///
    /// `None` for everything else, such as `count + 1`, a constant of a library, `-1`, `0.5`,
    /// or `1 << 31` in an `i32`, which is below zero.
    /// It is also `None` if there are several, as for a constant with another value for each
    /// system, or for `if fast { 10 } else { 60 }`. [`Code::possible_numbers`] gives all of those.
    ///
    /// ```
    /// use zeroday_sdk::{Code, ProjectCx};
    ///
    /// /// Every `sleep_ms(..)` of more than a minute, also for `sleep_ms(5 * MINUTE)`.
    /// fn long_waits<'a>(cx: &ProjectCx<'a>) -> Vec<Code<'a>> {
    ///     let mut waits = cx.calls("crate::sleep_ms");
    ///     waits.retain(|wait| {
    ///         let time = wait.arg(0).and_then(Code::number);
    ///         time.is_some_and(|time| time > 60_000)
    ///     });
    ///     waits
    /// }
    /// ```
    pub fn number(self) -> Option<u128> {
        match self.possible_numbers()[..] {
            [number] => number,
            _ => None,
        }
    }

    /// Every number that this code can stand for, from small to large. A constant can have
    /// several, one for each `#[cfg(..)]`, and so can an `if` and a `match`, one for each branch.
    /// A branch that ends with `return` or `panic!` has none. For the rest this works like
    /// [`Code::number`]. If a private function gets a 5 from one call and a 7 from another one, its
    /// input can be both. A number can go through three functions, and there can be up to 20 calls.
    ///
    /// `None` stands for a value that we cannot know, and comes first. There is always at least
    /// one, so this is `[None]` for `count + 1`, and `[None, Some(60)]` for
    /// `if fast { count } else { 60 }`.
    ///
    /// ```
    /// use zeroday_sdk::{Code, ProjectCx};
    ///
    /// /// Every `new_key(BITS)` that is too short, also if that is only so with one feature.
    /// fn short_keys<'a>(cx: &ProjectCx<'a>) -> Vec<Code<'a>> {
    ///     let is_short = |bits: Code| {
    ///         let mut bits = bits.possible_numbers().into_iter().flatten();
    ///         bits.any(|bits| bits < 2048)
    ///     };
    ///     let mut keys = cx.calls("crate::new_key");
    ///     keys.retain(|key| key.arg(0).is_some_and(is_short));
    ///     keys
    /// }
    /// ```
    pub fn possible_numbers(self) -> Vec<Option<u128>> {
        let mut parts = 0;
        // What each step gave, with all numbers that it can be.
        let mut done: Vec<Vec<Option<u128>>> = Vec::new();
        let mut todo = vec![(Step::Read(self), 0)];
        while let Some((step, functions)) = todo.pop() {
            let mut numbers = match step {
                Step::Read(code) => {
                    parts += 1;
                    let number = simple_number(code);
                    let may_go_on = number.is_none() && parts <= MAX_PARTS;
                    let others = || {
                        code.in_other_functions()
                            .filter(|_| functions < MAX_FUNCTIONS)
                    };
                    if may_go_on && let Some(others) = others() {
                        let steps = any_of(others).into_iter();
                        todo.extend(steps.map(|step| (step, functions + 1)));
                        continue;
                    }
                    if may_go_on && let Some(steps) = steps(code) {
                        todo.extend(steps.into_iter().map(|step| (step, functions)));
                        continue;
                    }
                    vec![number]
                }
                Step::Join(sign) => {
                    let right = done.pop().unwrap_or_default();
                    let left = done.pop().unwrap_or_default().into_iter();
                    let join = |left: Option<u128>, right: Option<u128>| join(sign, left?, right?);
                    left.flat_map(|left| right.iter().map(move |&right| join(left, right)))
                        .collect()
                }
                Step::Fit(max) => {
                    let fits = |number: &u128| max.is_none_or(|max| *number <= max);
                    let numbers = done.pop().unwrap_or_default().into_iter();
                    numbers.map(|number| number.filter(fits)).collect()
                }
                Step::Any(count) => {
                    let start = done.len().saturating_sub(count);
                    done.drain(start..).flatten().collect()
                }
                Step::Call(code) => {
                    let numbers = done.pop().unwrap_or_default();
                    let is_known = numbers.iter().any(Option::is_some);
                    // To find out where a call goes can take long.
                    match is_known && !code.sure_targets().is_empty() {
                        true => vec![None],
                        false => numbers,
                    }
                }
            };
            numbers.sort_unstable();
            numbers.dedup();
            if numbers.len() > MAX_NUMBERS {
                numbers.truncate(MAX_NUMBERS);
                numbers[0] = None;
            }
            done.push(numbers);
        }
        done.pop().unwrap_or_default()
    }

    /// Whether we know every number that this can be.
    pub(crate) fn is_known_number(self) -> bool {
        !self.possible_numbers().contains(&None)
    }

    /// Whether it can be such a large number that it limits nothing.
    pub(crate) fn is_huge(self) -> bool {
        let is_huge = |number: u128| number > HUGE;
        let mut todo = vec![self];
        for _ in 0..MAX_PARTS {
            let Some(code) = todo.pop() else { break };
            let numbers = code.possible_numbers();
            // In `usize::MAX / size_of::<Item>()`, we do not know all of it.
            let has_huge = || code.inside().filter_map(largest_of_type).any(is_huge);
            if numbers.iter().copied().flatten().any(is_huge)
                || numbers.contains(&None) && has_huge()
            {
                return true;
            }
            match *code.kind() {
                Kind::Cast { value, .. } => todo.push(code.at(value)),
                _ => todo.extend(code.fixed_values()),
            }
        }
        false
    }

    /// Whether nobody knows the type that says what this number is. The `1 << 31` in a list can be
    /// for an `i32` or for a `u32`.
    pub(crate) fn needs_type(self) -> bool {
        /// Every type has room for this.
        const SMALL: u128 = i8::MAX as u128;

        let mut shifts = self.inside().filter(|code| code.is_shift());
        shifts.any(|code| code.room().is_none() && code.number().is_none_or(|it| it > SMALL))
    }

    fn is_shift(self) -> bool {
        matches!(*self.kind(), Kind::Binary { op, .. } if self.text_of(op) == "<<")
    }

    /// The largest number of the type that a `1 << 31` has, if we know it. The type can also be
    /// written at the constant, as in `const TOP: i32 = 1 << 31 | 1;`.
    fn room(self) -> Option<u128> {
        let room = |code: Code| largest(&code.type_of()?.name);
        let own = room(self);
        if own.is_some() {
            return own;
        }
        let mut at = self;
        for around in self.around().take(MAX_PARTS) {
            match *around.kind() {
                Kind::Binary { op, left, .. } => match around.text_of(op) {
                    "+" | "-" | "*" | "/" | "%" | "&" | "|" | "^" => {}
                    "<<" | ">>" if left == at.place.node => {}
                    _ => break,
                },
                Kind::Unary { .. } => {}
                Kind::Global { .. } => return room(around),
                Kind::Let { pattern, .. } => return room(around.at(pattern)),
                _ => break,
            }
            at = around;
        }
        room(at)
    }

    /// Whether it is the `N` of `fn read<const N: usize>()`. There can be a constant with the same
    /// name, but this is not it.
    pub(crate) fn is_generic(self) -> bool {
        let tree = &self.source().tree;
        let mut names = self
            .around()
            .flat_map(|code| tree.generics(code.place.node));
        names.any(|&name| tree.text(name) == self.text())
    }

    /// What each branch of an `if`, a `match` or a `select!` gives. `None` if one of them can give
    /// anything. That can also be something like `return 5` or `panic!()`, which gives nothing.
    pub(crate) fn branches(self) -> Option<Vec<Code<'a>>> {
        let values = self.last_values();
        let is_known = !values.contains(&self) && values.len() <= MAX_PARTS;
        is_known.then_some(values)
    }

    /// What an input of a private function gets, or what a call gives. `None` for other code, and if
    /// it can be anything.
    fn in_other_functions(self) -> Option<Vec<Code<'a>>> {
        match self.kind() {
            Kind::Path { .. } => Some(self.given_by_callers()).filter(|given| !given.is_empty()),
            _ => self.given_by_function().map(|value| vec![value]),
        }
    }

    /// What each call gives to an input of a private function that never changes. Empty if we do
    /// not know all calls.
    fn given_by_callers(self) -> Vec<Code<'a>> {
        let created_by = self
            .created_by()
            .filter(|_| matches!(self.kind(), Kind::Path { .. }));
        let input = created_by.filter(|by| {
            let is_fixed = matches!(
                by.pattern().kind(),
                Kind::Binding {
                    mutable: false,
                    inner: None,
                    ..
                }
            );
            is_fixed && matches!(by.kind(), Kind::Param { .. })
        });
        input.and_then(Code::each_given).unwrap_or_default()
    }

    /// What a function always gives, if it has no input and only one way out, such as
    /// `fn block() -> u64 { 512 }`. This is for a call of it.
    fn given_by_function(self) -> Option<Code<'a>> {
        let is_call = matches!(self.kind(), Kind::Call { .. } | Kind::MethodCall { .. });
        if !is_call || !self.args().is_empty() {
            return None;
        }
        let [function] = self.sure_targets()[..] else {
            return None;
        };
        let body = function.body().filter(|_| !function.is_async())?;
        let mut parts = body.inside();
        let is_small = parts.by_ref().take(MAX_PARTS).all(|part| {
            let kind = part.kind();
            !matches!(
                kind,
                Kind::Return { .. } | Kind::OrReturn { .. } | Kind::Macro { .. }
            )
        });
        (is_small && parts.next().is_none()).then_some(body)
    }

    /// What a name that never changes stands for: the value of a variable without `mut`, or each
    /// value that a constant can have. Empty for other code.
    pub(crate) fn fixed_values(self) -> Vec<Code<'a>> {
        if !matches!(self.kind(), Kind::Path { .. }) {
            return Vec::new();
        }
        if self.created_by().is_some() {
            return self.each_made_from();
        }
        if self.is_generic() {
            return Vec::new();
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
            let mut steps = vec![Step::Join(code.text_of(op)), right, left];
            // For the other signs, a number that is too large does not compile.
            if code.is_shift() {
                steps.insert(0, Step::Fit(code.room()));
            }
            steps
        }
        Kind::Cast { value, ty } => {
            vec![
                Step::Fit(largest(code.at(ty).name())),
                Step::Read(code.at(value)),
            ]
        }
        Kind::Path { .. } => {
            let values = code.fixed_values();
            if values.is_empty() || values.iter().any(|value| value.is_in_trait()) {
                return None;
            }
            any_of(values)
        }
        Kind::Block { .. } | Kind::If { .. } | Kind::Match { .. } => {
            any_of(coming_back(code.branches()?)?)
        }
        Kind::Macro { .. } if code.is_select() => any_of(coming_back(code.branches()?)?),
        // `&MAX` and `MAX.into()`
        _ => match code.unwrapped() {
            inside if inside == code => steps_of_call(code)?,
            inside => vec![Step::Read(inside)],
        },
    })
}

fn any_of(codes: Vec<Code<'_>>) -> Vec<Step<'_>> {
    let any = Step::Any(codes.len());
    let codes = codes.into_iter().map(Step::Read);
    std::iter::once(any).chain(codes).collect()
}

/// Without the branches that never give a value. `None` if there is no other.
fn coming_back(mut values: Vec<Code<'_>>) -> Option<Vec<Code<'_>>> {
    values.retain(|value| !value.always_leaves());
    (!values.is_empty()).then_some(values)
}

/// The same for `u64::from(MAX)`, `MAX.pow(2)`, `cmp::min(MAX, 10)` and the like.
fn steps_of_call(code: Code<'_>) -> Option<Vec<Step<'_>>> {
    let args = code.args();
    let mut steps = vec![Step::Call(code)];
    steps.extend(match (code.kind(), code.name(), &args[..]) {
        (&Kind::Call { callee, .. }, "from" | "try_from", &[value]) => {
            let mut path = code.at(callee).text().rsplit("::");
            let max = largest(path.nth(1)?)?;
            vec![Step::Fit(Some(max)), Step::Read(value)]
        }
        (Kind::Call { .. }, sign @ ("max" | "min"), &[left, right]) => {
            vec![Step::Join(sign), Step::Read(right), Step::Read(left)]
        }
        (Kind::MethodCall { .. }, sign @ ("max" | "min" | "pow"), &[right]) => {
            let left = code.receiver()?;
            vec![Step::Join(sign), Step::Read(right), Step::Read(left)]
        }
        // It fails if the number does not fit.
        (Kind::MethodCall { .. }, "try_into", []) => vec![Step::Read(code.receiver()?)],
        _ => return None,
    });
    Some(steps)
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
    NumberType::named(ty).map(NumberType::largest)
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

/// What `4 * 1024` gives, or `4.pow(5)`. If it is too large for all types, that is the largest
/// number.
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
        "max" => left.max(right),
        "min" => left.min(right),
        "pow" => left.saturating_pow(shift),
        _ => return None,
    })
}
