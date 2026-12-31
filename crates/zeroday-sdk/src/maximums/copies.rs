//! Follows a number into a variable, as in `let size = count.min(left);`.

use zeroday_ast::{Gives, Kind, gives};

use super::checks::{Region, rest};
use super::far::End;
use super::larger::WIDE;
use super::values::{gives_the_number, is_value};
use crate::Code;

/// So that strange code does not take forever.
const MAX_STEPS: usize = 20;

/// A variable that gets a number from somewhere else.
#[derive(Clone, Copy, Debug)]
pub(super) struct Copied<'a> {
    pub variable: Code<'a>,
    /// Where the variable has it.
    pub region: Region<'a>,
    /// Whether it is exactly the same number, and not a smaller or larger one.
    pub is_same: bool,
    /// The `size` in `size = count.min(left);`.
    pub target: Option<Code<'a>>,
}

/// What we follow.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum What {
    /// A number with a maximum. If it can be less than zero, `count as usize` can be huge.
    Most {
        can_be_negative: bool,
    },
    Least,
    /// A text or list, and not its length.
    List,
}

impl What {
    pub fn of(end: End, can_be_negative: bool) -> Self {
        match end {
            End::Most(_) => What::Most { can_be_negative },
            End::Least(_) | End::NotZero => What::Least,
        }
    }
}

/// The variable that gets what some code gives. It can go through something that keeps the
/// maximum or minimum, such as `count as usize / 2`.
pub(super) fn copied(code: Code<'_>, what: What) -> Option<Copied<'_>> {
    let mut is_same = true;
    let mut code = code;
    for _ in 0..MAX_STEPS {
        let parent = code.parent()?;
        let is_it = |node| parent.at(node) == code;
        match *parent.kind() {
            Kind::Let {
                pattern,
                value: Some(value),
                ..
            } if is_it(value) => {
                return Some(Copied {
                    variable: only_variable(parent.at(pattern))?,
                    region: rest(parent),
                    is_same,
                    target: None,
                });
            }
            Kind::Assign {
                target,
                op: None,
                value,
            } if is_it(value) => {
                let target = parent.at(target);
                return is_value(target).then(|| Copied {
                    variable: target,
                    region: rest(parent),
                    is_same,
                    target: Some(target),
                });
            }
            _ => is_same &= keeps(parent, code, what)?,
        }
        code = parent;
    }
    None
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

/// Whether some code gives the same number as one of its parts. `None` if the maximum or minimum
/// says nothing about it.
fn keeps(code: Code, part: Code, what: What) -> Option<bool> {
    let is_it = |node| code.at(node) == part;
    let keeps = |is_kept: bool, is_same: bool| is_kept.then_some(is_same);
    match *code.kind() {
        Kind::Block { value, .. } => keeps(value.is_some_and(is_it), true),
        Kind::Borrow { .. } | Kind::OrReturn { .. } => Some(true),
        Kind::Unary { op, .. } => keeps(code.text_of(op) == "*", true),
        Kind::Cast { ty, .. } => {
            let ty = code.at(ty).name();
            match what {
                What::Most { can_be_negative } => {
                    let has_sign = ty.starts_with('i');
                    // `200 as i8` is less than zero.
                    let is_small = matches!(ty, "i16" | "i8");
                    keeps(
                        has_sign && !is_small || !has_sign && !can_be_negative,
                        false,
                    )
                }
                What::Least => keeps(WIDE.contains(&ty), true),
                What::List => None,
            }
        }
        Kind::Binary { op, left, .. } => {
            let is_kept = match code.text_of(op) {
                "/" | "%" | ">>" => is_it(left),
                "&" => true,
                _ => false,
            };
            keeps(is_kept && matches!(what, What::Most { .. }), false)
        }
        Kind::Call { .. } | Kind::MethodCall { .. } => {
            let is_kept = match (code.name(), what) {
                ("min", What::Most { .. }) | ("max", What::Least) => return known(code, false),
                ("from" | "try_from", _) => code.receiver().is_none(),
                // `count.unwrap_or(other)` can be the other one.
                (name, What::Most { .. } | What::Least) => {
                    code.receiver() == Some(part)
                        && gives(name) != Some(Gives::InsideOr)
                        && gives_the_number(name)
                        && name != "get"
                }
                (name, What::List) => {
                    let gives = gives(name);
                    code.receiver() == Some(part)
                        && gives.is_some_and(|gives| {
                            !matches!(gives, Gives::Around | Gives::Held | Gives::InsideOr)
                        })
                }
            };
            is_kept.then(|| known(code, true)).flatten()
        }
        _ => None,
    }
}

/// `None` if the project has a method with this name that can do anything.
fn known(code: Code, is_same: bool) -> Option<bool> {
    code.sure_targets().is_empty().then_some(is_same)
}
