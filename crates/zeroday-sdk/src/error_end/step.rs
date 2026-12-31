//! Where a value goes from one piece of code.

use zeroday_ast::{Gives, NodeId, Waits, waits};

use super::value::{Around, Inside, Value};
use super::{End, Next};
use crate::{Code, Kind};

impl<'a> Value<'a> {
    /// Where the value goes from here.
    pub fn next(&self) -> Vec<Next<'a>> {
        let Some(parent) = self.code.parent() else {
            return vec![self.ends(End::Given(self.code))];
        };
        let is_it = |node: NodeId| parent.at(node) == self.code;
        // Only one of the items is in there, and it can be another one.
        let is_open = matches!(
            parent.kind(),
            Kind::Await { .. } | Kind::LetCondition { .. } | Kind::Borrow { .. }
        );
        if self.around.last() == Some(&Around::Next) && !is_open {
            return vec![self.ends(End::Lost)];
        }
        let mut value = self.clone();
        value.last = None;
        if gives_last_value(parent) {
            value.last = self.last.or(Some(self.spot()));
        }
        let next = match *parent.kind() {
            Kind::Await { .. } => {
                // Nobody knew the type, so it looked as if it ran before this.
                let is_new = self.ran.is_some_and(|run| run.how == super::How::Here);
                if self.is_waiting || is_new {
                    value.runs(parent);
                }
                value.at(parent)
            }
            Kind::OrReturn { .. } => value.taken_out(parent, self.code),
            Kind::MethodCall { receiver, .. } if is_it(receiver) => return value.by_method(parent),
            Kind::Call { .. } | Kind::MethodCall { .. } => return value.by_call(parent),
            Kind::Macro { .. } => return value.by_macro(parent),
            Kind::Block { value: last, .. } => match last.is_some_and(is_it) {
                true => match parent.parent().filter(is_root) {
                    Some(root) => value.comes_out(root),
                    None => value.at(parent),
                },
                false => self.ends(End::Unused),
            },
            Kind::Function { .. } | Kind::Closure { .. } | Kind::Async { .. } => {
                value.comes_out(parent)
            }
            Kind::If { condition, .. } if is_it(condition) => self.by_condition(parent),
            Kind::While { condition, .. } if is_it(condition) => self.by_condition(parent),
            Kind::If { .. } => value.in_a_branch(parent),
            Kind::Arm { body, .. } if is_it(body) => value.in_a_branch(parent),
            Kind::Arm { .. } => self.by_condition(parent),
            Kind::Match { on, ref arms } if is_it(on) => return value.by_match(parent, arms),
            Kind::Match { .. } | Kind::Borrow { .. } | Kind::Other { name: "unsafe", .. } => {
                value.at(parent)
            }
            Kind::LetCondition { pattern, .. } => {
                return value.by_let_condition(parent, parent.at(pattern));
            }
            Kind::Let { pattern, .. } => return value.taken_by(parent.at(pattern), parent),
            Kind::For { pattern, over, .. } if is_it(over) => {
                return value.by_loop(parent, parent.at(pattern));
            }
            Kind::Assign {
                target, op: None, ..
            } if !is_it(target) => return value.assigned(parent.at(target), parent),
            Kind::List { ref items } => {
                value.in_items(items.iter().position(|&item| is_it(item)), items.len());
                value.at(parent)
            }
            Kind::Index { index, .. } => value.item(parent, parent.at(index).number()),
            Kind::Field { .. } => value.item(parent, parent.name().parse().ok()),
            Kind::Unary { .. } => value.at(parent),
            Kind::Binary { op, .. } => {
                if matches!(parent.text_of(op), "&&" | "||") {
                    value.asked = self.asked.or_else(|| self.outside(self.code));
                    value.is_direct = false;
                }
                value.at(parent)
            }
            // This is the only thing that a caller can wait for.
            Kind::Return { .. } => value.comes_out(parent),
            _ if self.is_waiting => self.ends(End::Lost),
            _ => self.ends(End::Given(self.code)),
        };
        vec![next]
    }

    /// For `if value`, a `while` and the guard of an arm.
    fn by_condition(&self, by: Code<'a>) -> Next<'a> {
        let is_for_nothing = matches!(*by.kind(), Kind::If { then, otherwise: None, .. }
            if by.at(then).is_empty_block());
        match is_for_nothing {
            true => self.ends(End::Gone),
            // Only a `bool` can be here, so there was no error to begin with.
            false if !self.has_error() => self.ends(End::Given(self.code)),
            false => self.ends(End::Asked(self.asked.map_or(self.code, |asked| asked.code))),
        }
    }

    fn by_match(self, by: Code<'a>, arms: &[NodeId]) -> Vec<Next<'a>> {
        let test = by
            .parent()
            .filter(|test| test.library_macro() == Some("matches"));
        let is_empty = |arm: Code<'a>| arm.body().is_some_and(Code::is_empty_block);
        let is_for_nothing = test.is_none() && arms.iter().all(|&arm| is_empty(by.at(arm)));
        let mut found = Vec::new();
        for &arm in arms {
            let arm = by.at(arm);
            let taken = self.taken_by(arm.pattern(), arm).into_iter();
            found.extend(taken.map(|next| match (next, test) {
                (Next::Ends(_, End::Asked(_)), Some(test)) => self.as_error(test),
                (Next::Ends(_, End::Asked(_) | End::Given(_)), None) if is_for_nothing => {
                    self.ends(End::Gone)
                }
                (next, _) => next,
            }));
        }
        found
    }

    /// For `if let Ok(x) = value`, and for the branch `x = value => ..` of a `select!`.
    fn by_let_condition(mut self, by: Code<'a>, pattern: Code<'a>) -> Vec<Next<'a>> {
        if self.is_waiting {
            // Another branch can be faster.
            self.is_sure = false;
            self.runs(self.code);
        }
        if !self.one_by_one(by) {
            return vec![self.ends(End::Lost)];
        }
        let found = self.taken_by(pattern, by).into_iter();
        let found = found.map(|next| match next {
            // The `if` around it can still do nothing with that.
            Next::Ends(_, End::Asked(_)) => self.as_error(by),
            next => next,
        });
        found.collect()
    }

    /// For `for x in value`.
    fn by_loop(mut self, by: Code<'a>, pattern: Code<'a>) -> Vec<Next<'a>> {
        let Some(Around::Item(_)) = self.around.pop() else {
            return vec![self.ends(End::Given(self.code))];
        };
        self.inside.push(Inside {
            start: pattern,
            by,
            always: true,
            again: None,
        });
        self.taken_by(pattern, by)
    }

    /// A question about the error, such as `value.is_err()`.
    fn as_error(&self, code: Code<'a>) -> Next<'a> {
        let mut value = self.clone();
        value.can_fail = value.can_fail.or(Some(true));
        value.at(code)
    }

    /// It is one of several values now.
    fn in_items(&mut self, number: Option<usize>, count: usize) {
        let item = number.map(|number| (number, count));
        self.around.push(Around::Item(item));
    }

    /// For `value.0` and `value[0]`.
    fn item(mut self, code: Code<'a>, wanted: Option<u128>) -> Next<'a> {
        match self.around.last() {
            Some(Around::Item(item)) => match item.zip(wanted) {
                Some(((number, _), wanted)) if number as u128 == wanted => {
                    self.around.pop();
                    self.at(code)
                }
                // This one is something else.
                Some(_) => self.ends(End::Gone),
                None => self.ends(End::Lost),
            },
            _ => self.ends(End::Given(self.code)),
        }
    }

    /// Something gets the future, and nobody knows what that does with it.
    pub fn given_to(mut self, call: Code<'a>) -> Next<'a> {
        self.given = self.outside(call);
        self.is_sure = false;
        self.at(call)
    }

    fn by_method(self, call: Code<'a>) -> Vec<Next<'a>> {
        if let Some(waits) = self.waits(call) {
            return self.with(waits, call, None);
        }
        let name = call.name();
        // Only a `Result` has these, and a list can become one, as with `collect`.
        let is_of_result = !call.is_own_method()
            && (matches!(name, "err" | "is_err" | "is_none" | "is_ok" | "is_some")
                || matches!(
                    call.gives(),
                    Some(Gives::Inside | Gives::InsideOr | Gives::OtherError)
                ));
        let mut value = self;
        match value.around.last() {
            Some(Around::Item(_)) if is_of_result => _ = value.around.pop(),
            Some(Around::Item(_)) => return value.by_list(call),
            _ => {}
        }
        let is_in_other = value.around.last() == Some(&Around::Other);
        let next = match name {
            // Something else had an error or not. That says nothing about the call.
            "err" | "is_err" | "is_none" | "is_ok" | "is_some" if is_in_other => {
                value.ends(End::Gone)
            }
            "map" if is_in_other => return value.in_closure(call, true),
            "and_then" | "is_ok_and" | "is_some_and" if is_in_other => {
                return value.in_closure(call, false);
            }
            "flatten" if is_in_other => value.taken_out(call, call),
            "or" if call.arg(0).and_then(Code::is_for_good) == Some(true) => value.ends(End::Gone),
            // The code after it only runs if there was one.
            "expect_err" | "unwrap_err" => value.ends(End::Gone),
            "then" if !value.is_waiting => value.by_condition(call),
            _ if is_of_result => value.by_result(call, is_in_other),
            // As `or_exit` or `unwrap_or_log`, which are in many libraries.
            _ if call.can_panic() => value.taken_out(call, call),
            _ if !call.is_own_method() && is_panicking(name) => value.taken_out(call, call),
            _ => value.at(call),
        };
        vec![next]
    }

    /// What a method of a `Result` gives.
    fn by_result(self, call: Code<'a>, is_in_other: bool) -> Next<'a> {
        let args = call.args();
        match call.gives() {
            Some(Gives::Inside) => self.taken_out(call, call),
            Some(Gives::InsideOr) if args.iter().any(|arg| arg.never_comes_back()) => {
                self.taken_out(call, call)
            }
            // In `timed.unwrap_or(Err(e))`, both errors are in one `Result`.
            Some(Gives::InsideOr) if is_in_other => match args.first().is_some_and(is_error) {
                true => self.taken_out(call, call),
                false => self.ends(End::Gone),
            },
            _ => self.as_error(call),
        }
    }

    /// What this call does with the value if that is a future. If nobody knows the type, a name such
    /// as `timeout` says that it is one. A `path.join(name)` does not.
    fn waits(&self, call: Code<'a>) -> Option<Waits> {
        let waits = waits(call.name())?;
        let is_method = matches!(call.kind(), Kind::MethodCall { .. });
        let is_clear = match waits {
            Waits::Same => false,
            Waits::Each | Waits::AllGood => !is_method,
            Waits::Limited | Waits::InTask | Waits::Here => true,
        };
        (self.is_waiting || self.can_fail.is_none() && is_clear).then_some(waits)
    }

    /// The value goes into a call that does something with futures. `item` says which of the inputs
    /// it is.
    fn with(mut self, waits: Waits, call: Code<'a>, item: Option<(usize, usize)>) -> Vec<Next<'a>> {
        let mut found = Vec::new();
        if !self.is_waiting {
            self.is_waiting = true;
            self.ran = None;
            self.done = None;
        }
        let is_list = matches!(self.around.last(), Some(Around::Item(_)));
        match waits {
            Waits::Same => {}
            Waits::Limited => {
                self.is_sure = false;
                self.in_other();
            }
            Waits::Here => self.runs(call),
            Waits::InTask => {
                self.runs(call);
                self.ran = self.ran.map(|run| super::Run {
                    how: super::How::Elsewhere,
                    ..run
                });
                self.in_other();
                found.extend(self.in_tasks(call));
            }
            Waits::Each if is_list => {}
            Waits::Each => self.around.push(Around::Item(item)),
            Waits::AllGood => {
                let item = match is_list {
                    true => self.around.pop(),
                    false => Some(Around::Item(item)),
                };
                // The first error ends it. That is ours, or the one of something around it.
                if self.around.pop().is_some() {
                    self.around.extend(item);
                    self.in_other();
                }
            }
        }
        found.push(self.at(call));
        found
    }

    /// The uses of the `tasks` in `tasks.spawn(value)` that wait for one of them.
    fn in_tasks(&self, call: Code<'a>) -> Vec<Next<'a>> {
        let Some(tasks) = call.receiver() else {
            return Vec::new();
        };
        let mut found = self.in_list(tasks, call);
        found.retain(|next| match next {
            Next::To(value) => {
                let method = value.code.parent().map(Code::name);
                method.is_some_and(|name| zeroday_ast::listed(name).is_some())
            }
            _ => false,
        });
        found
    }

    /// Something gets the value as an input.
    fn by_call(self, call: Code<'a>) -> Vec<Next<'a>> {
        let args = call.args();
        if call.name() == "drop" && args.len() == 1 {
            return vec![self.ends(End::Gone)];
        }
        if let Some(waits) = self.waits(call) {
            let number = args.iter().position(|&arg| arg == self.code);
            let item = number.map(|number| (number, args.len()));
            return self.with(waits, call, item);
        }
        if let Some(list) = call.stores_in().filter(|_| !call.is_own_method()) {
            let mut value = self;
            if value.is_waiting {
                value.given = value.outside(call);
                value.is_sure = false;
            }
            return value.in_list(list, call);
        }
        vec![match call.is_for_good() {
            Some(true) => {
                let mut value = self;
                value.in_other();
                value.at(call)
            }
            _ if self.is_waiting => self.given_to(call),
            _ => self.ends(End::Given(call)),
        }]
    }

    fn by_macro(mut self, call: Code<'a>) -> Vec<Next<'a>> {
        let args = match call.kind() {
            Kind::Macro { args, .. } => args.as_slice(),
            _ => &[],
        };
        let number = args.iter().position(|&arg| call.at(arg) == self.code);
        let item = number.map(|number| (number, args.len()));
        let next = match call.library_macro().unwrap_or_default() {
            "dbg" => self.at(call),
            "vec" | "smallvec" => {
                self.around.push(Around::Item(item));
                self.at(call)
            }
            _ if call.is_select() => self.at(call),
            _ if call.is_await() => {
                let Some(waits) = self.waits(call) else {
                    return vec![self.ends(End::Lost)];
                };
                let found = self.with(waits, call, item).into_iter();
                let found = found.map(|next| match next {
                    Next::To(mut value) => {
                        value.runs(call);
                        Next::To(value)
                    }
                    next => next,
                });
                return found.collect();
            }
            _ if self.is_waiting && waits(call.name()) == Some(Waits::Same) => self.at(call),
            _ if self.is_waiting => self.given_to(call),
            // An `assert!(value.is_ok())` ends the function before it is done.
            _ if zeroday_ast::ends(call.project(), call.place).is_some() => {
                self.ends(End::Given(self.code))
            }
            _ => {
                // A `debug!` can leave out its inputs.
                self.is_direct = false;
                self.ends(End::Given(call))
            }
        };
        vec![next]
    }
}

/// Whether the value of a part of this is the value of all of it, see [`Value::last`].
fn gives_last_value(code: Code) -> bool {
    matches!(
        code.kind(),
        Kind::Block { .. } | Kind::If { .. } | Kind::Arm { .. } | Kind::Match { .. }
    ) || code.is_select()
        || is_root(&code)
        || matches!(code.kind(), Kind::Return { .. })
}

/// Whether this runs on its own, and gives its last value to somebody else.
fn is_root(code: &Code) -> bool {
    matches!(
        code.kind(),
        Kind::Function { .. } | Kind::Closure { .. } | Kind::Async { .. }
    )
}

/// Whether this is an `Err(..)`, or a closure that always gives one.
fn is_error(code: &Code) -> bool {
    let value = code.body().unwrap_or(*code);
    let values = value.last_values();
    let is_error = |value: Code| value.is_for_good() == Some(false);
    values.into_iter().all(is_error)
}

/// Whether a method of a library sounds as if it stops the program for an error.
fn is_panicking(method: &str) -> bool {
    let start = method.split('_').next();
    matches!(start, Some("assert" | "expect" | "must" | "unwrap"))
}
