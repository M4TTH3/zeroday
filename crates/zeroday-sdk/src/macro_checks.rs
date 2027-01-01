//! What a macro such as `assert!` checks. The library files say so, ours and those of the user.

use zeroday_ast::{Kind, PlainCode, PlainQuestion};

use crate::Code;

/// What a macro asks about its inputs.
#[derive(Clone, Copy)]
pub(crate) enum Checked<'a> {
    /// Whether this is true, as `assert!(a)` does.
    Value(Code<'a>),
    /// Whether these are the same, as `assert_eq!(a, b)` does.
    Equal([Code<'a>; 2]),
    /// Whether these are not the same, as `assert_ne!(a, b)` does.
    NotEqual([Code<'a>; 2]),
}

impl<'a> Code<'a> {
    /// The code that this macro stands for.
    fn plain_code(self) -> Option<&'a PlainCode> {
        let (meaning, _) = self.project().macro_meaning(self.place)?;
        meaning.code(self.source().tree.language()?).ok()
    }

    /// What an answer about this macro is about. Only a macro that compares two values once has one.
    pub(crate) fn compared_by_macro(self) -> Option<Checked<'a>> {
        self.checked(self.plain_code()?.comparison()?)
    }

    /// What is so for all code after this macro, because the function ends if it is not. The `bool`
    /// is the answer that lets it go on. There is nothing for a `debug_assert!`, because a release
    /// build does not have it.
    pub(crate) fn checked_by_macro(self) -> Vec<(Checked<'a>, bool)> {
        let meaning = self.project().macro_meaning(self.place);
        let is_for_all = meaning.is_some_and(|(_, seen)| seen.is_none());
        let checks = self.plain_code().map(PlainCode::checks);
        let checks = checks.into_iter().flatten();
        let checks = checks.filter_map(|(question, is)| Some((self.checked(question)?, is)));
        // Only the order of the steps knows `assert_matches!` as a check, see `Difference`.
        checks
            .filter(|(checked, _)| is_for_all || !matches!(checked, Checked::Value(_)))
            .collect()
    }

    /// The values that are the same after this macro, two by two, as for `assert_eq!(a, b)`.
    pub(crate) fn same_after_macro(self) -> Vec<[Code<'a>; 2]> {
        let checks = self.checked_by_macro().into_iter();
        let same = checks.filter_map(|check| match check {
            (Checked::Equal(sides), true) | (Checked::NotEqual(sides), false) => Some(sides),
            _ => None,
        });
        same.collect()
    }

    /// Whether only some builds have what is in this macro, as for `debug_assert!`.
    pub(crate) fn is_for_some_builds(self) -> bool {
        if let Some(code) = self.plain_code() {
            return code.depends_on_build();
        }
        // Other libraries have more of these, such as `debug_assert_lt!`.
        let name = self.library_macro();
        name.is_some_and(|name| name.starts_with("debug_assert"))
    }

    fn checked(self, question: &PlainQuestion) -> Option<Checked<'a>> {
        let Kind::Macro { args, .. } = self.kind() else {
            return None;
        };
        let (meaning, _) = self.project().macro_meaning(self.place)?;
        let inputs = meaning.inputs_of(&self.source().tree, args)?;
        // The others are names in a text.
        let input = |number: usize| {
            let first = inputs[number].first().filter(|_| !meaning.is_rest(number));
            first.map(|&first| self.at(first))
        };
        let both = |sides: &[PlainCode; 2]| match *sides {
            [PlainCode::Input(left), PlainCode::Input(right)] => {
                Some([input(left)?, input(right)?])
            }
            _ => None,
        };
        Some(match question {
            PlainQuestion::Input(number) => Checked::Value(input(*number)?),
            PlainQuestion::Equal(sides) => Checked::Equal(both(sides)?),
            PlainQuestion::NotEqual(sides) => Checked::NotEqual(both(sides)?),
            PlainQuestion::Build => return None,
        })
    }
}
