//! A value that has the error of a call in it.

use zeroday_ast::ExitKind;

use super::{End, How, Next, Run, Spot};
use crate::{Code, Kind};

/// What is around the error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Around {
    /// A `Result` or an `Option` of something else, as after `timeout(limit, check()).await`.
    Other,
    /// It is one of several. If we know which one, this has its number and how many there are.
    Item(Option<(usize, usize)>),
    /// The `Some` that a list gives for one item after the other, with a `None` after the last one.
    Next,
}

/// Some code that runs for each item of a list, or for what is in a `Result`.
#[derive(Clone, Copy)]
pub(super) struct Inside<'a> {
    /// The pattern of a loop, or a closure.
    pub start: Code<'a>,
    /// The loop, or the call that gets the closure. After that, all items had their turn.
    pub by: Code<'a>,
    /// Whether it runs in any case. The closure in `x.map(|r| ..)` does not if `x` is an error.
    pub always: bool,
    /// What is around the value of a closure when it comes out.
    pub again: Option<Around>,
}

/// Where the error of a call is.
#[derive(Clone)]
pub(super) struct Value<'a> {
    pub code: Code<'a>,
    /// Whether this is a future that did not run yet.
    pub is_waiting: bool,
    /// What got the future, if nobody knows what that does with it.
    pub given: Option<Spot<'a>>,
    /// Whether nothing can stop the future before its end.
    pub is_sure: bool,
    /// What is around the error, from the inside to the outside.
    pub around: Vec<Around>,
    /// Whether the call can fail. `None` if nobody knows.
    pub can_fail: Option<bool>,
    pub ran: Option<Run<'a>>,
    /// From where on it surely went well, if the call cannot fail.
    pub done: Option<Spot<'a>>,
    /// See [`Spot::is_direct`].
    pub is_direct: bool,
    /// The `x` in `x && y`, because `y` only runs after a look at `x`.
    pub asked: Option<Spot<'a>>,
    /// The last line of a block or a branch that has this value. A function ends there, and not after
    /// the block.
    pub last: Option<Spot<'a>>,
    pub inside: Vec<Inside<'a>>,
}

impl<'a> Inside<'a> {
    /// Whether each item gets to `at` before the next one has its turn, and none is left out.
    pub fn always_gets_to(&self, at: Code<'a>) -> bool {
        if matches!(self.start.kind(), Kind::Closure { .. }) {
            let exits = self.start.exits_without(|code| code == at);
            return exits.iter().all(|exit| exit.kind == ExitKind::Panic);
        }
        let is_break = |exit: &crate::Exit| exit.kind == ExitKind::Break;
        let body = self.by.body();
        let has_break = body.is_none_or(|body| body.ways_out().iter().any(is_break));
        let after = self.start.code_after(|code| code == at);
        !has_break && !after.contains(&self.start)
    }
}

impl<'a> Value<'a> {
    pub fn of(call: Code<'a>) -> Self {
        let is_waiting = call.type_of().is_some_and(|ty| ty.awaited().is_some());
        let here = Spot {
            code: call,
            is_direct: true,
        };
        let ran = Run {
            at: Some(here),
            how: How::Here,
        };
        Value {
            code: call,
            is_waiting,
            given: None,
            is_sure: true,
            around: Vec::new(),
            can_fail: None,
            ran: (!is_waiting).then_some(ran),
            done: None,
            is_direct: true,
            asked: None,
            last: None,
            inside: Vec::new(),
        }
    }

    /// Finds out more from the type of the code that the value is in now.
    pub fn look(&mut self, none_is_error: bool) {
        if self.around.is_empty() {
            let can_fail = || can_fail(self.code, none_is_error);
            self.can_fail = self.can_fail.or_else(can_fail);
        }
        if self.ran.is_some() && self.done.is_none() && !self.has_other_error() {
            self.done = self.outside(self.code);
        }
    }

    /// Whether there can be an error in here, as far as we know.
    pub fn has_error(&self) -> bool {
        self.can_fail == Some(true) || self.has_other_error()
    }

    /// Whether something else can fail as well. Then nobody knows whether the call got to its end.
    fn has_other_error(&self) -> bool {
        let is_error = |around: &Around| !matches!(around, Around::Item(_));
        self.around.iter().any(is_error)
    }

    /// The same as code behind everything that runs for one item, or for what is in a `Result`.
    /// `None` if some items do not get there.
    pub fn outside(&self, at: Code<'a>) -> Option<Spot<'a>> {
        let mut spot = Spot {
            code: at,
            is_direct: self.is_direct,
        };
        for inside in self.inside.iter().rev() {
            if !inside.always || !inside.always_gets_to(spot.code) {
                return None;
            }
            spot = Spot {
                code: inside.by,
                is_direct: false,
            };
        }
        Some(spot)
    }

    /// Where it did run, if it ends like this.
    pub fn ran_until(&self, end: End<'a>) -> Option<Run<'a>> {
        let elsewhere = |at| Run {
            at,
            how: How::Elsewhere,
        };
        match (self.ran, self.given, end) {
            (Some(run), ..) => Some(run),
            (None, Some(call), _) => Some(elsewhere(Some(call))),
            // The caller waits for it.
            (None, None, End::Given(at)) => Some(elsewhere(self.outside(at))),
            _ => None,
        }
    }

    pub fn spot(&self) -> Spot<'a> {
        Spot {
            code: self.code,
            is_direct: self.is_direct,
        }
    }

    /// The same value in other code.
    pub fn at(&self, code: Code<'a>) -> Next<'a> {
        Next::To(Value {
            code,
            ..self.clone()
        })
    }

    pub fn ends(&self, end: End<'a>) -> Next<'a> {
        Next::Ends(self.clone(), end)
    }

    /// The same, if only one of some branches gives it.
    pub fn in_a_branch(&self, code: Code<'a>) -> Next<'a> {
        Next::To(Value {
            code,
            is_direct: false,
            ..self.clone()
        })
    }

    /// The future runs to its end here.
    pub fn runs(&mut self, at: Code<'a>) {
        // One after the other, so only a loop around this runs all of them.
        let is_one = self.around.last() == Some(&Around::Next);
        self.ran = Some(Run {
            at: self.outside(at).filter(|_| !is_one),
            how: if self.is_sure { How::Here } else { How::Maybe },
        });
        self.is_waiting = false;
        self.done = None;
    }

    /// It is in a `Result` of something else now.
    pub fn in_other(&mut self) {
        self.around.push(Around::Other);
        self.done = None;
    }

    /// Somebody takes out what is in a `Result`. If that is not one of something else, `at` looks at our
    /// error.
    pub fn taken_out(mut self, code: Code<'a>, at: Code<'a>) -> Next<'a> {
        match self.around.pop() {
            Some(Around::Other) => self.at(code),
            Some(Around::Next) => self.ends(End::Lost),
            Some(Around::Item(_)) | None => self.ends(End::Asked(at)),
        }
    }

    /// The places that use a variable, a field or a list which has the value since `by` ran. Only a
    /// list keeps all values of a loop, and the others keep the last one.
    pub fn used_at(&self, uses: Vec<Code<'a>>, by: Code<'a>, is_list: bool) -> Vec<Next<'a>> {
        if uses.is_empty() {
            return vec![self.ends(End::Unused)];
        }
        let next = uses.into_iter().map(|code| {
            let mut value = Value {
                code,
                is_direct: false,
                asked: None,
                ..self.clone()
            };
            // It leaves a loop with this variable.
            while let Some(inside) = value.inside.pop_if(|inside| !inside.by.contains(code)) {
                if !is_list || !inside.always || !inside.always_gets_to(by) {
                    return value.ends(End::Lost);
                }
            }
            Next::To(value)
        });
        next.collect()
    }
}

/// Whether a value of this type can be an error. `None` if nobody knows the type.
fn can_fail(code: Code, none_is_error: bool) -> Option<bool> {
    let Some(ty) = code.type_of() else {
        // A `fn log(x: X) { .. }` has none, and is no future either.
        let functions = code.possible_bodies().unwrap_or_default();
        let gives_nothing = |function: &Code| function.result().is_none();
        let is_sure = !functions.is_empty() && functions.iter().all(gives_nothing);
        return is_sure.then_some(false);
    };
    let ty = ty.awaited().unwrap_or(&ty);
    let is_error = |name: &str| match name.rsplit("::").next() {
        Some("Result") => true,
        Some("Option") => none_is_error,
        _ => false,
    };
    ty.is_known().then(|| ty.names().any(is_error))
}
