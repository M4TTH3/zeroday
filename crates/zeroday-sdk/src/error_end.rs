//! Where the future that a call gives runs, and where somebody looks at its error.
//!
//! This is one walk that follows what a call gives through variables, lists, `join!`, `timeout` and
//! so on. All that is about one library is in [`zeroday_ast::waits`] and [`zeroday_ast::listed`].

mod step;
mod taken;
mod value;

use std::collections::HashSet;

use value::Value;
use zeroday_ast::ExitKind;

use crate::sources::Question;
use crate::{Code, Kind};

/// So that strange code does not take forever. After that, nobody looks at the error, as far as we
/// know.
const MAX_STEPS: usize = 1_000;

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
        let mut end = ErrorEnd::default();
        // For a call where nobody knows the type.
        let mut without_error = Vec::new();
        let mut is_asked = false;
        let mut known = HashSet::new();
        let mut todo = vec![Value::of(self)];
        while let Some(mut value) = todo.pop() {
            if known.len() + todo.len() > MAX_STEPS {
                end.seen.clear();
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
    /// `save(check(), go())`.
    fn runs_between(&self, call: Code<'a>) -> bool {
        let end = call.span().end;
        let mut around = call.around().take_while(|code| self.code.contains(*code));
        around.any(|code| {
            let later = code
                .args()
                .into_iter()
                .filter(|arg| arg.span().start >= end);
            let mut inside = later.flat_map(Code::inside);
            inside.any(Code::is_call)
        })
    }
}
