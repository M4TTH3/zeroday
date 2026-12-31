//! Follows a number into a variable, as in `let size = count.min(left);`.

use zeroday_ast::{Gives, Kind, gives};

use super::checks::{Region, rest};
use super::values::{gives_the_number, is_value};
use crate::Code;
use crate::number::{Cast, Kept};

/// So that strange code does not take forever.
const MAX_STEPS: usize = 20;

/// What happens to a number after that.
#[derive(Default)]
pub(super) struct Followed<'a> {
    /// What is made of it and still has its maximum or minimum, such as `count as usize / 2`.
    pub made: Vec<Code<'a>>,
    pub copied: Option<Copied<'a>>,
}

/// A variable that gets a number from somewhere else.
#[derive(Clone, Copy, Debug)]
pub(super) struct Copied<'a> {
    pub variable: Code<'a>,
    /// The `let` or the assignment. After that, the variable has it.
    pub since: Code<'a>,
    /// Where that is so.
    pub region: Region<'a>,
    /// What is still known about it there.
    pub what: What,
    /// Whether it has a sign now, if a cast decided that.
    pub is_signed: Option<bool>,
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
    /// A text or list, and not its length.
    List,
}

/// Goes on from some code with a maximum or minimum, up to the variable that gets it. It can go
/// through something that keeps that, such as `count as usize / 2`. `least` is the smallest number
/// that it can be.
pub(super) fn followed(code: Code<'_>, what: What, least: Option<u128>) -> Followed<'_> {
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
        if let Some(variable) = variable_of(parent, on.code) {
            found.copied = Some(Copied {
                variable,
                since: parent,
                region: rest(parent),
                what: on.what,
                is_signed: on.is_signed,
            });
            break;
        }
        at = on.next(parent);
        let is_new = matches!(
            parent.kind(),
            Kind::Binary { .. } | Kind::Call { .. } | Kind::Cast { .. }
        );
        if is_new && what != What::List && at.as_ref().is_some_and(|on| on.what == what) {
            found.made.push(parent);
        }
    }
    found
}

/// The `count` in `let count = value;` and `count = value;`.
fn variable_of<'a>(parent: Code<'a>, value: Code<'a>) -> Option<Code<'a>> {
    let is_it = |node| parent.at(node) == value;
    match *parent.kind() {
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
        _ => None,
    }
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
    fn next(self, parent: Code<'a>) -> Option<Self> {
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
            _ => keeps(parent, self.code, self.what).then(|| {
                let is_same = !matches!(parent.kind(), Kind::Binary { .. });
                let is_same = is_same && parent.name() != "min";
                let least = self.least.filter(|_| is_same);
                On { least, ..next }
            }),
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
        What::List => None,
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
    pattern.variable_uses().first().copied().filter(|_| is_all)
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
        Kind::Block { value, .. } => value.is_some_and(is_it),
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
                ("from" | "try_from", _) => code.receiver().is_none(),
                // `count.unwrap_or(other)` can be the other one.
                (name, What::List) => {
                    let gives = gives(name);
                    code.receiver() == Some(part)
                        && gives.is_some_and(|gives| {
                            !matches!(gives, Gives::Around | Gives::Held | Gives::InsideOr)
                        })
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
