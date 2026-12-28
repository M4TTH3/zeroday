//! The name that a symbol has in every project, such as
//! `rust-analyzer cargo shop 0.1.0 db/impl#[Db]find().`

/// What a name refers to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    /// Which program made it up. Empty if it does not say.
    pub scheme: String,
    /// The name of the package. Empty if there is none.
    pub package: String,
    /// The way to it in that package, from the outside to the inside.
    pub parts: Vec<Part>,
}

/// A step on the way to a symbol.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    /// What it is called.
    pub name: String,
    /// What it is.
    pub kind: PartKind,
}

/// What a [`Part`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartKind {
    /// Such as a module.
    Namespace,
    /// Such as a class or a trait.
    Type,
    /// Such as a field or a constant.
    Term,
    /// A function or method.
    Method,
    /// Such as the `T` of `List<T>`.
    TypeParameter,
    /// An input of a function.
    Parameter,
    /// A macro.
    Macro,
    /// Anything else.
    Meta,
}

impl Symbol {
    /// Reads the text of a symbol. `None` if something about it is odd.
    pub(crate) fn read(text: &str) -> Option<Self> {
        let (scheme, text) = word(text)?;
        let (_manager, text) = word(text)?;
        let (package, text) = word(text)?;
        let (_version, mut text) = word(text)?;
        let mut parts = Vec::new();
        while !text.is_empty() {
            let (part, rest) = Part::read(text)?;
            parts.push(part);
            text = rest;
        }
        Some(Symbol {
            scheme,
            package,
            parts,
        })
    }
}

/// Reads up to the next space. Two spaces are one in the word, and a dot is an empty one.
fn word(text: &str) -> Option<(String, &str)> {
    let mut end = 0;
    loop {
        end += text[end..].find(' ')?;
        if !text[end + 1..].starts_with(' ') {
            break;
        }
        end += 2;
    }
    let word = match &text[..end] {
        "." => String::new(),
        word => word.replace("  ", " "),
    };
    Some((word, &text[end + 1..]))
}

impl Part {
    fn read(text: &str) -> Option<(Self, &str)> {
        let is_in_brackets = text.starts_with(['[', '(']);
        let (name, rest) = name(&text[usize::from(is_in_brackets)..])?;
        let (kind, length) = match rest.chars().next()? {
            ']' if text.starts_with('[') => (PartKind::TypeParameter, 1),
            ')' if text.starts_with('(') => (PartKind::Parameter, 1),
            _ if is_in_brackets => return None,
            '/' => (PartKind::Namespace, 1),
            '#' => (PartKind::Type, 1),
            '.' => (PartKind::Term, 1),
            ':' => (PartKind::Meta, 1),
            '!' => (PartKind::Macro, 1),
            // Something in the brackets tells methods with the same name apart.
            '(' => {
                let end = rest.find(").")?;
                (PartKind::Method, end + 2)
            }
            _ => return None,
        };
        Some((Part { name, kind }, &rest[length..]))
    }
}

/// Reads a name. One with odd letters is in backticks, and two of those are one in it.
fn name(text: &str) -> Option<(String, &str)> {
    let Some(inside) = text.strip_prefix('`') else {
        let is_simple = |letter: char| letter.is_alphanumeric() || "_+-$".contains(letter);
        let end = text.find(|letter| !is_simple(letter))?;
        return (end > 0).then(|| (text[..end].to_owned(), &text[end..]));
    };
    let mut end = 0;
    loop {
        end += inside[end..].find('`')?;
        if !inside[end + 1..].starts_with('`') {
            break;
        }
        end += 2;
    }
    Some((inside[..end].replace("``", "`"), &inside[end + 1..]))
}

#[cfg(test)]
mod tests {
    use super::PartKind::*;
    use super::*;

    fn parts(text: &str) -> Vec<(String, PartKind)> {
        let symbol = Symbol::read(&format!("s m p v {text}")).unwrap();
        let parts = symbol.parts.into_iter();
        parts.map(|part| (part.name, part.kind)).collect()
    }

    #[test]
    fn reads_every_kind() {
        let found = parts("a/B#c.d().e(+1).[F](g)h:i!");
        let expected = [
            ("a", Namespace),
            ("B", Type),
            ("c", Term),
            ("d", Method),
            ("e", Method),
            ("F", TypeParameter),
            ("g", Parameter),
            ("h", Meta),
            ("i", Macro),
        ];
        assert_eq!(found, expected.map(|(name, kind)| (name.to_owned(), kind)));
    }

    #[test]
    fn names_can_have_odd_letters() {
        let found = parts("`src/a b.ts`/`Option<T>`#`a``b`().é().");
        let names: Vec<&str> = found.iter().map(|(name, _)| &**name).collect();
        assert_eq!(names, ["src/a b.ts", "Option<T>", "a`b", "é"]);
    }

    #[test]
    fn reads_the_package() {
        let symbol = Symbol::read("my  tool . a  b . c.").unwrap();
        assert_eq!(symbol.scheme, "my tool");
        assert_eq!(symbol.package, "a b");
        assert_eq!(symbol.parts[0].name, "c");
        let none = Symbol::read("tool . . . c.").unwrap();
        assert_eq!(none.package, "");
    }

    #[test]
    fn odd_ones_are_refused() {
        for text in [
            "",
            " ",
            "local 1",
            "s m p",
            "s m p v a",
            "s m p v /",
            "s m p v [a",
            "s m p v [a)",
            "s m p v a(",
            "s m p v a()",
            "s m p v `a",
            "s m p v ``",
            "s m p v a?",
            "s m p v é",
        ] {
            assert_eq!(Symbol::read(text), None, "{text}");
        }
    }
}
