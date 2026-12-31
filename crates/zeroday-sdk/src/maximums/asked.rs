//! What the answer to a comparison says about the largest and the smallest number.

use zeroday_ast::Kind;

use super::far::{End, Far};
use super::helpers::{Limited, compared, length, limited, not_zero};
use super::others::Missing;
use crate::Code;
use crate::comparison::{Asked, Side, Sign, without_borrow};

/// What a comparison says about both sides.
pub(super) fn limits_of(asked: Asked<'_>) -> Vec<Limited<'_>> {
    let check = asked.code;
    let found = match (asked.left, asked.right) {
        (Side::Code(left), Side::Code(right)) => {
            let sides = [left, right].map(without_borrow);
            by_sign(check, sides, asked.sign)
        }
        (Side::Code(value), Side::Number(number)) => {
            let end = by_number(asked.sign, number);
            let value = without_borrow(value);
            end.map(|end| limited(check, value, None, end))
                .into_iter()
                .collect()
        }
        (Side::LengthOf(list), Side::Number(number)) => {
            let end = by_number(asked.sign, number);
            end.map(|end| length(check, list, None, end))
                .into_iter()
                .collect()
        }
        _ => Vec::new(),
    };
    let since = asked.since;
    let found = found.into_iter();
    found.map(|limited| Limited { since, ..limited }).collect()
}

fn by_sign<'a>(check: Code<'a>, sides: [Code<'a>; 2], sign: Sign) -> Vec<Limited<'a>> {
    let [left, right] = sides;
    let mut found = Vec::new();
    match sign {
        Sign::Less => found.extend(compared(check, left, right, true)),
        Sign::AtMost => found.extend(compared(check, left, right, false)),
        Sign::More => found.extend(compared(check, right, left, true)),
        Sign::AtLeast => found.extend(compared(check, right, left, false)),
        // The `Kind::Page` in a `match` is no number.
        Sign::Equal if sides.into_iter().any(is_variant) => {}
        Sign::Equal => {
            found.extend(compared(check, left, right, false));
            found.extend(compared(check, right, left, false));
        }
        Sign::NotEqual => {
            let sides = [(left, right), (right, left)].into_iter();
            let sides = sides.filter(|(_, zero)| zero.number() == Some(0));
            found.extend(sides.map(|(number, zero)| not_zero(check, number, Some(zero))));
        }
    }
    // `None` is less than `Some(MAX)`, so `count.checked_mul(4) < Some(MAX)` is so for a huge one.
    for limited in &mut found {
        if limited.end.is_most() && sides.into_iter().any(is_option) {
            limited.missing = Missing::Number;
        }
    }
    found
}

/// Whether some code is an `Option`, as far as we know.
fn is_option(code: Code) -> bool {
    let is_some = |code: Code| code.name() == "Some";
    let is_checked =
        matches!(code.kind(), Kind::MethodCall { .. }) && code.name().starts_with("checked_");
    is_some(code)
        || is_checked
        || code.always_made_from().is_some_and(is_some)
        || code.type_of().is_some_and(|ty| ty.name == "Option")
}

/// Whether some code is something like `Kind::Page` or `None`. A constant would be in capitals.
fn is_variant(code: Code) -> bool {
    let is_name = matches!(code.kind(), Kind::Path { .. }) && code.created_by().is_none();
    is_name && code.name().contains(char::is_lowercase)
}

fn by_number(sign: Sign, number: u128) -> Option<End> {
    Some(match sign {
        Sign::Less => End::Most(Far::only(number.checked_sub(1)?)),
        Sign::Equal | Sign::AtMost => End::Most(Far::only(number)),
        Sign::NotEqual if number == 0 => End::NotZero,
        Sign::NotEqual => return None,
        Sign::AtLeast => End::Least(Far::only(number)),
        Sign::More => End::Least(Far::only(number.saturating_add(1))),
    })
}
