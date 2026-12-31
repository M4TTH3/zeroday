//! What is written about some code: its docs, comments, attributes and conditions.

use zeroday_ast::{Kind, Span, Tree};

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
    /// in. Attributes can be in between, but no empty line. This also gives docs. To also get the
    /// comments beside some code, use [`Code::comments`].
    ///
    /// For the `x.unwrap()` in `list.map(|x| x.unwrap())`, a comment above the whole statement or
    /// above the `.map` counts too, and the same goes for `unsafe` and `async` blocks. But that ends
    /// at a closure or block with more than one statement, since the comment can be about any of
    /// them. It always ends at the body of an `if`, a loop or a function.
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
        text::hits(self.run, self.place.file, &self.spans_above())
    }

    fn spans_above(self) -> Vec<Span> {
        let mut above = self.comments_before(self.start(), false);
        let mut in_chains: Vec<Span> = Vec::new();
        let mut inner = self;
        for code in self.around() {
            if !above.is_empty() || !code.shares_comments_with(inner) {
                break;
            }
            // All links of a chain start at the same place, and a chain can be very long.
            if code.start() != inner.start() {
                above = code.comments_before(code.start(), false);
            }
            // For the `x.unwrap()` in `list.iter().map(|x| x.unwrap())`, those above the `.map`.
            if let Kind::MethodCall { receiver, .. } = *code.kind()
                && code.at(receiver) != inner
            {
                in_chains.extend(code.comments_in_chain());
            }
            inner = code;
        }
        above.extend(in_chains);
        above.sort_by_key(|comment| comment.start);
        above
    }

    /// Whether a comment above this is also about the code right inside of it. In a closure or an
    /// `unsafe` block with several statements, nobody knows which one it is about.
    fn shares_comments_with(self, inner: Code<'a>) -> bool {
        let is_wrapper = |code: Code| {
            let kind = code.kind();
            matches!(kind, Kind::Async { .. } | Kind::Closure { .. })
                || matches!(kind, Kind::Other { name: "unsafe", .. })
        };
        match self.kind() {
            Kind::Block { body, value, .. } => {
                body.len() + usize::from(value.is_some()) == 1
                    && self.around().next().is_some_and(is_wrapper)
            }
            Kind::Closure { body, .. } => self.at(*body) == inner,
            kind => !matches!(
                kind,
                Kind::File { .. }
                    | Kind::Function { .. }
                    | Kind::Impl { .. }
                    | Kind::Interface { .. }
                    | Kind::Module { .. }
                    | Kind::TypeDef { .. }
            ),
        }
    }

    /// The comments about this code. These are the ones from [`Code::comments_above`], those before
    /// the last `.name` of a chain, and those at the end of the lines where this code starts and ends.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx};
    ///
    /// /// Every `x.unwrap()` without a reason, such as `x.unwrap() // never empty`.
    /// fn unexplained<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let mut all = cx.method_calls("unwrap");
    ///     all.retain(|unwrap| unwrap.comments().is_empty());
    ///     all
    /// }
    /// ```
    ///
    /// At the end of a line, a comment is about all code in it, so two calls can have the same one.
    /// Where the code starts, it only counts right after a bracket, as in `unsafe { // SAFETY: ..`.
    pub fn comments(self) -> Vec<TextHit<'a>> {
        let mut found = self.spans_above();
        found.extend(self.comments_in_chain());
        found.extend(self.comments_beside());
        found.sort_by_key(|comment| comment.start);
        found.dedup();
        text::hits(self.run, self.place.file, &found)
    }

    /// Those before the `.name` in a chain, which are after what it is called on.
    fn comments_in_chain(self) -> &'a [Span] {
        let tree = &self.source().tree;
        let (of, end) = match *self.kind() {
            Kind::MethodCall {
                receiver, method, ..
            } => (receiver, method.start),
            Kind::Field { of, name } => (of, name.start),
            Kind::Await { value } | Kind::OrReturn { value } => (value, self.span().end),
            _ => return &[],
        };
        let start = tree.node(of).span.end;
        let found = comments_in(tree, start, end);
        // In `map.get(k) // why`, with the `.unwrap()` in a later line, that is about the `get`.
        let line = tree.line(start.saturating_sub(1));
        if tree.line(end.saturating_sub(1)) == line {
            return found;
        }
        let above = found.partition_point(|comment| tree.line(comment.start) == line);
        &found[above..]
    }

    /// Those in the lines where this starts and ends. A line can have thousands of comments, so this
    /// only looks at the first and the last one.
    fn comments_beside(self) -> Vec<Span> {
        let tree = &self.source().tree;
        let source = tree.source();
        let span = self.span();
        let end_of_line = |byte: u32| {
            let next = tree.line_starts().get(tree.line(byte)).copied();
            next.unwrap_or(source.len() as u32)
        };
        let last_byte = span.end.saturating_sub(1).max(span.start);
        let after = comments_in(tree, span.end, end_of_line(last_byte));
        // The one in `f(x.a() /* why */, y)` is only about what is next to it.
        let is_next = |comment: &&Span| {
            let between = Span {
                start: span.end,
                end: comment.start,
            };
            tree.tokens(between).is_empty()
        };
        let is_line = |comment: &&Span| tree.text(**comment).starts_with("//");
        let mut found: Vec<Span> = after.first().filter(is_next).into_iter().copied().collect();
        found.extend(after.last().filter(is_line));

        let inside = comments_in(tree, span.start, end_of_line(span.start).min(span.end));
        let is_after_bracket = |comment: &&Span| {
            let before = source[span.start as usize..comment.start as usize].trim_end();
            before.ends_with(['{', '(', '['])
        };
        found.extend(inside.first().filter(is_after_bracket));
        found.extend(inside.last().filter(is_after_bracket));

        // `/* why */ x.a()`
        let count = tree
            .comments()
            .partition_point(|comment| comment.end <= span.start);
        let is_before = |comment: &&Span| {
            let between = &source[comment.end as usize..span.start as usize];
            between.trim().is_empty() && !between.contains('\n') && !is_line(comment)
        };
        found.extend(tree.comments()[..count].last().filter(is_before));
        found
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

    /// Whether some build has this code and the other one too. `None` if nobody can say.
    ///
    /// It knows the same as [`Code::is_built`], and that no computer has both `unix` and `windows`,
    /// or two values of `target_os` and such. A feature counts for one package, because another
    /// one can have it off.
    ///
    /// ```
    /// use zeroday_sdk::Code;
    ///
    /// /// Two constants of the same name and value, where one of them would be enough.
    /// fn is_double(one: Code, other: Code) -> bool {
    ///     let is_same = one.name() == other.name() && one.text() == other.text();
    ///     is_same && one != other && one.is_built_with(other) == Some(true)
    /// }
    /// ```
    ///
    /// Calls already go by this. A call in code for Windows never goes to a function that is only
    /// there for Linux.
    pub fn is_built_with(self, other: Code) -> Option<bool> {
        self.project().are_together(self.place, other.place)
    }

    /// Whether `#[derive(..)]` above a type has this name, such as `Debug` or
    /// `serde::Serialize`. It also looks into `#[cfg_attr(..)]`, and into an own macro if the type
    /// is in a call of it, as in `make! { struct User { .. } }`.
    pub fn derives(self, wanted: &str) -> bool {
        self.run.check_own_name("derives", wanted);
        let mut derived = self.with_made_from().flat_map(|one| {
            let derived = one.source().tree.derived(one.place.node).into_iter();
            derived.map(move |name| one.at(name))
        });
        // The `Debug` in `#[educe(Debug = ..)]` has no full name.
        let is_label = |code: Code| matches!(code.kind(), Kind::Named { .. });
        derived.any(|one| one.is_named(wanted) || is_label(one) && one.name() == wanted)
    }

    /// What is in the brackets of an attribute such as `#[serde(..)]`. If it has several of
    /// them, that is everything together. It also looks into `#[cfg_attr(..)]`, and into an own
    /// macro in the same way as [`Code::derives`].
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
        for one in self.each_attribute() {
            if one.has_name_of_attribute(attribute) {
                found.extend(one.args_of_attribute());
            } else {
                let settings = one.settings_of_cfg_attr(attribute);
                found.extend(settings.flat_map(Code::args_of_attribute));
            }
        }
        found
    }

    /// Every attribute, without the `unsafe(..)` around it as in `#[unsafe(no_mangle)]`.
    fn each_attribute(self) -> Vec<Code<'a>> {
        let all = self.with_made_from().flat_map(Code::attributes);
        let inside = all.flat_map(|one| match one.written_name() {
            "unsafe" => one.args(),
            _ => vec![one],
        });
        inside.collect()
    }

    /// This code, and what an own macro turns it into if it is a type in the call.
    fn with_made_from(self) -> impl Iterator<Item = Code<'a>> {
        let made = self.project().made_from(self.place).iter();
        std::iter::once(self).chain(made.map(move |&place| Code { place, ..self }))
    }

    fn has_name_of_attribute(self, attribute: &str) -> bool {
        // What is in an `unsafe(..)` has no full name.
        self.is_named(attribute) || self.is_in_unsafe() && self.is_setting(attribute)
    }

    /// Whether this is the `doc = ".."` or `serde(..)` inside of another attribute.
    fn is_setting(self, name: &str) -> bool {
        match self.kind() {
            Kind::Named { .. } => self.name() == name,
            _ => self.written_name() == name,
        }
    }

    /// What is in the brackets of an attribute, or after its `=`.
    fn args_of_attribute(self) -> Vec<Code<'a>> {
        match *self.kind() {
            Kind::Named { value, .. } => vec![self.at(value)],
            _ => self.args(),
        }
    }

    fn is_in_unsafe(self) -> bool {
        let is_unsafe = |around: Code| around.written_name() == "unsafe";
        self.parent().is_some_and(is_unsafe)
    }

    /// The `serde(..)` in `#[cfg_attr(test, serde(..))]`.
    fn settings_of_cfg_attr(self, attribute: &str) -> impl Iterator<Item = Code<'a>> {
        let args = match self.name() == "cfg_attr" {
            true => self.args(),
            false => Vec::new(),
        };
        // The first one is the condition.
        let inner = args.into_iter().skip(1);
        inner.filter(move |inner| inner.is_setting(attribute))
    }

    /// Whether this has an attribute such as `#[deprecated]` or `#[deprecated(note = "..")]`. It also
    /// looks into `#[cfg_attr(..)]`, so some builds may not have it.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx};
    ///
    /// /// Everything old that others can still use.
    /// fn old<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let mut all = cx.functions();
    ///     all.retain(|function| function.is_exported() && function.has_attribute("deprecated"));
    ///     all
    /// }
    /// ```
    pub fn has_attribute(self, attribute: &str) -> bool {
        let is_it = |one: &Code| {
            one.has_name_of_attribute(attribute)
                || one.settings_of_cfg_attr(attribute).next().is_some()
        };
        self.each_attribute().iter().any(is_it)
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
            // At the end of a line, docs are still about what comes next.
            let is_about_this =
                || is_docs(tree.text(comment), ["///", "/**"]) || self.is_first_in_line(comment);
            if !is_close || !is_about_this() {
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

/// The comments between two places.
fn comments_in(tree: &Tree, start: u32, end: u32) -> &[Span] {
    let all = tree.comments();
    let first = all.partition_point(|comment| comment.start < start);
    let count = all[first..].partition_point(|comment| comment.start < end);
    &all[first..first + count]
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
