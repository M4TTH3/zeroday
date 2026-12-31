//! Finds out whether a number is the index of an item that a list has.

use zeroday_ast::Kind;

use super::names::Name;
use super::ranges::start_of_data;
use super::values::parts_of_length;
use crate::Code;
use crate::comparison::real_name;

/// The name of `list.len()`.
pub(super) fn length_of(list: Code<'_>) -> Name<'_> {
    Name::of(list).with_field(&[".len()"])
}

/// The `rows` in `rows.iter().enumerate()` and in `rows.iter().position(is_it)`.
pub(super) fn list_behind(iterator: Code<'_>) -> Option<Code<'_>> {
    let start = start_of_data(iterator.receiver()?)?;
    let is_each = matches!(start.name(), "iter" | "iter_mut");
    start.receiver().filter(|_| is_each)
}

/// Whether `list[i]` is there for an `i` that is not larger than `by`, and also not the same if
/// `is_less`. `check` is what makes sure of it.
pub(super) fn has_item<'a>(list: Code<'a>, by: Code<'a>, is_less: bool, check: Code<'a>) -> bool {
    let by = by.without_casts();
    // `let count = rows.len();`
    let value = by.only_value().map(Code::without_casts);
    let has_name = value.is_some();
    let value = value.unwrap_or(by);
    let (length, is_less) = match *value.kind() {
        // `rows.len() - 1`
        Kind::Binary { op, left, right } if value.text_of(op) == "-" => {
            let is_some = value.at(right).number().is_some_and(|number| number > 0);
            (value.at(left).without_casts(), is_less || is_some)
        }
        _ => (value, is_less),
    };
    let of = length.receiver().filter(|_| parts_of_length(length) == 1);
    let Some(of) = of.filter(|_| is_less) else {
        return false;
    };
    if of.function() == list.function() {
        // Only what `by` itself says is still so at the index.
        return of.is_same_variable(list) && (!has_name || of.is_fixed_variable());
    }
    // The `rows` of the call in `check(i, rows)?`, and the `self.rows` in `self.check(i)?`.
    let given = || {
        let (input, field) = Name::of(of)
            .parts()
            .map(|(by, field)| (by, field.clone()))?;
        let inputs = check.args_for(input.function()?);
        let (_, given) = inputs.into_iter().find(|(one, _)| *one == input)?;
        let (name, _) = real_name(given)?;
        Some(name.with_field(&field))
    };
    let list = real_name(list).map(|(name, _)| name);
    list.is_some() && given() == list
}
