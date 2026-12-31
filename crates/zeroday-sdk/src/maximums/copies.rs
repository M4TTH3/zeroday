//! Follows a number into a variable, as in `let size = count.min(left);`.

use zeroday_ast::{Gives, Kind, gives};

use super::checks::{Region, rest};
use super::given::sides_of;
use super::lengths::Length;
use super::values::{gives_the_number, is_signed, is_unsigned, is_value};
use crate::Code;
use crate::number::{Cast, Kept};

/// So that strange code does not take forever.
const MAX_STEPS: usize = 20;

/// What happens to a number after that.
#[derive(Default)]
pub(super) struct Followed<'a> {
    /// What is made of it and still has its maximum or minimum, such as `count as usize / 2`.
    pub made: Vec<Code<'a>>,
    /// Several if there is one in each arm of a `match`.
    pub copied: Vec<Copied<'a>>,
}

/// A variable that gets a number from somewhere else.
#[derive(Clone, Copy, Debug)]
pub(super) struct Copied<'a> {
    pub variable: Variable<'a>,
    /// What is still known about it there.
    pub what: What,
    /// Whether it has a sign now, if a cast decided that.
    pub is_signed: Option<bool>,
}

/// Where a variable gets a number.
#[derive(Clone, Copy, Debug)]
pub(super) struct Variable<'a> {
    /// Its first use.
    pub code: Code<'a>,
    /// The `let` or the assignment, or the value for a pattern somewhere else. After that, the
    /// variable has it.
    pub since: Code<'a>,
    /// Where that is so.
    pub region: Region<'a>,
}

/// What we follow, and what we know about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum What {
    /// A number with a maximum. If it can be less than zero, `count as usize` can be huge.
    Most {
        is_not_negative: bool,
        number: Option<u128>,
    },
    Least,
    NotZero,
    /// A text or list, and not its length. A shorter one has the same maximum.
    List {
        is_most: bool,
    },
}

/// Goes on from some code with a maximum or minimum, up to the variable that gets it. It can go
/// through something that keeps that, such as `count as usize / 2`. `least` is the smallest number
/// that it can be.
///
/// `is_not_negative` says that about another number on the way, such as the `left` in
/// `count.min(left)`.
pub(super) fn followed<'a>(
    code: Code<'a>,
    what: What,
    least: Option<u128>,
    is_not_negative: impl Fn(Code<'a>) -> bool,
) -> Followed<'a> {
    let mut found = Followed::default();
    let mut at = Some(On {
        code,
        what,
        least,
        is_signed: None,
    });
    for _ in 0..MAX_STEPS {
        let Some(on) = at.take() else { break };
        let Some(parent) = on.code.parent() else {
            break;
        };
        let variables = variables_of(parent, on.code);
        if !variables.is_empty() {
            let copied = variables.into_iter().map(|variable| Copied {
                variable,
                what: on.what,
                is_signed: on.is_signed,
            });
            found.copied = copied.collect();
            break;
        }
        at = on.next(parent, &is_not_negative);
        let is_new = match parent.kind() {
            Kind::Binary { .. } | Kind::Call { .. } | Kind::Cast { .. } => true,
            // The others give the same value, or say something new about it.
            _ => parent.name() == "saturating_sub" || other_text(parent.name()).is_some(),
        };
        if is_new && at.as_ref().is_some_and(|on| on.what == what) {
            found.made.push(parent);
        }
    }
    found
}

/// The `count` in `let count = value;`, `count = value;`, `if let Some(count) = value` and
/// `match value { Some(count) => .. }`.
fn variables_of<'a>(parent: Code<'a>, value: Code<'a>) -> Vec<Variable<'a>> {
    let is_it = |node| parent.at(node) == value;
    let found = match *parent.kind() {
        Kind::Let {
            pattern,
            value: Some(value),
            ..
        } if is_it(value) => only_variable(parent.at(pattern)),
        Kind::Assign {
            target,
            op: None,
            value,
        } if is_it(value) => Some(parent.at(target)).filter(|&target| is_value(target)),
        Kind::LetCondition { pattern, .. } => {
            // In `a && let Some(count) = b && c`, it is there in the `c` and after that.
            let is_and = |code: &Code| matches!(code.kind(), Kind::Binary { .. });
            let around = parent.around().find(|code| !is_and(code));
            let variable = only_variable(parent.at(pattern)).zip(around);
            let variable = variable.map(|(code, around)| Variable {
                code,
                since: value,
                region: Region {
                    code: around,
                    start: parent.range().end,
                },
            });
            return Vec::from_iter(variable);
        }
        Kind::Match { on, ref arms } if is_it(on) => {
            let arms = arms.iter().map(|&arm| parent.at(arm));
            let variables = arms.filter_map(|arm| {
                Some(Variable {
                    code: only_variable(arm.pattern())?,
                    since: value,
                    region: Region::all_of(arm),
                })
            });
            return variables.collect();
        }
        _ => None,
    };
    let variable = found.map(|code| Variable {
        code,
        since: parent,
        region: rest(parent),
    });
    Vec::from_iter(variable)
}

/// Some code on the way, and what we know about it.
struct On<'a> {
    code: Code<'a>,
    what: What,
    least: Option<u128>,
    is_signed: Option<bool>,
}

impl<'a> On<'a> {
    /// The same for the code around it. `None` if that can be any number.
    fn next(self, parent: Code<'a>, is_not_negative: impl Fn(Code<'a>) -> bool) -> Option<Self> {
        let next = On {
            code: parent,
            ..self
        };
        match *parent.kind() {
            Kind::Cast { ty, .. } => {
                let cast = Cast::of(self.code, parent.at(ty))?;
                Some(On {
                    what: after_cast(cast, self.what)?,
                    least: self.least.filter(|_| cast.keeps_minimum() == Kept::All),
                    is_signed: Some(cast.has_sign()),
                    ..next
                })
            }
            // `count - 1` is huge for a zero, because a release build starts again there.
            Kind::Binary { op, left, right }
                if parent.text_of(op) == "-" && parent.at(left) == self.code =>
            {
                let is_most = matches!(self.what, What::Most { .. });
                let less = parent.at(right).number().filter(|_| is_most)?;
                let least = Some(self.least?.checked_sub(less)?);
                Some(On { least, ..next })
            }
            _ => {
                let what = kept(parent, self.code, self.what, is_not_negative)?;
                let is_same = !matches!(parent.kind(), Kind::Binary { .. });
                let is_same = is_same && !matches!(parent.name(), "min" | "saturating_sub");
                let least = self.least.filter(|_| is_same);
                Some(On {
                    what,
                    least,
                    ..next
                })
            }
        }
    }
}

/// What is known about `value as ty`. `None` if that is nothing.
fn after_cast(cast: Cast, what: What) -> Option<What> {
    match what {
        What::Most {
            is_not_negative,
            number,
        } => cast.keeps_maximum(is_not_negative).then(|| What::Most {
            is_not_negative: !cast.can_be_negative(is_not_negative, number),
            number,
        }),
        What::Least | What::NotZero => match cast.keeps_minimum() {
            Kept::All => Some(what),
            Kept::NotZero => Some(What::NotZero),
            Kept::Nothing => None,
        },
        What::List { .. } => None,
    }
}

/// The variable in `count` or `Some(count)`, by its first use.
fn only_variable(pattern: Code<'_>) -> Option<Code<'_>> {
    let is_all = match pattern.kind() {
        Kind::Binding { inner: None, .. } => true,
        Kind::Pattern { parts, .. } => match parts[..] {
            [part] if pattern.is_for_good() == Some(true) => {
                matches!(pattern.at(part).kind(), Kind::Binding { inner: None, .. })
            }
            _ => false,
        },
        _ => false,
    };
    is_all.then(|| pattern.variable_uses().first().copied())?
}

/// What we still know about all of some code if we know this about a part of it.
fn kept<'a>(
    code: Code<'a>,
    part: Code<'a>,
    what: What,
    is_not_negative: impl Fn(Code<'a>) -> bool,
) -> Option<What> {
    if !keeps(code, part, what) {
        return None;
    }
    // `5.min(-1)` and `5 / -1` are less than zero.
    let other = match *code.kind() {
        Kind::Binary { op, right, .. } if code.text_of(op) == "/" => Some(code.at(right)),
        Kind::Call { .. } | Kind::MethodCall { .. } if code.name() == "min" => {
            sides_of(code).into_iter().find(|&side| side != part)
        }
        _ => None,
    };
    let can_be_negative = other.is_some_and(|other| is_signed(other) && !is_not_negative(other))
        || code.name() == "saturating_sub" && !is_unsigned(part);
    Some(match what {
        What::Most { number, .. } if can_be_negative => What::Most {
            is_not_negative: false,
            number,
        },
        _ => what,
    })
}

/// Whether what we know about a part of some code is also so for all of it.
fn keeps(code: Code, part: Code, what: What) -> bool {
    let is_it = |node| code.at(node) == part;
    // `-5 / 10` is more than `-5`.
    let gets_smaller = matches!(
        what,
        What::Most {
            is_not_negative: true,
            ..
        }
    );
    match *code.kind() {
        // A `break` can give another value to a block with a label.
        Kind::Block { label, value, .. } => label.is_none() && value.is_some_and(is_it),
        Kind::Await { .. } | Kind::Borrow { .. } | Kind::OrReturn { .. } => true,
        Kind::Unary { op, .. } => code.text_of(op) == "*",
        Kind::Binary { op, left, .. } => match code.text_of(op) {
            "/" | "%" | ">>" => gets_smaller && is_it(left),
            "&" => gets_smaller,
            _ => false,
        },
        Kind::Call { .. } | Kind::MethodCall { .. } => {
            let is_kept = match (code.name(), what) {
                ("min", What::Most { .. }) | ("max", What::Least) => true,
                ("saturating_sub", What::Most { .. }) if code.receiver() == Some(part) => {
                    // `5.saturating_sub(-9)` is 14.
                    is_unsigned(part) || code.arg(0).is_some_and(|by| by.number().is_some())
                }
                ("from" | "try_from", _) => code.receiver().is_none(),
                // `count.unwrap_or(other)` can be the other one.
                ("from_utf8", What::List { .. }) => code.receiver().is_none(),
                (name, What::List { is_most }) => {
                    let is_same = match gives(name) {
                        Some(Gives::Around | Gives::Held) => false,
                        // The other one is empty.
                        Some(Gives::InsideOr) => is_most && name == "unwrap_or_default",
                        Some(_) => true,
                        None => {
                            other_text(name).is_some_and(|length| length == Length::Same || is_most)
                        }
                    };
                    is_same && code.receiver() == Some(part)
                }
                (name, _) => {
                    code.receiver() == Some(part)
                        && gives(name) != Some(Gives::InsideOr)
                        && gives_the_number(name)
                        && name != "get"
                }
            };
            // One of the project can do anything.
            is_kept && code.sure_targets().is_empty()
        }
        _ => false,
    }
}

/// How long a text is that a method makes from another one. `to_uppercase` is not here, because
/// `ß` gets longer there.
fn other_text(method: &str) -> Option<Length> {
    match method {
        "to_ascii_lowercase" | "to_ascii_uppercase" => Some(Length::Same),
        "strip_prefix" | "strip_suffix" => Some(Length::Smaller),
        _ if method == "trim" || method.starts_with("trim_") => Some(Length::Smaller),
        _ => None,
    }
}
