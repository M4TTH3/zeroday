//! Numbers that have a name, such as `count` or `header.count`.

use std::borrow::Cow;
use std::collections::HashMap;

use zeroday_ast::Kind;

use crate::Code;

/// A variable, or a part of one such as `header.count`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Name<'a> {
    text: Cow<'a, str>,
    /// Two variables can have the same name.
    created_by: Option<Code<'a>>,
}

impl<'a> Name<'a> {
    pub fn of(code: Code<'a>) -> Self {
        let mut first = code;
        while let Kind::Field { of: next, .. } | Kind::MethodCall { receiver: next, .. } =
            *first.kind()
        {
            first = first.at(next);
        }
        Name {
            text: code.text().into(),
            created_by: first.created_by(),
        }
    }

    /// The name of a field, such as `header.count` for `.count`.
    pub fn with_field(self, field: &str) -> Self {
        Name {
            text: (self.text.into_owned() + field).into(),
            ..self
        }
    }

    /// For `a.b.c` also `a` and `a.b`.
    pub fn with_owners(&self) -> impl Iterator<Item = Name<'a>> {
        let ends = self.text.match_indices('.').map(|(end, _)| end);
        ends.chain([self.text.len()]).map(|end| Name {
            text: self.text[..end].trim_end().to_owned().into(),
            created_by: self.created_by,
        })
    }

    /// Where its variable comes from, and what is after that, such as `.count`.
    pub fn parts(&self) -> (Option<Code<'a>>, &str) {
        let field = self.text.find('.').map_or("", |start| &self.text[start..]);
        (self.created_by, field)
    }
}

/// Every place where a function changes a value, if it can be larger after that.
pub(super) fn changes_in(function: Code) -> HashMap<Name, Vec<Code>> {
    let mut changes: HashMap<Name, Vec<Code>> = HashMap::new();
    for value in function.inside().filter_map(changed) {
        changes.entry(Name::of(value)).or_default().push(value);
    }
    changes
}

fn changed(code: Code) -> Option<Code> {
    match *code.kind() {
        Kind::Assign { target, op, .. } => {
            let op = op.map(|op| code.text_of(op));
            (!matches!(op, Some("-=" | "/=" | "%=" | ">>=" | "&="))).then(|| code.at(target))
        }
        Kind::Borrow {
            mutable: true,
            value,
        } => Some(code.at(value)),
        _ => None,
    }
}
