//! What rust-analyzer calls things in a SCIP index.

use zeroday_scip::{Part, PartKind, Symbol};

/// A function or method.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Method {
    /// Its own name, without the type.
    pub name: String,
    /// The package that it is in.
    pub package: String,
    /// Where it is written.
    pub of: MethodOf,
}

/// Where a method is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MethodOf {
    /// In `trait Store`. Any type can have its own.
    Trait,
    /// In `impl Store for Db`.
    TraitImpl {
        /// Whether the type can have another one in it, such as `Box<W>`. Its method then
        /// often calls that of the other one.
        is_around_another: bool,
    },
    /// In `impl Db`, or a function without a type.
    Itself,
}

impl Method {
    /// `None` for a symbol that is something else. A method of a type is
    /// `impl#[Db]find().`, that of a trait for a type is `impl#[Db][Store]find().`, and one
    /// that a trait asks for is `Store#find().`.
    pub fn read(symbol: Symbol) -> Option<Self> {
        let (last, before) = symbol.parts.split_last()?;
        let is = |part: &Part, kind| part.kind == kind;
        let of = match before {
            [.., ty, tr] if is(ty, PartKind::TypeParameter) && is(tr, PartKind::TypeParameter) => {
                MethodOf::TraitImpl {
                    is_around_another: ty.name.contains(['<', '&', '(', '[']),
                }
            }
            [.., ty] if is(ty, PartKind::Type) => MethodOf::Trait,
            _ => MethodOf::Itself,
        };
        is(last, PartKind::Method).then(|| Method {
            name: last.name.clone(),
            package: symbol.package.clone(),
            of,
        })
    }
}

/// Whether some code calls a method without its name. `a + b` is a call to `add`, and
/// `.await` one to `poll`.
pub fn is_operator(text: &str) -> bool {
    let is_sign = |c: char| c.is_ascii_punctuation() && c != '_';
    text == "await" || !text.is_empty() && text.chars().all(is_sign)
}

/// A name without the `r#` that it needs if it is also a word of the language.
pub fn plain_name(written: &str) -> &str {
    written.strip_prefix("r#").unwrap_or(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(parts: &[(&str, PartKind)]) -> Option<MethodOf> {
        let part = |&(name, kind): &(&str, PartKind)| Part {
            name: name.to_owned(),
            kind,
        };
        let method = Method::read(Symbol {
            scheme: "rust-analyzer".to_owned(),
            package: "shop".to_owned(),
            parts: parts.iter().map(part).collect(),
        })?;
        assert_eq!((&*method.name, &*method.package), ("find", "shop"));
        Some(method.of)
    }

    #[test]
    fn a_method_has_a_place() {
        let module = ("db", PartKind::Namespace);
        let block = ("impl", PartKind::Type);
        let find = ("find", PartKind::Method);
        let of = |name| (name, PartKind::TypeParameter);
        assert_eq!(read(&[module, find]), Some(MethodOf::Itself));
        assert_eq!(
            read(&[module, block, of("Db"), find]),
            Some(MethodOf::Itself)
        );
        let store = ("Store", PartKind::Type);
        assert_eq!(read(&[module, store, find]), Some(MethodOf::Trait));
        for (ty, is_around_another) in [("Db", false), ("Box<W>", true), ("&mut W", true)] {
            assert_eq!(
                read(&[block, of(ty), of("Store"), find]),
                Some(MethodOf::TraitImpl { is_around_another })
            );
        }
        assert_eq!(read(&[module, store]), None);
    }

    #[test]
    fn some_calls_have_no_name() {
        for sign in ["+", "==", "?", "[", "await"] {
            assert!(is_operator(sign), "{sign}");
        }
        for name in ["add", "_", "poll", ""] {
            assert!(!is_operator(name), "{name}");
        }
        assert_eq!(
            (plain_name("r#type"), plain_name("ready")),
            ("type", "ready")
        );
    }
}
