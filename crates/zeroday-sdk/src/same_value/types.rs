//! Whether two pieces of code name the same types. That is all that differs between
//! `size_of::<Head>()` and `size_of::<Foot>()`, and also between `Table::<Head>::SIZE` and
//! `Table::<Foot>::SIZE`.

use std::collections::HashSet;

use zeroday_ast::{NodeId, Place, Span};

use crate::{Code, Kind};

/// How many types to look at. Real code has a few.
const MAX_TYPES: usize = 200;

/// The types in some code, such as those in `::<&Vec<Head>>`.
struct Written<'a> {
    /// From left to right, also those in others.
    names: Vec<Code<'a>>,
    /// Everything else, such as `&`, `[`, `;` and `4`.
    signs: Vec<&'a str>,
}

impl<'a> Written<'a> {
    /// Reads the types in a call, a name, a cast or a type itself. `None` if nobody can say what is
    /// in there, such as for the `$name` of a macro.
    fn of(code: Code<'a>) -> Option<Self> {
        let whole = code.span();
        match *code.kind() {
            Kind::Call { callee, .. } => Written::of_name(code.at(callee)),
            Kind::New { ty, .. } => Written::read(code, code.at(ty).span(), &[ty], &[]),
            // A `&` in front is not a part of the type in the tree.
            Kind::Cast { value, ty } => {
                let start = code.at(value).span().end;
                Written::read(code, Span { start, ..whole }, &[ty], &[])
            }
            Kind::MethodCall {
                method, ref types, ..
            } => {
                let end = types
                    .last()
                    .map_or(method.end, |&last| code.at(last).span().end);
                let start = method.end;
                Written::read(code, Span { start, end }, types, &[])
            }
            _ => Written::of_name(code),
        }
    }

    fn of_name(code: Code<'a>) -> Option<Self> {
        match code.kind() {
            Kind::Path { segments, types } => Written::read(code, code.span(), types, segments),
            _ => Written::read(code, code.span(), &[code.place.node], &[]),
        }
    }

    /// `own` are the names that somebody else compares.
    fn read(code: Code<'a>, span: Span, types: &[NodeId], own: &[Span]) -> Option<Self> {
        let all = types.iter().flat_map(|&ty| code.at(ty).inside());
        let names: Vec<Code> = all.filter(|code| !segments(*code).is_empty()).collect();
        let parts = names.iter().flat_map(|name| segments(*name)).chain(own);
        let parts: HashSet<u32> = parts.map(|part| part.start).collect();
        let tokens = code.source().tree.tokens(span).iter();
        let tokens = tokens.filter(|token| !parts.contains(&token.start));
        let signs = tokens.map(|token| code.text_of(*token));
        let signs: Vec<&str> = signs.filter(|sign| *sign != "::").collect();
        let is_clear = signs.iter().copied().all(is_sign);
        (is_clear && names.len() <= MAX_TYPES).then_some(Written { names, signs })
    }
}

fn segments<'a>(code: Code<'a>) -> &'a [Span] {
    match code.kind() {
        Kind::NamedType { segments, .. } | Kind::Path { segments, .. } => segments,
        _ => &[],
    }
}

/// Not for a name that the tree has no place for, or the `$` in a macro.
fn is_sign(text: &str) -> bool {
    let is_word = text.starts_with(|c: char| c.is_alphabetic() || c == '_');
    let is_known = matches!(
        text,
        "as" | "const"
            | "dyn"
            | "extern"
            | "false"
            | "fn"
            | "for"
            | "impl"
            | "mut"
            | "true"
            | "unsafe"
    );
    is_known || !is_word && !text.contains('$')
}

impl<'a> Code<'a> {
    /// Whether the types in two calls, names or casts are surely the same.
    pub(super) fn has_same_types(self, other: Code<'a>) -> bool {
        let mut todo = vec![(self, other)];
        for _ in 0..MAX_TYPES {
            let Some((a, b)) = todo.pop() else {
                return true;
            };
            let (Some(own), Some(others)) = (Written::of(a), Written::of(b)) else {
                return false;
            };
            if own.signs != others.signs || own.names.len() != others.names.len() {
                return false;
            }
            for (a, b) in own.names.into_iter().zip(others.names) {
                if a.text() == "Self" || b.text() == "Self" {
                    match (a.without_self(), b.without_self()) {
                        (Some(a), Some(b)) if a == b => {}
                        (Some(a), Some(b)) => todo.push((a, b)),
                        _ => return false,
                    }
                } else if !a.is_same_type_name(b) {
                    return false;
                }
            }
        }
        false
    }

    fn without_self(self) -> Option<Code<'a>> {
        match self.text() {
            "Self" => self.self_type(),
            _ => Some(self),
        }
    }

    fn is_same_type_name(self, other: Code<'a>) -> bool {
        let (parameter, others) = (self.parameter(), other.parameter());
        if parameter.is_some() || others.is_some() {
            return parameter == others && self.text() == other.text();
        }
        let (own, others) = (self.definitions(), other.definitions());
        if !own.is_empty() || !others.is_empty() {
            return own == others;
        }
        let names = self.full_names();
        // Nobody knows where a name without a path is from, unless it is one like `u8`.
        let is_clear = names.iter().all(|name| name.contains("::"))
            || self.type_of().is_some()
            || self.place.file == other.place.file;
        is_clear && !names.is_empty() && names == other.full_names()
    }

    /// Where the `T` in `T` or `T::LEN` is from, if it is one of `impl<T>` or `fn f<T>()`.
    fn parameter(self) -> Option<Place> {
        let first = self.text_of(*segments(self).first()?);
        let tree = &self.source().tree;
        let mut around = self.around();
        let from = around.find(|code| {
            let mut names = tree.generics(code.place.node).iter();
            names.any(|&name| tree.text(name) == first)
        });
        from.map(|code| code.place)
    }

    /// Whether the start of two names with a `::` stands for the same type. After
    /// `type Heads = Table<Head>;`, a `Heads::SIZE` has types that nobody sees.
    pub(super) fn has_same_owner(self, other: Code<'a>) -> bool {
        let owner = |code: Code<'a>| match segments(code) {
            [.., owner, _] => Some(code.text_of(*owner)),
            _ => None,
        };
        let is_plain = |code: Code<'a>| {
            let written = owner(code);
            let names = code.full_names();
            let mut owners = names.iter().map(|name| name.rsplit("::").nth(1));
            code.parameter().is_none()
                && (written.is_none() || owners.all(|owner| owner == written))
        };
        if is_plain(self) && is_plain(other) {
            return true;
        }
        let module = |code: Code<'a>| {
            code.around().find(|around| {
                let kind = around.kind();
                matches!(kind, Kind::File { .. } | Kind::Module { .. })
            })
        };
        owner(self) == owner(other)
            && module(self) == module(other)
            && self.parameter() == other.parameter()
            && (owner(self) != Some("Self") || self.self_type() == other.self_type())
    }

    /// Whether this item can be another one for each type, such as the `SIZE` in an
    /// `impl<T> Table<T>` or in a trait.
    pub(super) fn is_for_many_types(self) -> bool {
        let tree = &self.source().tree;
        let mut around = std::iter::once(self).chain(self.around());
        around.any(|code| {
            matches!(code.kind(), Kind::Interface { .. })
                || !tree.generics(code.place.node).is_empty()
        })
    }

    /// Whether this has one of the types in it that it can be there for, such as the `T` in
    /// `size_of::<T>()`.
    pub(super) fn has_open_types(self) -> bool {
        self.is_for_many_types()
            && self.inside().any(|code| {
                let is_own = || {
                    segments(code)
                        .first()
                        .is_some_and(|&name| code.text_of(name) == "Self")
                };
                code.parameter().is_some() || is_own()
            })
    }

    /// The type that somebody wrote for a constant or a variable.
    pub(super) fn declared_type(self) -> Option<Code<'a>> {
        let mut at = self;
        while let Kind::Borrow { value, .. } = *at.kind() {
            at = at.at(value);
        }
        let by = match at.kind() {
            Kind::Global { .. } => Some(at),
            Kind::Path { .. } => at.created_by().or_else(|| match at.definitions()[..] {
                [only] => Some(only),
                _ => None,
            }),
            _ => None,
        }?;
        match *by.kind() {
            Kind::Global { ty, .. } | Kind::Let { ty, .. } => ty.map(|ty| by.at(ty)),
            _ => None,
        }
    }
}
