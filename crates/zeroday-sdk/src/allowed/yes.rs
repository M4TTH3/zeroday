//! When the answer of a check is a yes.

use zeroday_ast::gives;

use super::Wanted;
use super::goal::Says;
use crate::{Code, Kind, Type};

/// What a yes is for a type.
enum Yes {
    /// This, such as an `Ok(true)` for a `Result<bool>`.
    Is(Says),
    /// Maybe more, because nobody knows what is in there.
    AtLeast(Says),
    /// Nobody can say, because what is in there can also say no.
    Unclear,
}

impl Yes {
    /// The type is the one of `code`.
    fn of(code: Code, ty: &Type) -> Self {
        let mut good = 0;
        let mut ty = ty;
        // There also are `anyhow::Result` and `diesel::QueryResult`.
        let has_good = |ty: &Type| ty.name.ends_with("Result") || ty.name.ends_with("Option");
        while let Some(inside) = ty.args.first().filter(|_| has_good(ty)) {
            good += 1;
            ty = inside;
        }
        let is = (ty.name == "bool").then_some(true);
        let says = Says {
            good,
            is,
            ..Says::GOOD
        };
        match is {
            Some(_) => Yes::Is(says),
            None if can_say_no(code, ty) => Yes::Unclear,
            None if says.is_good() && ty.is_known() => Yes::Is(says),
            None => Yes::AtLeast(says),
        }
    }
}

/// Whether something in an `Ok(..)` can still be a no, as an `enum` with a `Denied` in it, or as
/// `(bool, String)`.
fn can_say_no(code: Code, ty: &Type) -> bool {
    let has_cases = |ty: &Type| {
        let definitions = code.project().defined(&ty.name).iter();
        let mut definitions = definitions.map(|&place| Code { place, ..code });
        definitions.any(|definition| {
            let mut parts = definition.parts().into_iter();
            parts.any(|part| matches!(part.kind(), Kind::Variant { .. }))
        })
    };
    ty.with_parts().any(|ty| ty.name == "bool" || has_cases(ty))
}

/// How many `Ok(..)` or `Some(..)` there are around the answer of this type, and whether there is a
/// `bool` in there. If nobody knows the latter, there can also be more of the first. `None` if
/// nobody can say what a no is, or if there is none.
pub(crate) fn shape_of(code: Code, ty: &Type) -> Option<(usize, Option<bool>)> {
    match Yes::of(code, ty) {
        Yes::Is(says) => Some((says.good, Some(says.is.is_some()))),
        Yes::AtLeast(says) if says.is_good() || !ty.is_known() => Some((says.good, None)),
        Yes::AtLeast(_) | Yes::Unclear => None,
    }
}

/// What a function has to give for what somebody wants. `None` if it never can, or nobody knows.
pub(super) fn enough_of(function: Code, wanted: Wanted) -> Option<Says> {
    let ty = function.result()?.type_of()?;
    if wanted == Wanted::NoError {
        return match ty.name == "bool" {
            true => Some(Says::is(true)),
            false => Some(Says {
                good: can_fail(&ty)?,
                ..Says::GOOD
            }),
        };
    }
    match Yes::of(function, &ty) {
        Yes::Is(says) => Some(says),
        Yes::AtLeast(_) | Yes::Unclear => None,
    }
}

/// How many `Ok(..)` a value of this type needs, so that there was no error. In an `Option`, that
/// is one `Some(..)`. `None` for a type without errors.
fn can_fail(ty: &Type) -> Option<usize> {
    let is_result = |ty: &Type| ty.name.ends_with("Result");
    if ty.name.ends_with("Option") {
        return Some(1);
    }
    // The task in `spawn(save()).await` can fail, and `save` too.
    let mut inside = std::iter::successors(Some(ty), |ty| ty.args.first());
    let count = inside.by_ref().take_while(|ty| is_result(ty)).count();
    (count > 0).then_some(count)
}

/// Whether what a check says is what somebody wants.
pub(super) fn says_enough(check: Code, says: Says, wanted: Wanted) -> bool {
    let is_no_error = wanted == Wanted::NoError;
    let is_enough =
        || says.is == Some(true) || says.is_good() && (is_no_error || only_asks_if_good(check));
    let Some(ty) = check.type_of() else {
        return is_enough();
    };
    let ty = match ty.awaited() {
        // Nobody waited for the answer.
        Some(_) if !says.is_awaited => return false,
        Some(ty) => ty,
        None => &ty,
    };
    if is_no_error {
        return match can_fail(ty) {
            Some(good) => says.good >= good,
            None => is_enough(),
        };
    }
    match Yes::of(check, ty) {
        Yes::Is(yes) => says.good == yes.good && says.is == yes.is,
        Yes::AtLeast(yes) => says.good >= yes.good && is_enough(),
        Yes::Unclear => false,
    }
}

/// Whether the code only asks if a check went well, and does not look at what it gave, as in
/// `check(user)?;` and `check(user).is_err()`. That could be a `false`.
pub(crate) fn only_asks_if_good(check: Code) -> bool {
    let mut at = check;
    for around in check.around() {
        let skips = |pattern| skips_what_is_inside(around.at(pattern));
        match *around.kind() {
            Kind::Await { .. } | Kind::OrReturn { .. } => {}
            Kind::MethodCall { receiver, .. } if receiver == at.place.node => {
                match around.name() {
                    "is_ok" | "is_err" | "is_some" | "is_none" => return true,
                    // What the closure in `map_err(|error| ..)` gets is the error.
                    name if name == "and" || gives(name).is_some() => {}
                    _ if around.args().into_iter().all(is_closure_without_input) => {}
                    _ => return false,
                }
            }
            Kind::Block { ref body, .. } => return body.contains(&at.place.node),
            Kind::Let { pattern, .. } | Kind::LetCondition { pattern, .. } => {
                return skips(pattern);
            }
            Kind::Match { ref arms, .. } => {
                return arms.iter().all(|&arm| match *around.at(arm).kind() {
                    Kind::Arm { pattern, .. } => skips(pattern),
                    _ => false,
                });
            }
            // `check(user) == Ok(())`
            Kind::Binary { left, right, .. } => {
                let mut sides = [left, right].map(|side| around.at(side)).into_iter();
                let is_nothing = |side: Code| {
                    let args = side.args();
                    side.is_for_good() == Some(true) && args.len() == 1 && args[0].text() == "()"
                };
                return sides.any(is_nothing);
            }
            _ => return false,
        }
        at = around;
    }
    false
}

/// Whether this is a closure such as `|_| save()`, which does not look at what it gets.
fn is_closure_without_input(code: Code) -> bool {
    let skips = |param: Code| match *param.kind() {
        Kind::Param { pattern, .. } => skips_what_is_inside(param.at(pattern)),
        _ => false,
    };
    matches!(code.kind(), Kind::Closure { .. }) && code.params().into_iter().all(skips)
}

/// Whether a pattern such as `Ok(_)`, `Ok(())` or `Err(error)` says nothing about what is in an
/// `Ok(..)`.
fn skips_what_is_inside(pattern: Code) -> bool {
    let mut todo = vec![pattern];
    while let Some(pattern) = todo.pop() {
        if let Kind::AnyOf { options } = pattern.kind() {
            todo.extend(options.iter().map(|&option| pattern.at(option)));
            continue;
        }
        let is_nothing = |code: Code| matches!(code.text(), "_" | "()");
        let is_skipped = is_nothing(pattern)
            || pattern.is_for_good() == Some(false)
            || Says::of_pattern(pattern).is_some_and(|(_, inside)| is_nothing(inside));
        if !is_skipped {
            return false;
        }
    }
    true
}
