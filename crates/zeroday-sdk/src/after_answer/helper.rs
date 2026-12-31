//! What a function of the project makes of an answer that it gets.

use zeroday_ast::ExitKind;

use super::case::Case;
use super::facts::Facts;
use crate::{Code, Exit, Kind};

/// How many functions one call can go to. A trait with more of them has no common answer.
const MAX_BODIES: usize = 10;

/// What a call gives for a certain answer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Made<'a> {
    Is(Case<'a>),
    /// It never comes back, as `fn must(self) { assert!(self) }` for a `false`.
    Panics,
    /// We know the whole function, and it can give more than one thing.
    Anything,
    /// It gives the answer to somebody who can panic, and nobody knows when.
    Unsure,
}

/// What a call gives if `input` is this. `None` if nobody knows. It does not look into the
/// functions that this one calls, so that it always comes to an end.
pub(super) fn made_by<'a>(call: Code<'a>, input: Code<'a>, case: Case<'a>) -> Option<Made<'a>> {
    let functions = call.possible_bodies()?;
    if functions.len() > MAX_BODIES {
        return without_a_look(call, input, case);
    }
    let all = functions.into_iter().map(|function| {
        let mut inputs = call.args_for(function).into_iter();
        let (param, _) = inputs.find(|(_, given)| *given == input)?;
        of_function(function, param, case)
    });
    let all: Vec<Option<Made>> = all.collect();
    if all.contains(&Some(Made::Unsure)) {
        return Some(Made::Unsure);
    }
    let all: Option<Vec<Made>> = all.into_iter().collect();
    all?.into_iter().reduce(Made::or)
}

/// The same for a call that we do not look into. It only matters whether that can panic.
pub(super) fn without_a_look<'a>(call: Code<'a>, _: Code<'a>, _: Case<'a>) -> Option<Made<'a>> {
    call.can_panic().then_some(Made::Unsure)
}

impl Made<'_> {
    /// If one of both can be.
    fn or(self, other: Self) -> Self {
        match (self, other) {
            _ if self == other => self,
            (Made::Is(one), Made::Is(other))
                if [one, other].map(Case::is_good) == [Some(true); 2] =>
            {
                Made::Is(Case::GOOD)
            }
            _ => Made::Anything,
        }
    }
}

fn of_function<'a>(function: Code<'a>, param: Code<'a>, case: Case<'a>) -> Option<Made<'a>> {
    // Nobody knows what comes out. If there is a panic in it, that can be because of the answer.
    let nobody_knows = || function.has_panic().then_some(Made::Unsure);
    // In `fn f(Decision { ok }: Decision)`, no variable has the whole answer.
    if !matches!(
        param.pattern().kind(),
        Kind::Binding { .. } | Kind::Path { .. }
    ) {
        return nobody_knows();
    }
    let facts = Facts::after(param, case, &[], without_a_look);
    if facts.can_stop {
        return Some(Made::Unsure);
    }
    let questions = facts.questions_about_unknown();
    if facts.is_unsure || questions.is_asked() {
        return nobody_knows();
    }
    if !questions.exits.is_empty() {
        return None;
    }
    // An input is in no loop, so there is no next round.
    let [now, _] = facts.ways(&|_| false);
    let is_option = matches!(*function.kind(), Kind::Function { result: Some(result), .. }
        if function.at(result).name() == "Option");
    let mut made = None;
    for (node, kind) in now.exits {
        let code = function.at(node);
        let value = Exit { code, kind }.value();
        let one = match (kind, code.kind()) {
            (ExitKind::Panic, _) => Made::Panics,
            (_, Kind::OrReturn { .. }) if is_option => Made::Is(Case::NONE),
            // Also a `bail!(..)`.
            (ExitKind::Error, _) => Made::Is(Case::ERR),
            _ => match value {
                Some(value) => made_of(value, &facts, case)?,
                None => Made::Anything,
            },
        };
        // A panic of something else, such as an `expect` for the config, says nothing.
        made = Some(match made {
            None | Some(Made::Panics) => one,
            Some(before) if one == Made::Panics => before,
            Some(before) => before.or(one),
        });
    }
    // After `if !ok { error = Some(e); }`, it is in a variable that we do not follow.
    let is_kept = || !function.changes_inside(|at| facts.decides(at)).is_empty();
    made.filter(|made| *made != Made::Anything || !is_kept())
}

/// What a function gives with this value. `None` if it can be the answer, and nobody knows.
fn made_of<'a>(value: Code<'a>, facts: &Facts<'a>, case: Case) -> Option<Made<'a>> {
    match facts.value_of(value) {
        known if known.is_known() => Some(Made::Is(known)),
        _ if always_fails(value) => Some(Made::Is(Case::ERR)),
        _ if value.inside().any(|part| facts.is_about(part)) => None,
        // In `if !ok { return refuse(); }`, it is an error most of the time.
        _ if case.is_no() && facts.decides(value) => None,
        _ => Some(Made::Anything),
    }
}

/// Whether a call goes to a function such as `fn refuse() -> Result<(), E> { Err(E) }`.
fn always_fails(call: Code) -> bool {
    let functions = call.sure_targets();
    let fails = |function: &Code| {
        let exits = function.exits_without(|_| false);
        !exits.is_empty() && exits.iter().all(|exit| exit.kind == ExitKind::Error)
    };
    call.is_call() && !functions.is_empty() && functions.iter().all(fails)
}
