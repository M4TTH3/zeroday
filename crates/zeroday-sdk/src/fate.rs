//! What happens to the future and the error that a call gives.

use std::collections::HashSet;

use zeroday_ast::{ExitKind, Gives};

use crate::{Code, Kind};

/// So that strange code does not take forever. After that, we say that somebody looks at it.
const MAX_STEPS: usize = 1_000;

/// What happens to a call. The later ones are better.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Fate {
    /// It gives a future that nobody waits for, as `let _ = remove(path);` for an `async fn`.
    NeverRuns,
    /// It runs, and the code goes on if it gives an error, as after `let _ = check(user);`.
    Ignored,
    /// Somebody looks at the error, or there can be none.
    Seen,
}

/// A value that has the error in it.
#[derive(Clone, Copy)]
struct Value<'a> {
    code: Code<'a>,
    /// Whether this is a future that did not run yet.
    is_waiting: bool,
    /// Whether something got the future that can run it, such as `join_all(..)`.
    is_given: bool,
    /// How many other errors are around the one of the call, as after `timeout(limit, call()).await`.
    layers: usize,
    /// Whether the call can fail. `None` if nobody knows.
    can_fail: Option<bool>,
    /// Which one it is in `(one, two)`.
    item: Option<usize>,
}

/// Where a value goes next.
enum Next<'a> {
    To(Value<'a>),
    /// To some variables. If nobody uses them, the value is gone.
    Into(Vec<Code<'a>>),
    /// It is a line of its own, as in `check();`. For a `Result`, the compiler warns about that.
    Line,
    /// Somebody wrote that it does not matter, as in `let _ = check();`.
    Gone,
    Seen,
}

impl<'a> Code<'a> {
    /// What happens to the error of this call. With `none_is_error`, a `None` is one as well.
    pub(crate) fn fate(self, none_is_error: bool) -> Fate {
        let mut found = Fate::NeverRuns;
        let mut steps = 0;
        let mut seen = HashSet::new();
        let mut todo = vec![Value::of(self, none_is_error)];
        while let Some(value) = todo.pop() {
            steps += 1;
            if steps > MAX_STEPS {
                return Fate::Seen;
            }
            if !seen.insert(value.code) {
                continue;
            }
            let fails = || can_fail(value.code, none_is_error);
            let value = Value {
                can_fail: value.can_fail.or_else(fails),
                ..value
            };
            let ran = match value.is_waiting && !value.is_given {
                true => Fate::NeverRuns,
                false => Fate::Ignored,
            };
            let one = match value.next() {
                Next::To(value) => {
                    todo.push(value);
                    continue;
                }
                Next::Into(uses) if !uses.is_empty() => {
                    todo.extend(uses.into_iter().map(|code| Value { code, ..value }));
                    continue;
                }
                Next::Seen => Fate::Seen,
                Next::Into(_) | Next::Line if ran == Fate::NeverRuns => ran,
                // If nobody knows the type, there is most likely no error to look at.
                Next::Into(_) | Next::Line if value.can_fail != Some(true) => Fate::Seen,
                Next::Gone if value.can_fail == Some(false) && ran != Fate::NeverRuns => Fate::Seen,
                Next::Into(_) | Next::Line | Next::Gone => ran,
            };
            if one == Fate::Seen {
                return one;
            }
            found = found.max(one);
        }
        found
    }

    /// Whether a function of the project can stop with a `panic!` or `assert!` when this calls it.
    pub(crate) fn can_panic(self) -> bool {
        let functions = self.possible_bodies().unwrap_or_default().into_iter();
        let mut exits = functions.flat_map(|function| function.exits_without(|_| false));
        exits.any(|exit| exit.kind == ExitKind::Panic)
    }

    /// Whether this is a closure such as `|e| exit(1)`, which never gives anything.
    fn never_comes_back(self) -> bool {
        let Kind::Closure { body, .. } = *self.kind() else {
            return false;
        };
        self.at(body).always_leaves()
    }

    /// Whether nothing is in a block.
    fn is_empty_block(self) -> bool {
        match self.kind() {
            Kind::Block { body, value, .. } => body.is_empty() && value.is_none(),
            Kind::List { items } => items.is_empty(),
            _ => false,
        }
    }
}

/// Whether a value of this type can be an error. `None` if nobody knows the type.
fn can_fail(code: Code, none_is_error: bool) -> Option<bool> {
    let ty = code.type_of()?;
    let ty = ty.awaited().unwrap_or(&ty);
    let is_error = |name: &str| match name.rsplit("::").next() {
        Some("Result") => true,
        Some("Option") => none_is_error,
        _ => false,
    };
    ty.is_known().then(|| ty.names().any(is_error))
}

impl<'a> Value<'a> {
    fn of(call: Code<'a>, none_is_error: bool) -> Self {
        let ty = call.type_of();
        let is_awaited = |code: Code| matches!(code.kind(), Kind::Await { .. });
        let is_future = ty.is_some_and(|ty| ty.awaited().is_some());
        Value {
            code: call,
            is_waiting: is_future || call.parent().is_some_and(is_awaited),
            is_given: false,
            layers: 0,
            can_fail: can_fail(call, none_is_error),
            item: None,
        }
    }

    /// The same error in something else.
    fn at(self, code: Code<'a>) -> Next<'a> {
        Next::To(Value { code, ..self })
    }

    /// Somebody takes something out of a `Result`.
    fn without_layer(self, code: Code<'a>) -> Next<'a> {
        match self.layers.checked_sub(1) {
            Some(layers) => Next::To(Value {
                code,
                layers,
                ..self
            }),
            None => Next::Seen,
        }
    }

    /// The call is in a `Result` of something else that can fail, too.
    fn with_layer(self, code: Code<'a>) -> Next<'a> {
        Next::To(Value {
            code,
            layers: self.layers + 1,
            can_fail: Some(true),
            ..self
        })
    }

    fn next(self) -> Next<'a> {
        let Some(parent) = self.code.parent() else {
            return Next::Seen;
        };
        let is_it = |node| parent.at(node) == self.code;
        match *parent.kind() {
            Kind::Await { .. } => Next::To(Value {
                code: parent,
                is_waiting: false,
                ..self
            }),
            Kind::OrReturn { .. } => self.without_layer(parent),
            Kind::MethodCall { receiver, .. } if is_it(receiver) => self.by_method(parent),
            Kind::Call { .. } | Kind::MethodCall { .. } => self.by_call(parent),
            Kind::Macro { .. } => self.by_macro(parent),
            Kind::Block { value, .. } => match value.is_some_and(is_it) {
                true if parent.parent().is_some_and(is_body) => Next::Seen,
                true => self.at(parent),
                false => Next::Line,
            },
            // What is in a loop is no value.
            Kind::Loop { .. } => Next::Line,
            Kind::While { body, .. } | Kind::For { body, .. } if is_it(body) => Next::Line,
            Kind::If {
                condition,
                then,
                otherwise,
            } => match is_it(condition) {
                true if otherwise.is_none() && parent.at(then).is_empty_block() => Next::Gone,
                // `_ = check() => {}`
                true if self.code.pattern().text() == "_" => Next::Gone,
                true => Next::Seen,
                false => self.at(parent),
            },
            Kind::Arm { body, .. } if is_it(body) => self.at(parent),
            Kind::Match { on, ref arms } if is_it(on) => {
                let is_empty = |arm: Code| match *arm.kind() {
                    Kind::Arm { body, .. } => arm.at(body).is_empty_block(),
                    _ => false,
                };
                match arms.iter().all(|&arm| is_empty(parent.at(arm))) {
                    true => Next::Gone,
                    false => Next::Seen,
                }
            }
            Kind::Match { .. } => self.at(parent),
            // `if let Ok(_) = check() {}`, or a branch of a `select!`.
            Kind::LetCondition { .. } => Next::To(Value {
                code: parent,
                is_waiting: false,
                ..self
            }),
            Kind::Let { pattern, .. } => self.into_pattern(parent.at(pattern)),
            Kind::Assign { target, .. } if is_it(target) => Next::Seen,
            Kind::Assign { target, .. } if parent.at(target).text() == "_" => Next::Gone,
            Kind::List { .. } | Kind::Borrow { .. } | Kind::Unary { .. } | Kind::Binary { .. } => {
                self.in_list(parent)
            }
            _ => Next::Seen,
        }
    }

    fn by_method(self, call: Code<'a>) -> Next<'a> {
        let args = call.args();
        // Only a `Result` or an `Option` has these.
        let of_result = Value {
            code: call,
            can_fail: self.can_fail.or(Some(true)),
            ..self
        };
        match call.gives() {
            Some(Gives::Inside) => self.without_layer(call),
            Some(Gives::InsideOr) if args.iter().any(|arg| arg.never_comes_back()) => {
                self.without_layer(call)
            }
            Some(Gives::InsideOr | Gives::OtherError) => Next::To(of_result),
            None if call.name() == "timeout" && self.is_waiting => self.with_layer(call),
            None if matches!(call.name(), "is_err" | "is_ok") => Next::To(of_result),
            // As `or_exit` or `unwrap_or_log`, which are in many libraries.
            None if call.can_panic() => self.without_layer(call),
            None if !call.is_own_method() && is_panicking(call.name()) => self.without_layer(call),
            _ => self.at(call),
        }
    }

    /// If something else gets the value.
    fn by_call(self, call: Code<'a>) -> Next<'a> {
        let name = call.name();
        if name == "drop" && call.args().len() == 1 {
            return Next::Gone;
        }
        if !self.is_waiting {
            return Next::Seen;
        }
        let running = Value {
            is_waiting: false,
            ..self
        };
        match name {
            "block_on" => running.at(call),
            // The task runs, also if nobody waits for it.
            _ if name.contains("spawn") => running.with_layer(call),
            "timeout" | "timeout_at" => self.with_layer(call),
            // `Box::pin(future)`
            "pin" | "new" | "Ok" | "Some" => self.at(call),
            _ => Next::To(Value {
                code: call,
                is_given: true,
                ..self
            }),
        }
    }

    fn by_macro(self, call: Code<'a>) -> Next<'a> {
        let same = Value { code: call, ..self };
        match call.name() {
            "join" if call.is_await() => {
                let running = Value {
                    is_waiting: false,
                    ..self
                };
                running.in_list(call)
            }
            "try_join" if call.is_await() => Next::To(Value {
                is_waiting: false,
                can_fail: Some(true),
                ..same
            }),
            "dbg" | "matches" => self.at(call),
            _ if self.is_waiting => Next::To(Value {
                is_given: true,
                ..same
            }),
            _ => Next::Seen,
        }
    }

    /// For `let (one, two) = (check(), other());`, only the variable at the same place has it.
    fn in_list(self, list: Code<'a>) -> Next<'a> {
        let (Kind::List { items } | Kind::Macro { args: items, .. }) = list.kind() else {
            return self.at(list);
        };
        let item = items.iter().position(|&node| list.at(node) == self.code);
        Value { item, ..self }.at(list)
    }

    fn into_pattern(self, pattern: Code<'a>) -> Next<'a> {
        let part = match pattern.kind() {
            Kind::Pattern { path: None, parts } => self.item.and_then(|number| parts.get(number)),
            _ => None,
        };
        let pattern = part.map_or(pattern, |&part| pattern.at(part));
        match pattern.kind() {
            _ if pattern.text() == "_" => Next::Gone,
            Kind::Binding { inner: None, .. } => Next::Into(pattern.variable_uses()),
            _ => Next::Seen,
        }
    }
}

/// Whether the last value in this goes to somebody else.
fn is_body(code: Code) -> bool {
    matches!(
        code.kind(),
        Kind::Function { .. } | Kind::Closure { .. } | Kind::Async { .. }
    )
}

/// Whether a method of a library sounds as if it stops the program for an error.
fn is_panicking(method: &str) -> bool {
    let start = method.split('_').next();
    matches!(start, Some("assert" | "expect" | "must" | "unwrap"))
}
