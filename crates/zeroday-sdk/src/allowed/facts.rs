//! What is known about values where some code runs.

use zeroday_ast::VariableId;

use super::proof::{Goal, Needs, Says};
use crate::order::Condition;
use crate::{Code, Kind};

/// What the conditions of some code say. Each fact is a goal: if the value says this only after
/// a check, the code only runs after it too.
pub(super) fn before(code: Code) -> Vec<Goal> {
    let conditions = code.conditions();
    let mut facts: Vec<Goal> = conditions.iter().copied().flat_map(facts_of).collect();
    // After `Ok(false) => return`, an answer that went well is `Ok(true)`.
    let refused = conditions.iter().filter(|one| !one.is);
    facts.extend(refused.filter_map(|one| {
        let (says, _) = pattern_says(one.code)?;
        let is_good = conditions.iter().any(|other| {
            other.about == one.about
                && other.code != one.code
                && !other.is
                && is_any_error(other.code)
        });
        let says = says.opposite().filter(|says| says.is_good() && is_good)?;
        Some(Goal::Value(one.about, says))
    }));
    facts
}

/// What is known if a macro such as `matches!(x, Ok(_))` gives `true` or `false`.
pub(super) fn for_a_test<'a>(test: Code<'a>, is: bool) -> Vec<Goal<'a>> {
    let conditions = test.conditions_if(is).into_iter();
    let conditions = conditions.filter(|one| one.code != test);
    conditions.flat_map(facts_of).collect()
}

fn facts_of(condition: Condition) -> Vec<Goal> {
    let Condition {
        code, about, is, ..
    } = condition;
    let pattern = match *code.kind() {
        Kind::OrReturn { .. } if condition.only_no_error => {
            return vec![Goal::Value(about, Says::GOOD)];
        }
        Kind::LetCondition { pattern, .. } | Kind::Let { pattern, .. } => code.at(pattern),
        _ if about == code || matches!(code.kind(), Kind::OrReturn { .. }) => {
            return vec![Goal::Value(code, Says::is(is))];
        }
        _ => code,
    };
    // `match (check(x), y) { (true, _) => .. }`
    if let (Kind::Pattern { path: None, parts }, Kind::List { items }) =
        (pattern.kind(), about.kind())
        && is
        && parts.len() == items.len()
    {
        let both = parts.iter().zip(items);
        let facts = both.map(|(&part, &item)| fact(pattern.at(part), about.at(item), true));
        return facts.flatten().collect();
    }
    Vec::from_iter(fact(pattern, about, is))
}

/// What is known about a value if a pattern fits, or if it does not.
fn fact<'a>(pattern: Code<'a>, value: Code<'a>, fits: bool) -> Option<Goal<'a>> {
    let says = match fits {
        true => pattern_says(pattern)?.0,
        false if is_any_error(pattern) => Says::GOOD,
        // If it is not `Ok(false)`, it can still be an `Err`.
        false => {
            let (says, _) = pattern_says(pattern)?;
            says.opposite().filter(|says| !says.is_good())?
        }
    };
    Some(Goal::Value(value, says))
}

/// What a value is if this pattern fits, and the part inside of each `Ok(..)`. `None` if it does
/// not say anything, or something bad.
fn pattern_says(pattern: Code) -> Option<(Says, Code)> {
    let mut good = 0;
    let mut at = pattern;
    while let (Some(true), Kind::Pattern { parts, .. }) = (at.is_for_good(), at.kind()) {
        good += 1;
        match parts[..] {
            [part] => at = at.at(part),
            _ => break,
        }
    }
    let inside = match at.text() {
        "true" => Says::is(true),
        "false" => Says::is(false),
        _ if at.is_for_good() == Some(false) || good == 0 => return None,
        _ => {
            let says = (1..good).fold(Says::GOOD, |says, _| says.in_good());
            return Some((says, at));
        }
    };
    Some(((0..good).fold(inside, |says, _| says.in_good()), at))
}

/// Whether a pattern fits every bad answer, such as `Err(_)` and `None`.
fn is_any_error(pattern: Code) -> bool {
    let pattern = match *pattern.kind() {
        Kind::LetCondition { pattern: inner, .. } => pattern.at(inner),
        _ => pattern,
    };
    let is_all = match pattern.kind() {
        Kind::Pattern { parts, .. } => parts.iter().all(|&part| {
            matches!(pattern.at(part).kind(), Kind::Binding { inner: None, .. })
                || matches!(pattern.at(part).text(), "_" | "..")
        }),
        _ => true,
    };
    pattern.is_for_good() == Some(false) && is_all
}

/// What a variable was made from. If there is one for each system, all of them have to do.
pub(super) fn about_variable(variable: Code, says: Says) -> Needs {
    let names = &variable.source().names;
    let last: Option<VariableId> = names.variable(variable.place.node);
    let all = std::iter::successors(last, |&one| names.otherwise(one));
    let all = all.map(|one| made_from(variable.at(names.created_at(one)), says));
    match all.collect::<Option<Vec<_>>>() {
        Some(all) if !all.is_empty() => Needs::All(all),
        _ => Needs::NEVER,
    }
}

/// The value that a new variable comes from, and what has to be known about that.
fn made_from(created: Code, says: Says) -> Option<Goal> {
    // Something could change it before anybody asks.
    if !matches!(
        created.kind(),
        Kind::Binding {
            mutable: false,
            inner: None,
            ..
        }
    ) {
        return None;
    }
    let mut says = says;
    for around in created.around() {
        match *around.kind() {
            Kind::Pattern { ref parts, .. }
                if around.is_for_good() == Some(true) && parts.len() == 1 =>
            {
                says = says.in_good();
            }
            Kind::Let {
                value: Some(value), ..
            }
            | Kind::LetCondition { value, .. } => return Some(Goal::Value(around.at(value), says)),
            Kind::Arm { .. } => match around.parent()?.kind() {
                Kind::Match { on, .. } => return Some(Goal::Value(around.at(*on), says)),
                _ => return None,
            },
            Kind::Param { .. } => {
                let closure = around.parent()?;
                let on = gives_what_is_inside(closure)?;
                return Some(Goal::Value(on, says.in_good()));
            }
            _ => return None,
        }
    }
    None
}

/// The `x` in `x.map(|y| ..)`, where `y` is what is in the `Ok(..)`.
fn gives_what_is_inside(closure: Code) -> Option<Code> {
    let call = closure.parent()?;
    let is_inside = matches!(
        call.name(),
        "and_then" | "filter" | "inspect" | "is_ok_and" | "is_some_and" | "map"
    );
    call.receiver().filter(|_| is_inside)
}

/// What is known in a closure that only runs for a good answer, as in
/// `check(x).and_then(|()| delete(x))` and `check(x).then(|| delete(x))`.
pub(super) fn runs_for_a_yes(code: Code) -> Vec<Goal> {
    let around = code
        .around()
        .take_while(|code| !matches!(code.kind(), Kind::Function { .. }));
    let closures = around.filter(|code| matches!(code.kind(), Kind::Closure { .. }));
    let facts = closures.filter_map(|closure| {
        let call = closure.parent()?;
        if let Some(on) = gives_what_is_inside(closure) {
            // The `and_then` of a future only goes on after an `Ok`. Its `map` always does.
            let says = match call.name() {
                "and_then" => Says::GOOD.after_await(),
                _ => Says::GOOD,
            };
            return Some(Goal::Value(on, says));
        }
        let is_then = call.name() == "then" && closure.params().is_empty();
        let on = call.receiver().filter(|_| is_then)?;
        Some(Goal::Value(on, Says::is(true)))
    });
    facts.collect()
}
