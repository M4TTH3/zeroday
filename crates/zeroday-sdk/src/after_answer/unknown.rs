//! Who asks for a value that has something to do with the answer, if nobody knows what it is.

use std::collections::HashSet;

use zeroday_ast::Order;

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

/// How far to follow the values. If a list gets thousands of answers, each of them would follow all
/// uses of the list.
const MAX_STEPS: usize = 500;

/// Where the way of a function depends on such a value.
#[derive(Default)]
pub(super) struct Questions<'a> {
    /// The `!ok` in `if !ok`, the `ok?` and the like.
    pub asked: Vec<Code<'a>>,
    /// What the function gives to its caller.
    pub exits: Vec<Unknown<'a>>,
    /// Whether there was more to follow than we want to.
    pub is_cut: bool,
}

impl<'a> From<Code<'a>> for Unknown<'a> {
    fn from(code: Code<'a>) -> Self {
        Unknown {
            code,
            has_error: true,
        }
    }
}

impl<'a> Questions<'a> {
    /// Follows the values through variables and everything that is made of them, in the function or
    /// closure around the check.
    pub fn about(values: impl IntoIterator<Item = Unknown<'a>>, check: Code<'a>) -> Self {
        let mut questions = Questions::default();
        let mut todo: Vec<Unknown> = values.into_iter().collect();
        let mut seen = HashSet::new();
        while let Some(value) = todo.pop() {
            if !seen.insert((value.code, value.has_error)) {
                continue;
            }
            questions.is_cut |= seen.len() > MAX_STEPS;
            if questions.is_cut {
                break;
            }
            // What a closure does with it is up to whoever gets the closure.
            match closure_around(value.code, check) {
                Some(code) => todo.push(Unknown { code, ..value }),
                None => questions.follow(value, &mut todo),
            }
        }
        questions
    }

    /// Whether somebody asks for one of the values here, as far as we know.
    pub fn is_asked(&self) -> bool {
        self.is_cut || !self.asked.is_empty()
    }

    fn follow(&mut self, value: Unknown<'a>, todo: &mut Vec<Unknown<'a>>) {
        let code = value.code;
        let order = code.order();
        if order.is_some_and(|(order, _)| order.is_asked(code.place.node)) {
            self.asked.push(code);
        }
        let Some(parent) = code.parent() else {
            return;
        };
        let is_it = |node| parent.at(node) == code;
        let same = Unknown {
            code: parent,
            ..value
        };
        let without_error = Unknown {
            has_error: false,
            ..same
        };
        match *parent.kind() {
            Kind::OrReturn { .. } => {
                self.asked.extend(value.has_error.then_some(parent));
                todo.push(same);
            }
            Kind::MethodCall { receiver, .. } if is_it(receiver) => match parent.name() {
                "is_ok" | "is_err" | "is_some" | "is_none" | "ok" | "err" if !value.has_error => {}
                "unwrap" | "expect" => {
                    self.asked.extend(value.has_error.then_some(parent));
                    todo.push(same);
                }
                _ => todo.push(same),
            },
            // An `Ok(x)` is no error, whatever the `x` is.
            Kind::Call { .. } if parent.is_for_good().is_some() => todo.push(without_error),
            Kind::MethodCall { .. } => {
                todo.push(without_error);
                // A `JoinSet` gives what its tasks gave.
                let set = parent.receiver().filter(|_| parent.name() == "spawn");
                let stored = parent.stores_in().or(set).into_iter();
                todo.extend(stored.flat_map(Code::uses_of_place).map(Unknown::from));
            }
            Kind::Match { on, .. } if is_it(on) => {
                let asks = value.has_error || !asks_for_error(parent);
                self.asked.extend(asks.then_some(code));
            }
            Kind::LetCondition { pattern, .. } | Kind::Let { pattern, .. } => {
                if value.has_error || parent.at(pattern).is_for_good().is_none() {
                    todo.push(same);
                }
                let uses = parent.variable_uses().into_iter();
                todo.extend(uses.map(|code| Unknown { code, ..value }));
            }
            Kind::For { over, .. } if is_it(over) => {
                let uses = parent.variable_uses().into_iter();
                todo.extend(uses.map(|code| Unknown { code, ..value }));
            }
            Kind::Assign {
                target, value: new, ..
            } if is_it(new) => {
                let uses = parent.at(target).uses_of_place().into_iter();
                todo.extend(uses.map(|code| Unknown { code, ..value }));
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

/// The closure or `async` block that some code is in, if the check is not in there too.
pub(super) fn closure_around<'a>(code: Code<'a>, check: Code<'a>) -> Option<Code<'a>> {
    let is_root = |code: &Code| Order::is_root(code.kind());
    let root = code.around().find(is_root)?;
    let is_function = matches!(root.kind(), Kind::Function { .. });
    (!is_function && !root.contains(check)).then_some(root)
}

/// Whether a `match` asks if there was an error.
fn asks_for_error(on: Code) -> bool {
    let Kind::Match { arms, .. } = on.kind() else {
        return false;
    };
    let mut patterns = arms.iter().map(|&arm| on.at(arm).pattern());
    patterns.any(|pattern| pattern.is_for_good().is_some())
}
