//! Who asks for a value that has something to do with the answer, if nobody knows what it is.

use std::collections::HashSet;

use zeroday_ast::{NodeId, Order};

use crate::{Code, Kind};

/// A value that depends on the answer in a way that we do not follow, such as the
/// `x.decide(verify(key))` for a library that nobody knows.
#[derive(Clone, Copy, Debug)]
pub(super) struct Unknown<'a> {
    pub code: Code<'a>,
    /// Whether an `Err` or `None` of it can come from the answer. In `db.save(is_valid)?`, that is
    /// an error of the database.
    pub has_error: bool,
    /// Whether this is a variable or a field that somebody put it into, such as the `x.ok` in
    /// `x.ok = verify(key)`. Then it is in all other uses of that too.
    pub is_place: bool,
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
    /// The only code that puts something into a place. What runs before it does not matter.
    from: Option<Code<'a>>,
    /// What can run after that code.
    after: Option<HashSet<NodeId>>,
    /// The places that we know. A list can get thousands of answers.
    places: HashSet<(&'a str, bool)>,
    /// The same for the `x` of an `x.ok`. A struct can get hundreds of answers in its fields.
    owners: HashSet<&'a str>,
}

impl<'a> From<Code<'a>> for Unknown<'a> {
    fn from(code: Code<'a>) -> Self {
        Unknown {
            code,
            has_error: true,
            is_place: false,
        }
    }
}

impl<'a> Unknown<'a> {
    pub fn in_place(code: Code<'a>, has_error: bool) -> Self {
        Unknown {
            code,
            has_error,
            is_place: true,
        }
    }
}

impl<'a> Questions<'a> {
    /// Follows the values through variables and everything that is made of them, in the function or
    /// closure around the check.
    pub fn about(values: impl IntoIterator<Item = Unknown<'a>>, check: Code<'a>) -> Self {
        let questions = Questions {
            from: Some(check),
            ..Questions::default()
        };
        questions.up_to(MAX_STEPS, values, check)
    }

    /// The same with another number of steps, and for more than one check.
    pub fn up_to(
        mut self,
        steps: usize,
        values: impl IntoIterator<Item = Unknown<'a>>,
        check: Code<'a>,
    ) -> Self {
        let mut todo: Vec<Unknown> = values.into_iter().collect();
        let mut seen = HashSet::new();
        while let Some(value) = todo.pop() {
            if !seen.insert((value.code, value.has_error)) {
                continue;
            }
            self.is_cut |= seen.len() > steps;
            if self.is_cut {
                break;
            }
            if value.is_place {
                todo.extend(self.uses_of(value));
                continue;
            }
            // What a closure does with it is up to whoever gets the closure.
            match closure_around(value.code, check) {
                Some(code) => todo.push(Unknown { code, ..value }),
                None => self.follow(value, &mut todo),
            }
        }
        self
    }

    /// Whether somebody asks for one of the values here, as far as we know.
    pub fn is_asked(&self) -> bool {
        self.is_cut || !self.asked.is_empty()
    }

    /// Everything that gets the value out of a place.
    fn uses_of(&mut self, place: Unknown<'a>) -> Vec<Unknown<'a>> {
        let Unknown {
            code, has_error, ..
        } = place;
        if !self.places.insert((code.text(), has_error)) {
            return Vec::new();
        }
        let used = |code: Code<'a>| Unknown {
            is_place: false,
            code,
            ..place
        };
        let mut found: Vec<Unknown> = code.uses_of_place().into_iter().map(used).collect();
        for owner in code.owners() {
            if !self.owners.insert(owner.text()) {
                continue;
            }
            let mut uses = owner.uses_as_owner();
            if let Some(check) = self.from.filter(|_| !uses.is_empty()) {
                let after = self.after.get_or_insert_with(|| check.nodes_after());
                uses.retain(|code| code.can_run_after(check, after));
            }
            // The `?` in `x.save(db)?` is about the database, and the one in `x.validate()?` is not.
            found.extend(uses.into_iter().map(|code| {
                let call = code.parent().filter(|call| call.receiver() == Some(code));
                Unknown {
                    has_error: call.is_none_or(Code::can_make_error),
                    ..used(code)
                }
            }));
        }
        found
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
        // A function of the project can have an `assert!` about it.
        self.asked.extend(parent.can_panic().then_some(parent));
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
            Kind::Call { .. } | Kind::MethodCall { .. } => {
                let is_method = matches!(parent.kind(), Kind::MethodCall { .. });
                todo.push(if is_method { without_error } else { same });
                let kept = parent.can_keep(code).into_iter();
                todo.extend(kept.map(|code| Unknown::in_place(code, value.has_error)));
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
                todo.push(Unknown::in_place(parent.at(target), value.has_error));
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
