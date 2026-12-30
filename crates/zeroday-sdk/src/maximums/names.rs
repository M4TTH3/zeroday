//! Numbers that have a name, such as `count` or `header.count`.

use std::borrow::Cow;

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
