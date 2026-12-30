//! Finds out whether an answer can only be so if a check said yes.
//!
//! It starts with some code that has to run, or with a value that has to be `true`, and goes
//! back to what that was made from. Each [`Goal`] holds if some or all of the next ones do. If it
//! gets too long, the answer is no, which only gives one report more.

use std::collections::HashMap;

use zeroday_ast::{Gives, NodeId, Place, gives};

use super::Helpers;
use super::facts::{about_variable, before, for_a_test, runs_for_a_yes};
use crate::{Code, Kind, Type};

/// How many goals to look at for one question. Real code has less than a hundred.
const MAX_GOALS: usize = 2_000;

/// What somebody knows about a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct Says {
    /// How many `Ok(..)` or `Some(..)` are around it for sure. For `x?` that goes well, `x` has
    /// one more than what comes out.
    good: usize,
    /// What is in there, if somebody asked for `true` or `false`.
    is: Option<bool>,
    /// Whether this is about what comes out of a future after an `.await`.
    is_awaited: bool,
}

impl Says {
    pub const GOOD: Says = Says {
        good: 1,
        is: None,
        is_awaited: false,
    };

    pub fn is(is: bool) -> Self {
        Says {
            good: 0,
            is: Some(is),
            is_awaited: false,
        }
    }

    /// The same in one more `Ok(..)`.
    pub fn in_good(self) -> Self {
        Says {
            good: self.good + 1,
            ..self
        }
    }

    /// The same for what comes out of a future.
    pub fn after_await(self) -> Self {
        Says {
            is_awaited: true,
            ..self
        }
    }

    /// What this says about the `x` in `Ok(x)`.
    fn inside(self) -> Self {
        Says {
            good: self.good.saturating_sub(1),
            ..self
        }
    }

    pub fn is_good(self) -> bool {
        self.good > 0
    }

    /// The opposite of a `true` or `false`. There is none for an `Ok(user)`.
    pub fn opposite(self) -> Option<Self> {
        let is = Some(!self.is?);
        Some(Says { is, ..self })
    }

    /// What a function has to give for a yes. `None` if there is no yes, or nobody knows.
    pub fn yes_of(function: Code) -> Option<Self> {
        let ty = function.result()?.type_of()?;
        match Yes::of(&ty) {
            Yes::Is(says) => Some(says),
            Yes::AtLeast(_) => None,
        }
    }
}

/// What a yes is for a type.
enum Yes {
    /// This, such as an `Ok(true)` for a `Result<bool>`.
    Is(Says),
    /// Maybe more, because nobody knows what is in there.
    AtLeast(Says),
}

impl Yes {
    fn of(ty: &Type) -> Self {
        let mut says = Says {
            good: 0,
            ..Says::GOOD
        };
        let mut ty = ty;
        while let ("Result" | "Option", Some(inside)) = (ty.name.as_str(), ty.args.first()) {
            says.good += 1;
            ty = inside;
        }
        match ty.name.as_str() {
            "bool" => Yes::Is(Says {
                is: Some(true),
                ..says
            }),
            _ if says.is_good() && ty.is_known() => Yes::Is(says),
            _ => Yes::AtLeast(says),
        }
    }
}

/// Something that only can be so after a check said yes.
#[derive(Clone, Copy, Debug)]
pub(super) enum Goal<'a> {
    /// This code runs.
    Runs(Code<'a>),
    /// This value says something.
    Value(Code<'a>, Says),
    /// The value of a branch says something. Both what it is and how somebody got there count.
    Exit(Code<'a>, Says),
}

/// What has to hold for a goal.
pub(super) enum Needs<'a> {
    All(Vec<Goal<'a>>),
    Any(Vec<Goal<'a>>),
}

impl Needs<'_> {
    const NOTHING: Self = Needs::All(Vec::new());
    pub const NEVER: Self = Needs::Any(Vec::new());
}

impl Goal<'_> {
    /// The same for two goals that ask the same.
    fn key(&self) -> (Place, Option<(Says, bool)>) {
        match self {
            Goal::Runs(code) => (code.place, None),
            Goal::Value(value, says) => (value.place, Some((*says, false))),
            Goal::Exit(value, says) => (value.place, Some((*says, true))),
        }
    }
}

/// A goal that we are working on.
struct Open<'a> {
    goal: Goal<'a>,
    /// Whether it needs all of the next ones, or one of them.
    is_all: bool,
    next: std::vec::IntoIter<Goal<'a>>,
}

pub(super) fn is_proven<'a>(
    goal: Goal<'a>,
    is_check: &dyn Fn(Code<'a>) -> bool,
    helpers: &Helpers,
) -> bool {
    let open = |goal: Goal<'a>| {
        let (is_all, next) = match needs_of(goal, is_check, helpers) {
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

fn needs_of<'a>(
    goal: Goal<'a>,
    is_check: &dyn Fn(Code<'a>) -> bool,
    helpers: &Helpers,
) -> Needs<'a> {
    match goal {
        Goal::Runs(code) => {
            let mut facts = before(code);
            facts.extend(runs_for_a_yes(code));
            Needs::Any(facts)
        }
        Goal::Exit(value, says) => Needs::Any(vec![Goal::Value(value, says), Goal::Runs(value)]),
        Goal::Value(value, says) if cannot_be(value, says) => Needs::NOTHING,
        Goal::Value(_, says) if !says.is_good() && says.is.is_none() => Needs::NEVER,
        Goal::Value(value, says) if is_check(value) => match is_a_yes(value, says) {
            true => Needs::NOTHING,
            false => Needs::NEVER,
        },
        Goal::Value(value, says) => value_needs(value, says, helpers),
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
            _ => return value.always_leaves(),
        }
    }
    match value.text() {
        "true" => says.is == Some(false),
        "false" => says.is == Some(true),
        _ => value.always_leaves(),
    }
}

/// Whether a check that says this said yes.
fn is_a_yes(check: Code, says: Says) -> bool {
    let Some(ty) = check.type_of() else {
        return says.is == Some(true) || says.is_good() && !is_put_somewhere(check);
    };
    let ty = match ty.awaited() {
        // Nobody waited for the answer.
        Some(_) if !says.is_awaited => return false,
        Some(ty) => ty,
        None => &ty,
    };
    match Yes::of(ty) {
        Yes::Is(yes) => says.good == yes.good && says.is == yes.is,
        Yes::AtLeast(yes) => {
            let is_enough = says.is == Some(true) || says.is_good() && !is_put_somewhere(check);
            says.good >= yes.good && is_enough
        }
    }
}

/// Whether what comes out of a check goes into a variable, or anywhere else. It could be a
/// `false` that nobody looks at.
fn is_put_somewhere(check: Code) -> bool {
    let mut at = check;
    for around in check.around() {
        match *around.kind() {
            Kind::Await { .. } | Kind::OrReturn { .. } => {}
            Kind::MethodCall { receiver, .. } if receiver == at.place.node => {}
            Kind::Block { ref body, .. } => return !body.contains(&at.place.node),
            Kind::If { .. } | Kind::LetCondition { .. } | Kind::Match { .. } => return false,
            Kind::Unary { .. } | Kind::Binary { .. } => return false,
            _ => return true,
        }
        at = around;
    }
    true
}

fn value_needs<'a>(value: Code<'a>, says: Says, helpers: &Helpers) -> Needs<'a> {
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
            value: Some(last),
            ..
        } => each_exit(value, &[last], says),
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
        Kind::Macro { ref args, .. } if !says.is_good() => {
            let is_equal_macro = matches!(value.name(), "assert_eq" | "debug_assert_eq");
            match args[..] {
                [left, right, ..] if is_equal_macro => {
                    is_equal(value.at(left), value.at(right), says.is == Some(true))
                }
                _ => Needs::Any(for_a_test(value, says.is == Some(true))),
            }
        }
        Kind::Call { .. } | Kind::MethodCall { .. } => call_needs(value, says, helpers),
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
                is_awaited: false,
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
fn call_needs<'a>(call: Code<'a>, says: Says, helpers: &Helpers) -> Needs<'a> {
    let bodies = call.possible_bodies().unwrap_or_default();
    if !bodies.is_empty() {
        let is_yes = is_a_yes(call, says);
        let is_no = says.opposite().is_some_and(|says| is_a_yes(call, says));
        let is_helper = |body: &Code| {
            is_yes && helpers.yes.contains(&body.place) || is_no && helpers.no.contains(&body.place)
        };
        return match bodies.iter().all(is_helper) {
            true => Needs::NOTHING,
            false => Needs::NEVER,
        };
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
        let given = args.get(index)?;
        Some(Goal::Exit(given.body().unwrap_or(*given), says))
    };
    match (call.name(), says.is_good()) {
        ("is_ok" | "is_some", _) if is_true => Needs::All(vec![good]),
        ("is_err" | "is_none", _) if says == Says::is(false) => Needs::All(vec![good]),
        ("is_ok_and" | "is_some_and", _) if is_true => any_of([Some(good), given(0, says)]),
        ("unwrap_or_default", _) if is_true || says.is_good() => {
            Needs::All(vec![Goal::Value(on, says.in_good())])
        }
        ("unwrap_or", _) => match given(0, says) {
            Some(other) => Needs::All(vec![Goal::Value(on, says.in_good()), other]),
            None => Needs::NEVER,
        },
        // A `then` with an input is the one of a future, which also runs for an `Err`.
        ("then" | "then_some", true) if args[0].params().is_empty() => {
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
