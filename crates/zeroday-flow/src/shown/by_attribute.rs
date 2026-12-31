//! What the text of a type shows if an attribute says it, as in `#[error("no {name}")]` of
//! `thiserror` and `#[display("no {name}")]` of `derive_more`, or the docs with `displaydoc`.

use zeroday_ast::{File, Kind, NodeId, Place, Project, Span, Tree, shown_by_text};

use super::{Shown, shown_by_hand};

/// The fields that the texts of a struct show, or those of all cases of an enum. `None` if there
/// are no such texts.
pub(super) fn fields(project: &Project, ty: &str) -> Option<Vec<Shown>> {
    let mut found = Vec::new();
    let mut has_text = false;
    // What an own `impl Debug` shows of all cases, once a text has a `{self:?}`.
    let mut by_hand = None;
    let mut shown_by = |part: &Part, text: &Text| {
        let mut shown = part.shown_by(text);
        if text.shows_itself() {
            let by_hand = by_hand.get_or_insert_with(|| shown_by_hand(project, ty, "Debug"));
            match by_hand {
                // They are only needed once, so this takes them out.
                Some(all) => shown.append(all),
                None => shown.extend(part.shown_by_macro(project)),
            }
        }
        shown
    };
    for &place in project.defined(ty) {
        let tree = &project.file(place.file).tree;
        let Kind::TypeDef { parts, .. } = tree.kind(place.node) else {
            return None;
        };
        let sources = sources(project, place)?;
        let texts_of = |item| -> Vec<Text> {
            let all = sources.iter().flat_map(|&source| texts(tree, item, source));
            all.collect()
        };
        let is_case = |&&part: &&NodeId| matches!(tree.kind(part), Kind::Variant { .. });
        let cases: Vec<NodeId> = parts.iter().filter(is_case).copied().collect();
        // The text above an enum is for the cases that have none, or it goes around theirs.
        let above = texts_of(place.node);
        has_text |= !above.is_empty();
        if cases.is_empty() {
            let part = Part::new(tree, place, ty.to_owned(), parts);
            found.extend(above.iter().flat_map(|text| shown_by(&part, text)));
        }
        let is_around = above.iter().any(|text| text.is_around_a_case());
        for case in cases {
            let Kind::Variant { name, parts } = tree.kind(case) else {
                continue;
            };
            let own = texts_of(case);
            has_text |= !own.is_empty();
            let owner = format!("{ty}::{}", tree.text(*name));
            let part = Part::new(tree, place, owner, parts);
            if own.is_empty() && sources.contains(&Source::Docs) {
                // Each case needs its own, so there is one that we do not see.
                found.extend(part.all(None));
            } else if own.is_empty() && (above.is_empty() || is_around) {
                found.extend(part.all(Some("Display")));
            }
            let texts = own.iter().chain(&above);
            found.extend(texts.flat_map(|text| shown_by(&part, text)));
        }
    }
    has_text.then_some(found)
}

/// Where a macro takes the text of a type from.
#[derive(Clone, Copy, PartialEq)]
enum Source {
    /// From an attribute with this name.
    Attribute(&'static str),
    /// From the docs of the type or case, which can also be a `#[doc = ".."]`.
    Docs,
}

impl Source {
    /// The one of a macro, by its full name.
    fn of(derived: &str) -> Option<Self> {
        let (library, _) = derived.split_once("::")?;
        match (library, derived.rsplit("::").next()?) {
            ("thiserror" | "thiserror_core" | "thiserror_no_std", "Error") => {
                Some(Source::Attribute("error"))
            }
            // Some versions have it in `derive_more::with_trait` too.
            ("derive_more", "Display") => Some(Source::Attribute("display")),
            ("displaydoc", "Display") => Some(Source::Docs),
            _ => None,
        }
    }
}

/// Where the macros of a type take its text from. `None` if that can be one of a library that we do
/// not know. Others have a `#[display("{part.text}")]` too, with rules of their own.
fn sources(project: &Project, ty: Place) -> Option<Vec<Source>> {
    let file = project.file(ty.file);
    let mut found = Vec::new();
    for derived in file.tree.derived(ty.node) {
        let names = file.names.globals(derived);
        let mut all = names.iter().map(|name| Source::of(name));
        match all.next().flatten() {
            Some(source) if all.all(|other| other == Some(source)) => found.push(source),
            Some(_) => return None,
            None if names.iter().any(|name| name.ends_with("Display")) => return None,
            None => {}
        }
    }
    (!found.is_empty()).then_some(found)
}

/// What an attribute says about a text.
enum Text<'a> {
    /// It is the one of the only field.
    OfTheField,
    /// The text, and the code after it.
    Written(&'a str, &'a str),
    /// We cannot read it, as after `fmt = show`.
    Unclear,
}

impl<'a> Text<'a> {
    /// `None` for an attribute that is about something else, such as `#[error(ignore)]` or
    /// `#[display(bound(..))]`.
    fn of(tree: &'a Tree, attribute: NodeId) -> Option<Self> {
        // Something like `.name` is no code by itself, so not all of it is in the tree.
        let span = tree.node(attribute).span;
        let words = tree.tokens(span).iter().copied();
        let mut words = words.skip_while(|&word| tree.text(word) != "(").skip(1);
        let mut first = words.next()?;
        let mut second = words.next().map_or("", |word| tree.text(word));
        // `fmt = ".."` in an older `derive_more`
        let is_named = tree.text(first) == "fmt" && second == "=";
        if is_named {
            first = words.next()?;
            second = "";
        }
        match tree.text(first) {
            text if is_text(text) => {
                let rest = Span {
                    start: first.end,
                    end: span.end,
                };
                Some(Text::Written(text, tree.text(rest)))
            }
            "transparent" => Some(Text::OfTheField),
            _ if is_named || second == "!" => Some(Text::Unclear),
            _ => None,
        }
    }

    /// The one in `#[doc = ".."]`. `None` for something like `#[doc(hidden)]`.
    fn of_doc(tree: &'a Tree, attribute: NodeId) -> Option<Self> {
        let words = tree.tokens(tree.node(attribute).span).iter();
        let words = words.map(|&word| tree.text(word));
        let mut words = words.skip_while(|&word| word != "doc").skip(1);
        if words.next()? != "=" {
            return None;
        }
        let text = words.next().filter(|text| is_text(text));
        Some(text.map_or(Text::Unclear, |text| Text::Written(text, "")))
    }

    /// Whether a text above an enum has the one of each case in it.
    fn is_around_a_case(&self) -> bool {
        match self {
            Text::Written(text, rest) => text.contains("_variant") || rest.contains("_variant"),
            Text::OfTheField | Text::Unclear => true,
        }
    }

    /// Whether it has a `{self:?}`.
    fn shows_itself(&self) -> bool {
        match self {
            Text::Written(text, _) => shown_by_text(text).contains(&("self", Some("Debug"))),
            Text::OfTheField | Text::Unclear => false,
        }
    }
}

/// What one source says about the text of a type or case.
fn texts(tree: &Tree, item: NodeId, source: Source) -> Vec<Text<'_>> {
    let named = |wanted: &'static str| {
        let attributes = tree.attributes(item).into_iter();
        attributes.filter(move |&attribute| {
            let name = tree.kind(tree.name_node(attribute)).name();
            name.is_some_and(|name| tree.text(name) == wanted)
        })
    };
    match source {
        Source::Attribute(name) => {
            let texts = named(name).filter_map(|attribute| Text::of(tree, attribute));
            texts.collect()
        }
        Source::Docs => {
            let above = tree.docs_above(item).into_iter();
            let above = above.map(|line| Text::Written(tree.text(line), ""));
            let others = named("doc").filter_map(|attribute| Text::of_doc(tree, attribute));
            above.chain(others).collect()
        }
    }
}

fn is_text(word: &str) -> bool {
    word.ends_with(['"', '#']) && word.contains('"')
}

/// Whether a type has the `Debug` that std writes, and no other one. Those of `derivative` and
/// others can show a field with any function. We do not see the one of a `use derive_more::*`.
fn has_usual_debug(file: &File, ty: NodeId) -> bool {
    let tree = &file.tree;
    let name = |id: NodeId| tree.kind(id).name().map(|name| tree.text(name));
    let all = tree.derived(ty).into_iter();
    let mut all = all.filter(|&id| name(id) == Some("Debug"));
    let (Some(debug), None) = (all.next(), all.next()) else {
        return false;
    };
    let around = tree.node(debug).parent;
    let names = file.names.globals(debug);
    let is_usual =
        |name: &String| ["Debug", "std::fmt::Debug", "core::fmt::Debug"].contains(&&**name);
    around.is_some_and(|around| name(tree.name_node(around)) == Some("derive"))
        && names.iter().all(is_usual)
}

/// A struct, or a case of an enum.
struct Part {
    /// Where the type is.
    ty: Place,
    name: String,
    /// The name or number of each field, with its type.
    fields: Vec<(String, NodeId)>,
}

impl Part {
    fn new(tree: &Tree, ty: Place, name: String, parts: &[NodeId]) -> Self {
        let fields = parts.iter().enumerate().filter_map(|(number, &part)| {
            let Kind::FieldDef { name, ty } = *tree.kind(part) else {
                return None;
            };
            let name = name.map_or(number.to_string(), |name| tree.text(name).to_owned());
            Some((name, ty))
        });
        Part {
            ty,
            name,
            fields: fields.collect(),
        }
    }

    fn all(&self, interface: Option<&'static str>) -> Vec<Shown> {
        let all = self.fields.iter();
        all.map(|field| self.shown(field, interface)).collect()
    }

    fn shown(&self, (name, ty): &(String, NodeId), interface: Option<&'static str>) -> Shown {
        let ty = Place {
            node: *ty,
            ..self.ty
        };
        Shown {
            owner: self.name.clone(),
            field: name.clone(),
            with: interface.map(|interface| (ty, interface)),
        }
    }

    /// The field with a name. The first one of a tuple is `0`, and `_0` in `derive_more`.
    fn field(&self, name: &str) -> Option<&(String, NodeId)> {
        let named = |name: &str| self.fields.iter().find(|(field, _)| field == name);
        let is_number = |name: &&str| name.starts_with(|c: char| c.is_ascii_digit());
        named(name).or_else(|| named(name.strip_prefix('_').filter(is_number)?))
    }

    /// The fields that `{self:?}` shows, if a macro wrote the `Debug`. It can leave some out, as
    /// after `#[debug(skip)]`, but we do not know that here.
    fn shown_by_macro(&self, project: &Project) -> Vec<Shown> {
        let is_usual = has_usual_debug(project.file(self.ty.file), self.ty.node);
        self.all(is_usual.then_some("Debug"))
    }

    /// The fields that a text shows. If it is one that we cannot read, that is all of them. Those
    /// of a `{self:?}` are not in it.
    fn shown_by(&self, text: &Text) -> Vec<Shown> {
        let (text, rest) = match *text {
            Text::OfTheField => return self.all(Some("Display")),
            Text::Unclear => return self.all(None),
            Text::Written(text, rest) => (text, rest),
        };
        let names = shown_by_text(text);
        // Such as `{self}` or `{self:x}`.
        let is_itself = |(name, how): &(&str, Option<&str>)| {
            name.split('.').next() == Some("self") && (*name, *how) != ("self", Some("Debug"))
        };
        if names.iter().any(is_itself) {
            return self.all(None);
        }
        // None of the three can read `{part.text}` now. If one ever does, that is in `part`.
        let first = |name: &str| self.field(name.split('.').next()?);
        let names = names.into_iter();
        let names = names.filter_map(|(name, interface)| Some((first(name)?, interface)));
        let mut found: Vec<Shown> = names.map(|(field, how)| self.shown(field, how)).collect();
        // In an older `derive_more`, the code is in a text too.
        let is_word = |letter: char| letter.is_alphanumeric() || letter == '_';
        let mut rest = rest;
        while let Some(start) = rest.find(is_word) {
            rest = &rest[start..];
            let (word, after) = rest.split_at(rest.find(|c| !is_word(c)).unwrap_or(rest.len()));
            rest = after;
            if word == "self" {
                let field = after.strip_prefix('.').unwrap_or_default();
                let end = field.find(|c| !is_word(c)).unwrap_or(field.len());
                if self.field(&field[..end]).is_none() || field[end..].starts_with('(') {
                    return self.all(None);
                }
            }
            found.extend(self.field(word).map(|field| self.shown(field, None)));
        }
        found
    }
}
