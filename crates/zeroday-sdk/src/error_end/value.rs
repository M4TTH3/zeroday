//! A value that has the error of a call in it.

use zeroday_ast::{ExitKind, LIST, TUPLE, Type, is_task};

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
    /// The call itself.
    pub call: Code<'a>,
    pub code: Code<'a>,
    /// Whether somebody still has to wait for it. If it did not run yet, it is a future. If not, it
    /// is a task, see [`Value::is_task`].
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
    /// See [`Spot::or`].
    pub or: Option<Code<'a>>,
    /// The `x` in `x && y`, because `y` only runs after a look at `x`.
    pub asked: Option<Spot<'a>>,
    /// Whether an `Ok`, a `Some` or a `true` in here says that the call went well. If this is `false`,
    /// it says that it failed, as with `value.is_err()`. `None` if it can be about something else.
    pub good_if: Option<bool>,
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
    pub fn of(call: Code<'a>, none_is_error: bool) -> Self {
        let ty = call.type_of();
        let way = ty.as_ref().map(Way::of).unwrap_or_default();
        let here = Spot {
            code: call,
            is_direct: true,
            or: None,
        };
        let ran = Run {
            at: Some(here),
            how: How::Here,
        };
        Value {
            call,
            code: call,
            is_waiting: way.is_waiting,
            given: None,
            is_sure: true,
            can_fail: way.given.and_then(|ty| type_can_fail(ty, none_is_error)),
            around: way.around,
            ran: (!way.is_waiting || way.is_task).then_some(ran),
            done: None,
            is_direct: true,
            or: None,
            asked: None,
            good_if: Some(true),
            last: None,
            inside: Vec::new(),
        }
    }

    /// The same for a block in which every way goes past a call that went well, or gives an error. It
    /// only runs when somebody waits for it. `is_done` finds the calls.
    pub fn of_block(block: Code<'a>, is_done: impl Fn(Code<'a>) -> bool) -> Self {
        let exits = block.exits_without(|_| false);
        let given = exits.iter().filter(|exit| !exit.is_error());
        let given = given.filter_map(|exit| exit.value());
        // In `check().await?; save().await`, the last line is only about the `save`.
        let given = given.filter(|given| given.can_depend_on(block, &is_done));
        let given: Vec<Code> = given.collect();
        // If nobody knows the type, there can be another `Result` around it, as with a `timeout`.
        let ty = given.iter().find_map(|given| given.type_of());
        let around = match &ty {
            Some(ty) => Way::of(ty).around,
            None if given.is_empty() => Vec::new(),
            None => vec![Around::Other],
        };
        let is_error = exits.iter().any(|exit| exit.is_error());
        let is_open = |given: &Code| can_fail(*given, true) != Some(false);
        Value {
            is_waiting: true,
            can_fail: Some(is_error || !around.is_empty() || given.iter().any(is_open)),
            around,
            ran: None,
            ..Value::of(block, true)
        }
    }

    /// Finds out more from the type of the code that the value is in now.
    pub fn look(&mut self, none_is_error: bool) {
        if self.around.is_empty() {
            let can_fail = || can_fail(self.code, none_is_error);
            self.can_fail = self.can_fail.or_else(can_fail);
        }
        if self.only_other_can_fail() {
            self.around.clear();
            self.can_fail = Some(true);
        }
        if self.ran.is_some() && self.done.is_none() && !self.has_other_error() {
            self.done = self.outside(self.code);
        }
    }

    /// Whether there can be an error in here, as far as we know.
    pub fn has_error(&self) -> bool {
        self.can_fail == Some(true) || self.has_other_error()
    }

    /// Whether this is a task that nobody waited for yet. It already runs, so all that somebody can
    /// ask it is about something else, such as whether it is done.
    pub fn is_task(&self) -> bool {
        self.is_waiting && self.ran.is_some()
    }

    /// Whether the call has no error, and there is one of a task or a `timeout` around it. That one
    /// then says whether the call got to its end, so it is as good as an own one.
    fn only_other_can_fail(&self) -> bool {
        let items = self.around.split_last().map_or(&[][..], |(_, items)| items);
        !self.is_waiting
            && self.can_fail == Some(false)
            && self.around.last() == Some(&Around::Other)
            && items.iter().all(|around| matches!(around, Around::Item(_)))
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
            or: self.or,
        };
        for inside in self.inside.iter().rev() {
            if !inside.always || !inside.always_gets_to(spot.code) {
                return None;
            }
            spot = Spot {
                code: inside.by,
                is_direct: false,
                ..spot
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
            or: self.or,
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

    /// The same, if only one of some branches gives it. If the call is in there too, it does not run
    /// for the others. If not, the others have to give an error or leave, so that `Ok(())` in one of
    /// them does not say that the call went well.
    pub fn in_a_branch(&self, code: Code<'a>) -> Next<'a> {
        let is_fine = |value: Code<'a>| {
            self.code.contains(value) || value.is_for_good() == Some(false) || value.always_leaves()
        };
        let is_arm = matches!(code.kind(), Kind::Arm { .. });
        let all = code.parent().filter(|by| is_arm || by.is_select());
        let mut values = all.unwrap_or(code).last_values().into_iter();
        if !self.code.contains(self.call) && !values.all(is_fine) {
            return self.ends(End::Lost);
        }
        Next::To(Value {
            code,
            is_direct: false,
            ..self.clone()
        })
    }

    /// Somebody waits for it here, and a future runs to its end.
    pub fn runs(&mut self, at: Code<'a>) {
        // One after the other, so only a loop around this runs all of them.
        let is_one = self.around.last() == Some(&Around::Next);
        if !self.is_task() {
            // It runs, also if somebody else can give the `Ok`.
            let at = self.outside(at).map(|spot| Spot { or: None, ..spot });
            self.ran = Some(Run {
                at: at.filter(|_| !is_one),
                how: if self.is_sure { How::Here } else { How::Maybe },
            });
        }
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
        // The `?` in `builder.spawn(..)?` only says that the task did start.
        if self.is_task() {
            return self.at(code);
        }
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
        // After `let is_fine = is_admin || value`, a yes can be about the other one.
        if self.good_if.is_none() {
            return vec![self.ends(End::Lost)];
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
    type_can_fail(ty.awaited().unwrap_or(&ty), none_is_error)
}

fn type_can_fail(ty: &Type, none_is_error: bool) -> Option<bool> {
    let can_fail = is_result(ty) || none_is_error && is_called(ty, "Option");
    ty.is_known().then_some(can_fail)
}

fn is_called(ty: &Type, wanted: &str) -> bool {
    ty.names()
        .any(|name| name.rsplit("::").next() == Some(wanted))
}

/// Whether this is a `Result`, or one of a library such as `RedisResult`.
fn is_result(ty: &Type) -> bool {
    ty.names().any(|name| name.ends_with("Result"))
}

/// How to get to the error in a value of some type.
#[derive(Default)]
pub(super) struct Way<'t> {
    /// Whether somebody has to wait for it.
    is_waiting: bool,
    /// Whether it already runs, because this is a task.
    pub is_task: bool,
    /// There is something in a `Vec<Result<..>>` and in a `JoinHandle<Result<..>>`.
    around: Vec<Around>,
    /// What the call gives in the end.
    given: Option<&'t Type>,
}

impl<'t> Way<'t> {
    pub fn of(ty: &'t Type) -> Self {
        let mut ty = ty;
        let mut way = Way::default();
        // A `LoginResult` in there is most likely a type of its own, and a `RedisResult<()>` is not.
        let is_inside =
            |ty: &Type| is_result(ty) && (is_called(ty, "Result") || !ty.args.is_empty());
        let has_task = |ty: &Type| ty.with_parts().any(is_a_task);
        let has_it = |ty: &Type| ty.with_parts().any(|ty| is_inside(ty) || is_a_task(ty));
        loop {
            if let Some(given) = ty.awaited() {
                way.is_waiting = true;
                ty = given;
                continue;
            }
            let first = ty.args.first();
            // This `Result` says whether the task did start. `Value::taken_out` knows that too.
            if let Some(first) = first.filter(|first| is_result(ty) && has_task(first)) {
                ty = first;
                continue;
            }
            // In a `Result<Vec<Result<..>>, E>`, the first one is the one of the call.
            let is_it = is_result(ty) && !first.is_some_and(is_inside);
            let is_task = is_a_task(ty);
            let number = ty.args.iter().position(|ty| is_task || has_it(ty));
            let Some(number) = number.filter(|_| !is_it) else {
                break;
            };
            way.is_task |= is_task && !way.is_waiting;
            way.is_waiting |= is_task;
            way.around.push(match &*ty.name {
                TUPLE => Around::Item(Some((number, ty.args.len()))),
                "Vec" | "Iterator" | LIST => Around::Item(None),
                _ => Around::Other,
            });
            ty = &ty.args[number];
        }
        way.around.reverse();
        way.given = Some(ty);
        way
    }
}

fn is_a_task(ty: &Type) -> bool {
    ty.names()
        .any(|name| name.rsplit("::").next().is_some_and(is_task))
}
