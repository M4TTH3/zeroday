//! The lists that a number is compared with, as in `i < rows.len()`. They say whether there is a
//! `rows[i]`.

use zeroday_ast::{Kind, Place};

use super::names::{Name, Owner};
use super::ranges::start_of_data;
use super::values::parts_of_length;
use crate::Code;
use crate::comparison::real_name;

/// So that strange code does not take forever. Real code has a few parts.
const MAX_PARTS: usize = 20;

/// A list whose length is not smaller than something.
#[derive(Clone, Debug)]
pub(super) struct Length<'a> {
    /// The name as it is in the code, such as `all.len()`. The list can change with that name.
    pub name: Name<'a>,
    /// The same one without references. After `let all = &rows;`, that is `rows.len()`.
    pub real_name: Name<'a>,
    /// Where the list was surely that long. After `let count = rows.len();`, that is there, and not
    /// where somebody compares the `count`.
    pub since: Code<'a>,
    /// Whether the length is surely larger, as for `rows.len() - 1`.
    pub is_more: bool,
}

impl<'a> Length<'a> {
    /// The list in some code, with what comes after that. For the `self` in `self.check(i)?`, the
    /// field can be `rows` and `.len()`. `None` if it can be another list each time, as in
    /// `rows.borrow()`.
    pub fn of(list: Code<'a>, field: &[&'a str], since: Code<'a>) -> Option<Self> {
        let (real_name, _) = real_name(list)?;
        Some(Length {
            name: Name::of(list).with_field(field),
            real_name: real_name.with_field(field),
            since,
            is_more: false,
        })
    }

    /// The `rows` in `rows.iter().enumerate()` and in `rows.iter().position(is_it)`.
    pub fn behind(iterator: Code<'a>) -> Option<Self> {
        let start = start_of_data(iterator.receiver()?)?;
        let is_each = matches!(start.name(), "iter" | "iter_mut");
        let list = start.receiver().filter(|_| is_each)?;
        Length::of(list, &[".len()"], iterator)
    }

    /// All lists that have at least as many items as a number says. For `a.len().min(b.len())`,
    /// that is both. `since` is where the code was that number.
    pub fn at_least(number: Code<'a>, since: Code<'a>) -> Vec<Self> {
        let mut found = Vec::new();
        let mut todo = vec![(number, since, false)];
        for _ in 0..MAX_PARTS {
            let Some((code, since, is_more)) = todo.pop() else {
                break;
            };
            let code = code.without_casts();
            if let Some(value) = code.only_value() {
                todo.push((value, value, is_more));
            } else if parts_of_length(code) == 1 {
                let length = |list| Length::of(list, &[".len()"], since);
                let length = code.receiver().and_then(length);
                found.extend(length.map(|length| Length { is_more, ..length }));
            } else {
                let parts = never_larger_than(code).into_iter();
                todo.extend(parts.map(|(part, is_less)| (part, since, is_more || is_less)));
            }
        }
        found
    }
}

/// The parts of a number without a sign that are never smaller than all of it, and whether they are
/// larger.
fn never_larger_than(number: Code<'_>) -> Vec<(Code<'_>, bool)> {
    let is_some = |code: Code| code.number().is_some_and(|number| number > 0);
    match *number.kind() {
        Kind::Binary { op, left, right } => match number.text_of(op) {
            "-" => vec![(number.at(left), is_some(number.at(right)))],
            "/" => vec![(number.at(left), false)],
            _ => Vec::new(),
        },
        Kind::MethodCall { receiver, .. } => {
            match (number.name(), &number.args()[..]) {
                // `0.saturating_sub(1)` is not less than zero.
                ("saturating_sub", [_]) => vec![(number.at(receiver), false)],
                ("min", &[other]) => vec![(number.at(receiver), false), (other, false)],
                _ => Vec::new(),
            }
        }
        _ => Vec::new(),
    }
}

/// The name of a length without a link to the project, so that all rules can share it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct KeptName(Vec<(String, Option<Place>, Vec<String>)>);

impl KeptName {
    pub fn of(name: &Name) -> Self {
        let owners = name.own.iter().chain(&name.others);
        let kept = owners.map(|owner: &Owner| {
            let field = owner.field.iter().map(ToString::to_string);
            let created_by = owner.created_by.map(|code| code.place);
            (owner.variable.to_owned(), created_by, field.collect())
        });
        KeptName(kept.collect())
    }
}
