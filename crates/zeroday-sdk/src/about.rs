//! What is written about some code: its docs, comments, attributes and conditions.

use zeroday_ast::{Kind, Span};

use crate::{Code, TextHit, text};

/// What is on in a program for Windows, for [`Code::is_built`]. `None` for all that has nothing to
/// do with it, such as a feature.
///
/// ```
/// use zeroday_sdk::{Code, FileCx, on_windows};
///
/// /// What uses `libc` in a program for Windows.
/// fn also_on_windows<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
///     let mut all = cx.uses_of("libc");
///     all.retain(|code| code.is_built(on_windows) != Some(false));
///     all
/// }
/// ```
pub fn on_windows(name: &str, value: Option<&str>) -> Option<bool> {
    match name {
        "windows" => Some(true),
        "unix" => Some(false),
        "target_os" | "target_family" => Some(value == Some("windows")),
        _ => None,
    }
}

impl<'a> Code<'a> {
    /// The docs of an item, field or variant, without the `///`. That includes `/** .. */`,
    /// `#[doc = ".."]`, and `//!` for a file or module. Empty if there are none.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx};
    ///
    /// /// Public functions that can fail, but do not say when.
    /// fn undocumented<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let mut all = cx.functions();
    ///     all.retain(|function| {
    ///         let can_fail = function.result().is_some_and(|ty| ty.name() == "Result");
    ///         function.is_public() && can_fail && !function.docs().contains("# Errors")
    ///     });
    ///     all
    /// }
    /// ```
    pub fn docs(self) -> String {
        let tree = &self.source().tree;
        let above = self.comments_before(self.start(), true).into_iter();
        let above = above.filter(|span| is_docs(tree.text(*span), ["///", "/**"]));
        let mut parts: Vec<(u32, String)> = above
            .chain(self.inner_docs())
            .map(|span| (span.start, plain(tree.text(span))))
            .collect();
        let attributes = self.attributes().into_iter();
        parts.extend(attributes.filter_map(|attribute| {
            let text = attribute.setting_value("doc")?.quoted()?;
            Some((attribute.span().start, text.replace("\\n", "\n")))
        }));
        parts.sort();
        let parts: Vec<String> = parts.into_iter().map(|(_, text)| text).collect();
        parts.join("\n")
    }

    /// The comments right above this code, or above the statement, field or `match` arm it is
    /// in. Attributes can be in between, but no empty line. This also gives docs.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx, Kind};
    ///
    /// /// Every `unsafe` block that nobody explained.
    /// fn unexplained<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let is_explained = |code: Code| {
    ///         code.comments_above().iter().any(|comment| comment.text().contains("SAFETY:"))
    ///     };
    ///     cx.find(|code| {
    ///         matches!(code.kind(), Kind::Other { name: "unsafe", .. }) && !is_explained(code)
    ///     })
    /// }
    /// ```
    pub fn comments_above(self) -> Vec<TextHit<'a>> {
        let is_list = |code: Code| {
            matches!(
                code.kind(),
                Kind::Block { .. }
                    | Kind::Closure { .. }
                    | Kind::File { .. }
                    | Kind::Function { .. }
                    | Kind::Impl { .. }
                    | Kind::Interface { .. }
                    | Kind::Module { .. }
                    | Kind::TypeDef { .. }
            )
        };
        let around = self.around().take_while(|code| !is_list(*code));
        let mut whole = std::iter::once(self).chain(around);
        let found = whole.find_map(|code| {
            let found = code.comments_before(code.start(), false);
            (!found.is_empty()).then_some(found)
        });
        text::hits(self.run, self.place.file, &found.unwrap_or_default())
    }

    /// Whether this is compiled, if `ask` says which options are on. `None` if that depends on
    /// options that `ask` says `None` for.
    ///
    /// It knows `#[cfg(..)]` and `cfg_if!`, also around the module and on the line `mod name;`
    /// in another file. A plain `if cfg!(unix)` does not count, because its code always has to
    /// compile. In another macro, such as your own `on_unix! { .. }`, the answer is `None`,
    /// because it can add a condition.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx};
    ///
    /// /// What uses `redis` if the feature `cache` is off.
    /// fn without_cache<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let is_on = |name: &str, value: Option<&str>| match (name, value) {
    ///         ("feature", Some("cache")) => Some(false),
    ///         _ => None,
    ///     };
    ///     let mut all = cx.uses_of("redis");
    ///     all.retain(|code| code.is_built(is_on) != Some(false));
    ///     all
    /// }
    /// ```
    pub fn is_built(self, ask: impl Fn(&str, Option<&str>) -> Option<bool>) -> Option<bool> {
        self.project().is_built(self.place, &ask)
    }

    /// Whether `#[derive(..)]` above a type has this name, such as `Debug` or
    /// `serde::Serialize`. It also looks into `#[cfg_attr(..)]`.
    pub fn derives(self, wanted: &str) -> bool {
        self.run.check_own_name("derives", wanted);
        let derived = self.source().tree.derived(self.place.node).into_iter();
        let mut derived = derived.map(|name| self.at(name));
        // The `Debug` in `#[educe(Debug = ..)]` has no full name.
        let is_label = |code: Code| matches!(code.kind(), Kind::Named { .. });
        derived.any(|one| one.is_named(wanted) || is_label(one) && one.name() == wanted)
    }

    /// What is in the brackets of an attribute such as `#[serde(..)]`. If it has several of
    /// them, that is everything together. It also looks into `#[cfg_attr(..)]`.
    ///
    /// ```
    /// use zeroday_sdk::{Code, Kind};
    ///
    /// /// Whether serde leaves this field out.
    /// fn is_left_out(field: Code) -> bool {
    ///     field.attribute_args("serde").iter().any(|setting| setting.name() == "skip")
    /// }
    /// ```
    pub fn attribute_args(self, attribute: &str) -> Vec<Code<'a>> {
        let mut found = Vec::new();
        for one in self.attributes() {
            if one.is_named(attribute) {
                found.extend(one.args());
            } else if one.name() == "cfg_attr" {
                // The first one is the condition.
                let inner = one.args().into_iter().skip(1);
                let inner = inner.filter(|inner| inner.written_name() == attribute);
                found.extend(inner.flat_map(Code::args));
            }
        }
        found
    }

    /// The value of one setting, such as the text in `#[serde(rename = "id")]` for `serde` and
    /// `rename`. For a word without a value, as in `#[serde(skip)]`, that is the word itself.
    /// So this is also something for `#[serde(skip = false)]`. Look at the value if that matters.
    ///
    /// ```
    /// use zeroday_sdk::Code;
    ///
    /// /// The name of a field in JSON.
    /// fn json_name(field: Code) -> &str {
    ///     let renamed = field.attribute_value("serde", "rename").and_then(Code::quoted);
    ///     renamed.unwrap_or(field.name())
    /// }
    /// ```
    pub fn attribute_value(self, attribute: &str, name: &str) -> Option<Code<'a>> {
        let mut settings = self.attribute_args(attribute).into_iter();
        let one = settings.find(|setting| setting.name() == name)?;
        Some(one.value().unwrap_or(one))
    }

    /// The value in an attribute such as `#[doc = ".."]`.
    fn setting_value(self, name: &str) -> Option<Code<'a>> {
        (self.name() == name).then(|| self.args().into_iter().next())?
    }

    /// The name as it is in the code.
    fn written_name(self) -> &'a str {
        let tree = &self.source().tree;
        tree.text(tree.node(tree.name_node(self.place.node)).span)
    }

    /// Where it starts, with its attributes.
    fn start(self) -> u32 {
        self.source().tree.with_attributes(self.place.node).start
    }

    /// The comments that end right before a place, from top to bottom. An empty line only ends
    /// them if they are no docs.
    fn comments_before(self, start: u32, only_docs: bool) -> Vec<Span> {
        let tree = &self.source().tree;
        let all = tree.comments();
        let count = all.partition_point(|comment| comment.start < start);
        let mut found = Vec::new();
        let mut start = start;
        for &comment in all[..count].iter().rev() {
            if comment.end > start {
                break;
            }
            let between = &tree.source()[comment.end as usize..start as usize];
            // The comment can have the end of its line in it.
            let has_line = tree.text(comment).ends_with('\n');
            let lines = between.matches('\n').count() + usize::from(has_line);
            let is_close = between.trim().is_empty() && (only_docs || lines < 2);
            if !is_close || !self.is_first_in_line(comment) {
                break;
            }
            found.push(comment);
            start = comment.start;
        }
        found.reverse();
        // Comments can also be between the attributes, or between them and the code.
        let end = self.span().start;
        let inside = all[count..].iter().take_while(|comment| comment.end <= end);
        found.extend(inside);
        found
    }

    /// Whether nothing but a comment is before this in its line. Otherwise it is about that.
    fn is_first_in_line(self, comment: Span) -> bool {
        let tree = &self.source().tree;
        let line = tree.line_starts()[tree.line(comment.start) - 1];
        // Only what the parser read counts, so this is also fast in a very long line.
        let before = Span {
            start: line,
            end: comment.start,
        };
        tree.tokens(before).is_empty()
    }

    /// The `//!` at the start of a file or module.
    fn inner_docs(self) -> Vec<Span> {
        if !matches!(self.kind(), Kind::File { .. } | Kind::Module { .. }) {
            return Vec::new();
        }
        let tree = &self.source().tree;
        let span = self.span();
        let all = tree.comments().iter().copied();
        let inside = all.filter(|comment| span.contains(*comment));
        let docs = inside.filter(|comment| is_docs(tree.text(*comment), ["//!", "/*!"]));
        // Those of a module in here are about that one.
        let is_own = |comment: &Span| {
            let around = tree.around(tree.node_at(*comment));
            let here = std::iter::once(tree.node_at(*comment)).chain(around);
            let mut modules =
                here.filter(|&id| matches!(tree.kind(id), Kind::File { .. } | Kind::Module { .. }));
            modules.next() == Some(self.place.node)
        };
        docs.filter(is_own).collect()
    }
}

/// Whether a comment is a part of the docs. `////` is not.
fn is_docs(comment: &str, starts: [&str; 2]) -> bool {
    starts.iter().any(|start| comment.starts_with(start))
        && !["////", "/***"]
            .iter()
            .any(|other| comment.starts_with(other))
}

/// The text of a comment without the signs around it.
fn plain(comment: &str) -> String {
    let comment = comment.trim_end();
    if let Some(line) = comment.strip_prefix("//") {
        let line = line.trim_start_matches(['/', '!']);
        return line.strip_prefix(' ').unwrap_or(line).to_owned();
    }
    let inside = comment.trim_start_matches(['/', '*', '!']);
    let inside = inside.trim_end_matches(['/', '*']);
    let lines = inside.lines().map(|line| {
        let line = line.trim_start();
        let line = line.strip_prefix('*').unwrap_or(line);
        line.strip_prefix(' ').unwrap_or(line)
    });
    lines.collect::<Vec<_>>().join("\n").trim().to_owned()
}
