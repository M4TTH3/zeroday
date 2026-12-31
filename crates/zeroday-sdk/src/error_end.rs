//! Where the future that a call gives runs, and where somebody looks at its error.
//!
//! This is one walk that follows what a call gives through variables, lists, `join!`, `timeout` and
//! so on. All that is about one library is in [`zeroday_ast::waits`] and [`zeroday_ast::listed`].

mod step;
mod taken;
mod value;

use std::collections::HashSet;

use value::Value;
use zeroday_ast::{ExitKind, ends};

use crate::sources::Question;
use crate::{Code, Kind};

/// So that strange code does not take forever. After that, we only know what we found until then.
const MAX_STEPS: usize = 1_000;

/// In how many methods that call each other on `self` we look for an error. With more, there can be one.
const MAX_METHODS: usize = 50;

/// What happens to the future and the error of a call.
#[derive(Default)]
pub(crate) struct ErrorEnd<'a> {
    /// Where it runs. Empty for a future that nobody waits for, as in `let _ = remove(path);` for an
    /// `async fn`.
    pub runs: Vec<Run<'a>>,
    /// Where somebody looks at the error, or where something gets it that can do so. If there can be
    /// none, this is where it did run. Before one of these, nobody knows whether it went well.
    pub seen: Vec<Spot<'a>>,
    /// Whether it goes somewhere that we do not follow.
    pub is_lost: bool,
}

/// Some code that knows more about a call than the code before it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Spot<'a> {
    pub code: Code<'a>,
    /// Whether the call always runs right before it, because it is a part of this code. If not, there
    /// can be a way around the call.
    pub is_direct: bool,
    /// The `other` after `call.or(other)` or `call.or_else(|_| other)`. If the call failed, that one
    /// can still give an `Ok`.
    pub or: Option<Code<'a>>,
}

/// Where a call runs.
#[derive(Clone, Copy)]
pub(crate) struct Run<'a> {
    /// `None` if we only know that it is somewhere in a loop.
    pub at: Option<Spot<'a>>,
    pub how: How,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum How {
    /// After this code, it did run to its end.
    Here,
    /// Something can stop it before its end, or nobody knows what gets the future.
    Maybe,
    /// Somewhere else, such as in a task of its own or where the caller waits.
    Elsewhere,
}

/// Where a value goes next.
enum Next<'a> {
    To(Value<'a>),
    Ends(Value<'a>, End<'a>),
}

/// What happens to a value in the end.
#[derive(Clone, Copy)]
enum End<'a> {
    /// Nobody uses it, as in `check();`. For a `Result`, the compiler warns about that.
    Unused,
    /// Somebody wrote that it does not matter, as in `let _ = check();`.
    Gone,
    /// This looks for an error, as in `check()?`.
    Asked(Code<'a>),
    /// This gets the value and can look for an error, as in `save(check())`.
    Given(Code<'a>),
    /// We do not know.
    Lost,
}

impl<'a> Code<'a> {
    /// Where this call runs and where somebody looks at its error. With `none_is_error`, a `None` is
    /// one as well.
    pub(crate) fn error_end(self, none_is_error: bool) -> ErrorEnd<'a> {
        ErrorEnd::of(Value::of(self, none_is_error), none_is_error)
    }

    /// The same for an `async` block or the closure in `spawn_blocking(|| ..)`, which are like a
    /// function without a name. `is_done` finds the calls in there.
    pub(crate) fn error_end_of_block(self, is_done: impl Fn(Code<'a>) -> bool) -> ErrorEnd<'a> {
        ErrorEnd::of(Value::of_block(self, is_done), true)
    }

    /// Whether the error of some code can be in this value of a block, or picks it, as in
    /// `match check() { Ok(_) => 200, Err(_) => 403 }`. After a `check()?`, it cannot.
    fn can_depend_on(self, block: Code<'a>, is_it: impl Fn(Code<'a>) -> bool) -> bool {
        let has_one = |part: Code<'a>| {
            let is_open = |code: Code<'a>| {
                let mut around = code.around().take_while(|&around| part.contains(around));
                !around.any(|around| matches!(around.kind(), Kind::OrReturn { .. }))
            };
            part.inside().any(|code| is_it(code) && is_open(code))
        };
        let around = self.around().take_while(|&around| around != block);
        let mut tests = around.filter_map(|around| match *around.kind() {
            Kind::If { condition, .. } => Some(around.at(condition)),
            Kind::Match { on, .. } => Some(around.at(on)),
            _ => None,
        });
        has_one(self) || tests.any(has_one)
    }

    /// Whether every way to this goes through some other code in the same function. For code in a
    /// closure, that can also be before the closure.
    pub(crate) fn is_always_behind(self, other: Code<'a>) -> bool {
        let tree = &self.source().tree;
        let mut orders = self.orders_around();
        orders.any(|(order, _, node)| order.is_always_behind(tree, node, other.place.node))
    }

    /// Whether a function of the project can stop with a `panic!` or `assert!` when this calls it.
    pub(crate) fn can_panic(self) -> bool {
        let functions = self.possible_bodies().unwrap_or_default();
        functions.into_iter().any(Code::has_panic)
    }

    /// The same for the function itself.
    pub(crate) fn has_panic(self) -> bool {
        let is_panic = |exit: &crate::Exit| exit.kind == ExitKind::Panic;
        let find = || self.exits_without(|_| false).iter().any(is_panic);
        self.sources().answer(self.place, Question::CanPanic, find)
    }

    /// Whether a function of the project that this calls makes an error itself, with an `Err(..)`, a
    /// `bail!` or the like. That can also be in a method that it calls on `self`. One that only has a
    /// `?` passes on the error of something else.
    pub(crate) fn can_make_error(self) -> bool {
        let is_error = |code: Code| {
            code.is_for_good() == Some(false)
                || matches!(code.name(), "ok_or" | "ok_or_else")
                || ends(code.project(), code.place).is_some_and(|(kind, _)| kind == ExitKind::Error)
        };
        let bodies = |code: Code<'a>| code.possible_bodies().unwrap_or_default();
        let is_on_self = |code: &Code<'a>| code.receiver().is_some_and(|on| on.text() == "self");
        let find = |function: Code<'a>| {
            let mut known = HashSet::new();
            let mut todo = vec![function];
            while let Some(function) = todo.pop() {
                if !known.insert(function.place) {
                    continue;
                }
                if known.len() > MAX_METHODS || function.inside().any(is_error) {
                    return true;
                }
                todo.extend(function.inside().filter(is_on_self).flat_map(bodies));
            }
            false
        };
        bodies(self).into_iter().any(|function| {
            let sources = function.sources();
            sources.answer(function.place, Question::MakesError, || find(function))
        })
    }

    /// Whether this is a closure such as `|e| exit(1)` or the name of such a function, which never
    /// gives anything.
    pub(crate) fn never_comes_back(self) -> bool {
        let is_panic = |exit: &crate::Exit| exit.kind == ExitKind::Panic;
        let functions = match self.kind() {
            Kind::Closure { .. } => vec![self],
            Kind::Path { .. } => self.sure_targets(),
            _ => Vec::new(),
        };
        let never_ends = |function: &Code<'a>| {
            let only_panics = || function.exits_without(|_| false).iter().all(is_panic);
            function.result().is_some_and(|ty| ty.text() == "!")
                || function.body().is_some() && only_panics()
        };
        !functions.is_empty() && functions.iter().all(never_ends)
    }

    /// Whether this is an `Err(..)`, or a call of a function such as
    /// `fn deny() -> Result<(), E> { Err(E) }`. The same for the name of one, and for a closure.
    pub(crate) fn always_fails(self) -> bool {
        let is_error = |exit: &crate::Exit| exit.kind == ExitKind::Error;
        let only_fails = |exits: &[crate::Exit]| !exits.is_empty() && exits.iter().all(is_error);
        let calls_one = |code: Code<'a>| {
            let functions = code.sure_targets();
            let fails = |function: &Code<'a>| only_fails(&function.exits_without(|_| false));
            !functions.is_empty() && functions.iter().all(fails)
        };
        if let Kind::Closure { .. } = self.kind() {
            let mut exits = self.exits_without(|_| false);
            exits.retain(|exit| !exit.value().is_some_and(calls_one));
            return exits.iter().all(is_error);
        }
        let is_err = |value: &Code| value.is_for_good() == Some(false);
        self.last_values().iter().all(is_err) || calls_one(self)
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

impl<'a> ErrorEnd<'a> {
    fn of(start: Value<'a>, none_is_error: bool) -> Self {
        let mut end = ErrorEnd::default();
        // For a call where nobody knows the type.
        let mut without_error = Vec::new();
        let mut is_asked = false;
        let mut known = HashSet::new();
        let mut todo = vec![start];
        while let Some(mut value) = todo.pop() {
            if known.len() + todo.len() > MAX_STEPS {
                end.is_lost = true;
                return end;
            }
            if !known.insert(value.code) {
                continue;
            }
            value.look(none_is_error);
            if value.can_fail == Some(false)
                && let Some(done) = value.done
            {
                end.seen.push(done);
                end.runs.extend(value.ran);
                continue;
            }
            for next in value.next() {
                let (value, how) = match next {
                    Next::To(value) => {
                        todo.push(value);
                        continue;
                    }
                    Next::Ends(value, how) => (value, how),
                };
                end.runs.extend(value.ran_until(how));
                end.is_lost |= matches!(how, End::Lost);
                match how {
                    End::Asked(at) => {
                        is_asked = true;
                        end.seen.extend(value.outside(at));
                    }
                    End::Given(at) if value.has_error() => end.seen.extend(value.outside(at)),
                    // Without a type, there is most likely no error.
                    End::Given(_) | End::Unused | End::Lost if !value.has_error() => {
                        without_error.extend(value.done);
                    }
                    _ => {}
                }
            }
        }
        if !is_asked {
            end.seen.extend(without_error);
        }
        end
    }
}

impl<'a> Spot<'a> {
    /// Whether a call always ran before this. `calls` are all the calls that this knows something
    /// about, as one of them can be in each branch of an `if`.
    pub fn is_behind(&self, calls: &[Code<'a>]) -> bool {
        self.is_direct
            || calls.iter().any(|&call| self.code.is_always_behind(call))
            || calls.len() > 1 && self.code.is_always_after(|code| calls.contains(&code))
    }

    /// Whether nothing else runs between the call and this, so that the call itself is as good.
    pub fn is_right_after(&self, call: Code<'a>) -> bool {
        self.is_direct && !self.runs_between(call)
    }

    /// Whether something else runs before this looks at the call, as the `go()` in
    /// `save(check(), go())` and `(check(), go())`.
    fn runs_between(&self, call: Code<'a>) -> bool {
        let end = call.span().end;
        let mut inside = self.code.inside();
        inside.any(|code| code.is_call() && code.span().start >= end)
    }
}
