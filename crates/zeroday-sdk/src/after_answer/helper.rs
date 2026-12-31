//! What a function of the project makes of an answer that it gets.

use zeroday_ast::ExitKind;

use super::case::Case;
use super::facts::{Facts, given_by};
use crate::{Code, Kind};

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
}

/// What a call gives if `input` is this. `None` if nobody knows. It does not look into the
/// functions that this one calls, so that it always comes to an end.
pub(super) fn made_by<'a>(call: Code<'a>, input: Code<'a>, case: Case<'a>) -> Option<Made<'a>> {
    let functions = call.possible_bodies()?;
    if functions.len() > MAX_BODIES {
        return None;
    }
    let mut all = functions.into_iter().map(|function| {
        let mut inputs = call.args_for(function).into_iter();
        let (param, _) = inputs.find(|(_, given)| *given == input)?;
        of_function(function, param, case)
    });
    let first = all.next()??;
    all.try_fold(first, |one, other| Some(one.or(other?)))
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
    // In `fn f(Decision { ok }: Decision)`, no variable has the whole answer.
    if !matches!(
        param.pattern().kind(),
        Kind::Binding { .. } | Kind::Path { .. }
    ) {
        return None;
    }
    let facts = Facts::after(param, case, &[], |_, _, _| None);
    let asked = facts.asked_about_unknown();
    if !asked.questions.is_empty() || !asked.exits.is_empty() {
        return None;
    }
    let [now, next_round] = facts.ways(&|_| false);
    if !next_round.exits.is_empty() {
        return None;
    }
    let is_option = matches!(*function.kind(), Kind::Function { result: Some(result), .. }
        if function.at(result).name() == "Option");
    let mut made = None;
    for (node, kind) in now.exits {
        let exit = given_by(function.at(node));
        let one = match (kind, exit.kind()) {
            (ExitKind::Panic, _) => Made::Panics,
            (_, Kind::OrReturn { .. }) if is_option => Made::Is(Case::NONE),
            (_, Kind::OrReturn { .. }) => Made::Is(Case::ERR),
            _ => match facts.value_of(exit) {
                known if known.is_known() => Made::Is(known),
                _ if exit.inside().any(|part| facts.is_about(part)) => return None,
                _ => Made::Anything,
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
