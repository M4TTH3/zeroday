//! Finds out whether an answer can only be so if a check said yes.
//!
//! It starts with some code that has to run, or with a value that has to be `true`, and goes
//! back to what that was made from. Each [`Goal`] holds if some or all of the next ones do. If it
//! gets too long, the answer is no, which only gives one report more.

use std::collections::HashMap;

use zeroday_ast::{ExitKind, Gives, NodeId, gives};

use super::facts::{about_variable, before, for_a_test, runs_for_a_yes};
use super::goal::{Goal, Needs, Says};
use super::yes::says_enough;
use super::{Helpers, Wanted};
use crate::macro_checks::Checked;
use crate::{Code, Kind};

/// How many goals to look at for one question. Real code has less than a hundred.
const MAX_GOALS: usize = 2_000;

/// What somebody asks about some code.
pub(super) struct Question<'q, 'a> {
    pub is_check: &'q dyn Fn(Code<'a>) -> bool,
    pub wanted: Wanted,
    pub helpers: &'q Helpers,
}

/// A goal that we are working on.
struct Open<'a> {
    goal: Goal<'a>,
    /// Whether it needs all of the next ones, or one of them.
    is_all: bool,
    next: std::vec::IntoIter<Goal<'a>>,
}

pub(super) fn is_proven<'a>(goal: Goal<'a>, question: &Question<'_, 'a>) -> bool {
    let open = |goal: Goal<'a>| {
        let (is_all, next) = match needs_of(goal, question) {
            Needs::All(next) => (true, next),
            Needs::Any(next) => (false, next),
        };
        Open {
            goal,
            is_all,
            next: next.into_iter(),
        }
    };
    // What we know so far. One that we still work on does not hold, so nothing can prove itself.
    let mut known = HashMap::from([(goal.key(), false)]);
    let mut stack = vec![open(goal)];
    let mut holds = false;
    while let Some(top) = stack.last_mut() {
        let Some(next) = top.next.next() else {
            // None of them said the opposite before.
            holds = top.is_all;
            known.insert(top.goal.key(), holds);
            stack.pop();
            settle(&mut stack, holds);
            continue;
        };
        match known.get(&next.key()) {
            Some(&holds) => settle(&mut stack, holds),
            None if known.len() >= MAX_GOALS => return false,
            None => {
                known.insert(next.key(), false);
                stack.push(open(next));
            }
        }
    }
    holds
}

/// Tells the last open goal whether one that it needs holds. If that is enough to know the
/// answer, it does not ask for the others.
fn settle(stack: &mut [Open], holds: bool) {
    if let Some(top) = stack.last_mut()
        && holds != top.is_all
    {
        top.is_all = holds;
        top.next = Vec::new().into_iter();
    }
}

fn needs_of<'a>(goal: Goal<'a>, question: &Question<'_, 'a>) -> Needs<'a> {
    match goal {
        Goal::Runs(code) => {
            let mut facts = before(code);
            facts.extend(runs_for_a_yes(code));
            Needs::Any(facts)
        }
        Goal::Exit(value, says) => Needs::Any(vec![Goal::Value(value, says), Goal::Runs(value)]),
        Goal::Gives(function, says) => each_way_out(function, says),
        Goal::Value(value, says) if cannot_be(value, says) => Needs::NOTHING,
        Goal::Value(_, says) if !says.is_good() && says.is.is_none() => Needs::NEVER,
        Goal::Value(value, says) if (question.is_check)(value) => {
            match says_enough(value, says, question.wanted) {
                true => Needs::NOTHING,
                false => Needs::NEVER,
            }
        }
        Goal::Value(value, says) => value_needs(value, says, question),
    }
}

/// Whether a value never says this, such as an `Err(..)` for something that has to be `Ok`.
fn cannot_be(value: Code, says: Says) -> bool {
    let (mut value, mut says) = (value, says);
    while says.is_good() {
        match value.is_for_good() {
            Some(false) => return true,
            Some(true) if value.args().len() == 1 => {
                value = value.args()[0];
                says = says.inside();
            }
            _ => return gives_nothing(value),
        }
    }
    match value.text() {
        "true" => says.is == Some(false),
        "false" => says.is == Some(true),
        _ => gives_nothing(value),
    }
}

/// Whether this never gets to its end, as in `{ return x; }`. The last value of a function does,
/// although nothing comes after it.
fn gives_nothing(value: Code) -> bool {
    value.always_leaves() && value.exits_without(|_| false).is_empty()
}

/// What has to hold on each way out of a function or closure that says something.
fn each_way_out<'a>(function: Code<'a>, says: Says) -> Needs<'a> {
    let mut goals = Vec::new();
    for exit in function.exits_without(|_| false) {
        let is_end = matches!(exit.kind, ExitKind::End | ExitKind::Return);
        match exit.value().filter(|_| is_end) {
            _ if exit.kind == ExitKind::Panic => {}
            // This gives an `Err` or a `None`.
            _ if exit.kind == ExitKind::Error && says.is_good() => {}
            // Nobody can see what it gives.
            Some(value) if exit.kind == ExitKind::Return && is_macro(value) => return Needs::NEVER,
            Some(value) => goals.push(Goal::Exit(value, says)),
            None => return Needs::NEVER,
        }
    }
    Needs::All(goals)
}

fn is_macro(value: Code) -> bool {
    matches!(value.kind(), Kind::Macro { .. })
}

fn value_needs<'a>(value: Code<'a>, says: Says, question: &Question<'_, 'a>) -> Needs<'a> {
    let same = |node| Needs::All(vec![Goal::Value(value.at(node), says)]);
    match *value.kind() {
        Kind::Borrow { value: inner, .. } => same(inner),
        Kind::Unary { op, value: inner } => match (value.text_of(op), says.opposite()) {
            ("*", _) => same(inner),
            ("!", Some(says)) if !says.is_good() => {
                Needs::All(vec![Goal::Value(value.at(inner), says)])
            }
            _ => Needs::NEVER,
        },
        Kind::OrReturn { value: inner } => {
            Needs::All(vec![Goal::Value(value.at(inner), says.in_good())])
        }
        Kind::Await { value: inner } => {
            Needs::All(vec![Goal::Value(value.at(inner), says.after_await())])
        }
        Kind::Path { .. } => about_variable(value, says),
        Kind::If {
            then,
            otherwise: Some(otherwise),
            ..
        } => each_exit(value, &[then, otherwise], says),
        Kind::Match { ref arms, .. } => {
            let bodies = arms.iter().map(|&arm| match *value.at(arm).kind() {
                Kind::Arm { body, .. } => body,
                _ => arm,
            });
            each_exit(value, &bodies.collect::<Vec<_>>(), says)
        }
        Kind::Block {
            label: None,
            ref body,
            value: Some(last),
        } => {
            let mut exits = vec![last];
            // Each system can have its own, as in `{ #[cfg(unix)] { a } #[cfg(windows)] { b } }`.
            let tree = &value.source().tree;
            if tree.is_conditional(last) {
                exits.extend(body.iter().filter(|&&node| tree.is_conditional(node)));
            }
            each_exit(value, &exits, says)
        }
        Kind::Binary { op, left, right } if !says.is_good() => {
            let is = says.is == Some(true);
            let both = [left, right].map(|side| Goal::Exit(value.at(side), says));
            match (value.text_of(op), is) {
                ("&&", true) | ("||", false) => Needs::Any(both.to_vec()),
                ("&&", false) | ("||", true) => Needs::All(both.to_vec()),
                ("==", _) => is_equal(value.at(left), value.at(right), is),
                ("!=", _) => is_equal(value.at(left), value.at(right), !is),
                _ => Needs::NEVER,
            }
        }
        Kind::Macro { .. } if !says.is_good() => {
            let is = says.is == Some(true);
            match value.compared_by_macro() {
                Some(Checked::Equal([left, right])) => is_equal(left, right, is),
                // An `assert_ne!(a, b)` has a yes for this, and never counted here.
                Some(Checked::NotEqual([left, right])) if !is => is_equal(left, right, true),
                _ => Needs::Any(for_a_test(value, is)),
            }
        }
        Kind::Call { .. } | Kind::MethodCall { .. } => call_needs(value, says, question),
        _ => Needs::NEVER,
    }
}

fn each_exit<'a>(code: Code<'a>, exits: &[NodeId], says: Says) -> Needs<'a> {
    let exits = exits.iter().map(|&exit| Goal::Exit(code.at(exit), says));
    Needs::All(exits.collect())
}

/// For `x == true` and `x == Ok(true)`, if it has to be so or not.
fn is_equal<'a>(left: Code<'a>, right: Code<'a>, is: bool) -> Needs<'a> {
    let mut found = Vec::new();
    for (value, mut other) in [(left, right), (right, left)] {
        let mut good = 0;
        while other.is_for_good() == Some(true) && other.args().len() == 1 {
            other = other.args()[0];
            good += 1;
        }
        let says = match (other.text(), good) {
            ("true", 0) => Says::is(is),
            ("false", 0) => Says::is(!is),
            // If it is not `Ok(true)`, it can still be an `Err`.
            (text, 1..) if is => Says {
                good,
                is: match text {
                    "true" => Some(true),
                    "false" => Some(false),
                    _ => None,
                },
                ..Says::GOOD
            },
            _ => continue,
        };
        found.push(Goal::Value(value, says));
    }
    Needs::Any(found)
}

fn any_of<const N: usize>(goals: [Option<Goal>; N]) -> Needs {
    Needs::Any(goals.into_iter().flatten().collect())
}

/// What a call of a function or method of the project needs, or one that everybody knows.
fn call_needs<'a>(call: Code<'a>, says: Says, question: &Question<'_, 'a>) -> Needs<'a> {
    let bodies = call.possible_bodies().unwrap_or_default();
    if !bodies.is_empty() {
        let Question {
            wanted, helpers, ..
        } = *question;
        let is_yes = says_enough(call, says, wanted);
        let is_no = (says.opposite()).is_some_and(|says| says_enough(call, says, wanted));
        let is_helper = |body: &Code| {
            is_yes && helpers.yes.contains(&body.place) || is_no && helpers.no.contains(&body.place)
        };
        return match bodies.iter().all(is_helper) {
            true => Needs::NOTHING,
            false => Needs::NEVER,
        };
    }
    // A method of a trait that nobody has here.
    if call.is_own_method() {
        return Needs::NEVER;
    }
    let args = call.args();
    // `Ok(x)`
    if call.is_for_good() == Some(true) && says.is_good() && args.len() == 1 {
        return Needs::All(vec![Goal::Value(args[0], says.inside())]);
    }
    let Some(on) = call.receiver() else {
        return Needs::NEVER;
    };
    let same = Needs::All(vec![Goal::Value(on, says)]);
    let good = Goal::Value(on, Says::GOOD);
    let is_true = says == Says::is(true);
    // What a closure gives, or what something is if there is no closure.
    let given = |index: usize, says| {
        let given = *args.get(index)?;
        Some(match given.kind() {
            Kind::Closure { .. } => Goal::Gives(given, says),
            _ => Goal::Value(given, says),
        })
    };
    match (call.name(), says.is_good()) {
        ("is_ok" | "is_some", _) if is_true => Needs::All(vec![good]),
        ("is_err" | "is_none", _) if says == Says::is(false) => Needs::All(vec![good]),
        ("is_ok_and" | "is_some_and", _) if is_true => any_of([Some(good), given(0, says)]),
        ("unwrap_or_default", _) if is_true || says.is_good() => {
            Needs::All(vec![Goal::Value(on, says.in_good())])
        }
        // `check(x).map_or(false, |yes| yes)`
        ("map_or" | "map_or_else", _) => {
            let is_never_so = |other: Code<'a>| match each_way_out(other, says) {
                Needs::All(ways) if matches!(other.kind(), Kind::Closure { .. }) => {
                    let mut ways = ways.into_iter();
                    ways.all(|way| matches!(way, Goal::Exit(value, _) if cannot_be(value, says)))
                }
                _ => cannot_be(other, says),
            };
            match args.first().is_some_and(|&other| is_never_so(other)) {
                true => any_of([Some(good), given(1, says)]),
                false => Needs::NEVER,
            }
        }
        ("unwrap_or" | "unwrap_or_else", _) => match given(0, says) {
            Some(other) => Needs::All(vec![Goal::Value(on, says.in_good()), other]),
            None => Needs::NEVER,
        },
        // A `then` with an input is the one of a future, which also runs for an `Err`.
        ("then" | "then_some", true) if args.first().is_some_and(|x| x.params().is_empty()) => {
            let of_value = given(0, says.inside());
            let of_check = Some(Goal::Value(on, Says::is(true)));
            any_of([of_check, of_value])
        }
        // With an `.await`, the `map` of a future runs for an `Err` too.
        ("map", true) if !says.is_awaited => any_of([Some(good), given(0, says.inside())]),
        ("and_then" | "and", true) => {
            let is_awaited = says.is_awaited;
            let good = Says {
                is_awaited,
                ..Says::GOOD
            };
            any_of([Some(Goal::Value(on, good)), given(0, says)])
        }
        ("filter", true) => any_of([Some(Goal::Value(on, says)), given(0, Says::is(true))]),
        (name, is_good) => match gives(name) {
            Some(Gives::Same | Gives::Around) => same,
            Some(Gives::Inside) => Needs::All(vec![Goal::Value(on, says.in_good())]),
            Some(Gives::OtherError | Gives::Itself) if is_good => same,
            _ => Needs::NEVER,
        },
    }
}
