//! Who asks for a value that has something to do with the answer, if nobody knows what it is.

use std::collections::HashSet;

use crate::{Code, Kind};

/// A value that depends on the answer in a way that we do not follow, such as the
/// `x.decide(verify(key))` for a library that nobody knows.
#[derive(Clone, Copy, Debug)]
pub(super) struct Unknown<'a> {
    pub code: Code<'a>,
    /// Whether an `Err` or `None` of it can come from the answer. In `db.save(is_valid)?`, that is
    /// an error of the database.
    pub has_error: bool,
}

/// Where the way of a function depends on such a value.
#[derive(Default)]
pub(super) struct Asked<'a> {
    /// The `!ok` in `if !ok`, the `ok?` and the like.
    pub questions: Vec<Code<'a>>,
    /// What the function gives to its caller.
    pub exits: Vec<Unknown<'a>>,
}

impl<'a> From<Code<'a>> for Unknown<'a> {
    fn from(code: Code<'a>) -> Self {
        Unknown {
            code,
            has_error: true,
        }
    }
}

impl<'a> Asked<'a> {
    /// Follows the values through variables and everything that is made of them.
    pub fn about(values: impl IntoIterator<Item = Unknown<'a>>) -> Self {
        let mut asked = Asked::default();
        let mut todo: Vec<Unknown> = values.into_iter().collect();
        let mut seen = HashSet::new();
        while let Some(value) = todo.pop() {
            if seen.insert((value.code, value.has_error)) {
                asked.follow(value, &mut todo);
            }
        }
        asked
    }

    fn follow(&mut self, value: Unknown<'a>, todo: &mut Vec<Unknown<'a>>) {
        let code = value.code;
        let order = code.order();
        if order.is_some_and(|(order, _)| order.is_asked(code.place.node)) {
            self.questions.push(code);
        }
        let Some(parent) = code.parent() else {
            return;
        };
        let is_it = |node| parent.at(node) == code;
        let same = Unknown {
            code: parent,
            ..value
        };
        match *parent.kind() {
            Kind::OrReturn { .. } => {
                self.questions.extend(value.has_error.then_some(parent));
                todo.push(same);
            }
            Kind::MethodCall { receiver, .. } if is_it(receiver) => match parent.name() {
                "is_ok" | "is_err" | "is_some" | "is_none" | "ok" | "err" if !value.has_error => {}
                "unwrap" | "expect" => {
                    self.questions.extend(value.has_error.then_some(parent));
                    todo.push(same);
                }
                _ => todo.push(same),
            },
            // An `Ok(x)` is no error, whatever the `x` is.
            Kind::Call { .. } if parent.is_for_good().is_some() => todo.push(Unknown {
                has_error: false,
                ..same
            }),
            Kind::MethodCall { .. } => todo.push(Unknown {
                has_error: false,
                ..same
            }),
            Kind::Match { on, .. } if is_it(on) => {
                let asks = value.has_error || !asks_for_error(parent);
                self.questions.extend(asks.then_some(code));
            }
            Kind::LetCondition { pattern, .. } | Kind::Let { pattern, .. } => {
                if value.has_error || parent.at(pattern).is_for_good().is_none() {
                    todo.push(same);
                }
                let uses = parent.variable_uses().into_iter();
                todo.extend(uses.map(|code| Unknown { code, ..value }));
            }
            Kind::Assign {
                target, value: new, ..
            } if is_it(new) => {
                let places = places(parent.at(target)).into_iter();
                todo.extend(places.map(|code| Unknown { code, ..value }));
            }
            Kind::Block { value: last, .. } if !last.is_some_and(is_it) => {}
            Kind::If { condition, .. } | Kind::While { condition, .. } if is_it(condition) => {}
            Kind::Arm { guard, .. } if guard.is_some_and(is_it) => {}
            Kind::Function { .. } | Kind::Closure { .. } | Kind::Return { .. } => {
                self.exits.push(value);
            }
            // What is in a loop is no value, and the others do not depend on it.
            Kind::Loop { .. }
            | Kind::While { .. }
            | Kind::For { .. }
            | Kind::Break { .. }
            | Kind::Assign { .. } => {}
            _ => todo.push(same),
        }
    }
}

/// Whether a `match` asks if there was an error.
fn asks_for_error(on: Code) -> bool {
    let Kind::Match { arms, .. } = on.kind() else {
        return false;
    };
    let mut patterns = arms.iter().map(|&arm| on.at(arm).pattern());
    patterns.any(|pattern| pattern.is_for_good().is_some())
}

/// Every use of the `ok` in `ok = x`, or of the `self.ok` in `self.ok = x`.
pub(super) fn places(target: Code<'_>) -> Vec<Code<'_>> {
    if !matches!(target.kind(), Kind::Field { .. }) {
        return target.variable_uses();
    }
    let function = target.function().into_iter();
    let inside = function.flat_map(Code::inside);
    let is_field = |code: &Code| matches!(code.kind(), Kind::Field { .. });
    let fields = inside.filter(|code| is_field(code) && code.name() == target.name());
    let fields = fields.filter(|code| *code != target && code.is_same_variable(target));
    fields.collect()
}
