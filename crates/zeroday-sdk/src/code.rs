use std::cmp::Reverse;
use std::hash::{Hash, Hasher};
use std::ops::Range;

use zeroday_ast::{File, FormatPart, Kind, Literal, NodeId, Place, Span, Type};

use crate::{Sources, secrets};

/// A piece of code, such as a call or a function. Two are equal if they are the
/// same place in the same file.
#[derive(Clone, Copy)]
pub struct Code<'a> {
    pub(crate) sources: &'a Sources<'a>,
    pub(crate) place: Place,
}

impl<'a> Code<'a> {
    pub(crate) fn new(sources: &'a Sources<'a>, place: Place) -> Self {
        Code { sources, place }
    }

    pub(crate) fn source(self) -> &'a File {
        self.sources.project().file(self.place.file)
    }

    /// The bytes in the file it takes up.
    pub(crate) fn range(self) -> Range<usize> {
        let Span { start, end } = self.span();
        start as usize..end as usize
    }

    /// Where the secrets in its file are.
    pub(crate) fn secrets(self) -> &'a [Range<usize>] {
        self.sources.secrets(self.place.file)
    }

    /// Its text without any secrets, cut off if it is long.
    pub(crate) fn shown(self) -> String {
        shorten(self.source().tree.source(), self.range(), self.secrets())
    }

    pub(crate) fn span(self) -> Span {
        self.source().tree.node(self.place.node).span
    }

    /// The path of its file, such as `src/main.rs`.
    pub fn file(self) -> &'a str {
        &self.source().path
    }

    /// Its line, counted from 1. For a call in a long chain, this is the line
    /// with the name of the method.
    pub fn line(self) -> usize {
        let tree = &self.source().tree;
        let start = match self.kind() {
            Kind::MethodCall { method, .. } => *method,
            _ => self.span(),
        };
        tree.line(start.start)
    }

    /// How many lines it takes up.
    pub fn line_count(self) -> usize {
        let tree = &self.source().tree;
        let Span { start, end } = self.span();
        tree.line(end.saturating_sub(1).max(start)) - tree.line(start) + 1
    }

    /// The code as it was written, without the attributes above it.
    pub fn text(self) -> &'a str {
        self.source().tree.text(self.span())
    }

    /// The text of a name or sign in [`Code::kind`], such as the `op` of a
    /// `Binary`.
    pub fn text_of(self, span: Span) -> &'a str {
        self.source().tree.text(span)
    }

    /// What is between the quotes of a text such as `"a"`, `r#"a"#` or `'a'`. `None` for
    /// other code. A `\n` in it is still two letters.
    pub fn quoted(self) -> Option<&'a str> {
        if !matches!(self.kind(), Kind::Literal(Literal::Text | Literal::Char)) {
            return None;
        }
        let text = self.text();
        let quotes = ['"', '\''];
        text.get(text.find(quotes)? + 1..text.rfind(quotes)?)
    }

    /// The parts of a text that a macro such as `format!` or `info!` puts values into. Call it
    /// on the text itself. The numbers are those in [`Code::args`] of the macro.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FormatPart};
    ///
    /// /// The values that a `format!` shows with `{:?}`.
    /// fn debugged(format: Code) -> Vec<Code> {
    ///     let args = format.args();
    ///     let parts = args.first().map_or(Vec::new(), |text| text.format_parts());
    ///     let shown = parts.into_iter().filter_map(|part| match part {
    ///         FormatPart::Value { arg, style: "?" } => arg,
    ///         _ => None,
    ///     });
    ///     shown.map(|arg| args[arg]).collect()
    /// }
    /// ```
    pub fn format_parts(self) -> Vec<FormatPart<'a>> {
        let Some(Kind::Macro { args, .. }) = self.parent().map(Code::kind) else {
            return Vec::new();
        };
        let number = args.iter().position(|&arg| arg == self.place.node);
        let tree = &self.source().tree;
        number.map_or(Vec::new(), |number| tree.format_parts(args, number))
    }

    /// Its name without what comes before it, so `b` for `a.b()`, `a::b()` and
    /// `fn b()`. Empty if it has none.
    pub fn name(self) -> &'a str {
        let tree = &self.source().tree;
        let kind = tree.kind(tree.name_node(self.place.node));
        kind.name().map_or("", |name| self.text_of(name))
    }

    /// What a macro such as `info!` is called in its library, also after
    /// `use log::info as say`. `None` for a macro of the project itself, because that can do
    /// anything, and for code that is no macro.
    pub fn library_macro(self) -> Option<&'a str> {
        let Kind::Macro { path, .. } = *self.kind() else {
            return None;
        };
        zeroday_ast::macro_name(self.sources.project(), self.source(), path)
    }

    /// The full names this may have, such as `sqlx::query` for a call, or
    /// `my_app::db::save` for a function of your own.
    ///
    /// There can be several after an import such as `use sqlx::*`. Empty for a
    /// variable, and for `x.method()` if the type of `x` is not known.
    ///
    /// Your own names start with the package, or with `my_app` in a test. Do not compare
    /// them with a text such as `crate::db::save`. [`Code::is_named`] knows both.
    pub fn full_names(self) -> Vec<String> {
        self.sources.project().full_names(self.place)
    }

    /// The functions of this project that a call goes to. Empty if we do not
    /// know, or if it is in a library. A function that is only named, as in
    /// `list.map(f)`, counts as called.
    ///
    /// [`ProjectCx::callers`](crate::ProjectCx::callers) is the other way around.
    pub fn targets(self) -> Vec<Code<'a>> {
        // It has the name of a function, but it calls nothing by itself.
        if let Kind::Function { .. } = self.kind() {
            return Vec::new();
        }
        let project = self.sources.project();
        let places = project.calls().definitions(project, self.place).into_iter();
        places.map(|place| Code { place, ..self }).collect()
    }

    /// The functions of this project that a call can go to, also if there are several, such as
    /// the `save` of each type for a `T: Store`. One without a body is that of the trait
    /// itself. `None` if there are far too many, and empty if we know nothing about it.
    ///
    /// ```
    /// use zeroday_sdk::Code;
    ///
    /// /// Whether a call can end up in a function that is not `async`.
    /// fn can_block(call: Code) -> bool {
    ///     let targets = call.possible_targets().unwrap_or_default();
    ///     targets.iter().any(|function| !function.is_async())
    /// }
    /// ```
    pub fn possible_targets(self) -> Option<Vec<Code<'a>>> {
        if let Kind::Function { .. } = self.kind() {
            return Some(Vec::new());
        }
        let project = self.sources.project();
        let places = project.calls().possible(project, self.place)?.into_iter();
        Some(places.map(|place| Code { place, ..self }).collect())
    }

    /// What it is. A match on this gives numbers for the parts, which
    /// [`Code::at`] turns into code again.
    ///
    /// ```
    /// use zeroday_sdk::{Code, Kind};
    ///
    /// /// The condition of an `if`.
    /// fn condition(code: Code) -> Option<Code> {
    ///     match code.kind() {
    ///         Kind::If { condition, .. } => Some(code.at(*condition)),
    ///         _ => None,
    ///     }
    /// }
    /// ```
    pub fn kind(self) -> &'a Kind {
        self.source().tree.kind(self.place.node)
    }

    /// The code with this number, which comes from [`Code::kind`].
    pub fn at(self, node: NodeId) -> Code<'a> {
        let place = Place { node, ..self.place };
        Code { place, ..self }
    }

    /// Whether it is in this module, such as `crate::db`, or in one inside it.
    pub fn is_in(self, module: &str) -> bool {
        self.sources.project().is_in(self.place, module)
    }

    /// The code directly around it.
    pub fn parent(self) -> Option<Code<'a>> {
        let parent = self.source().tree.node(self.place.node).parent?;
        Some(self.at(parent))
    }

    /// Whether it comes before some other code in the text of the same function. What is
    /// inside of something comes first, so `check` is before `save` in `check(x)?; save(x)`
    /// and in `save(check(x))`. `false` if they are not in the same function.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx};
    ///
    /// /// Every `save` without a `check` before it.
    /// fn unchecked<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let checks = cx.calls("crate::check");
    ///     let mut saves = cx.calls("crate::save");
    ///     saves.retain(|&save| !checks.iter().any(|check| check.is_written_before(save)));
    ///     saves
    /// }
    /// ```
    ///
    /// For what is between `a` and `b`, look for code with `a.is_written_before(code)` and
    /// `code.is_written_before(b)`.
    ///
    /// **This is about the text, and not about what runs.** To be sure, also look at
    /// [`Code::around`]:
    ///
    /// - In `if a { check(x) } save(x)`, the check does not always run. In
    ///   `if a { check(x) } else { save(x) }`, only one of them does.
    /// - A closure or an `async` block can run later or never, as in
    ///   `let f = || check(x); save(x)`.
    /// - In `loop { save(x); check(x) }`, the check also runs before the next `save`. This
    ///   still says `false`.
    pub fn is_written_before(self, other: Code<'a>) -> bool {
        let function = self.function();
        let end = |code: Code| (code.span().end, Reverse(code.span().start));
        function.is_some() && function == other.function() && end(self) < end(other)
    }

    /// The function it is in. Closures do not count.
    pub fn function(self) -> Option<Code<'a>> {
        self.around()
            .find(|code| matches!(code.kind(), Kind::Function { .. }))
    }

    /// The type of the `impl` around it, which is `Self` there.
    pub fn self_type(self) -> Option<Code<'a>> {
        self.around().find_map(|around| match around.kind() {
            Kind::Impl { target, .. } => Some(self.at(*target)),
            _ => None,
        })
    }

    /// Everything around it, from the inside out.
    pub fn around(self) -> impl Iterator<Item = Code<'a>> {
        let tree = &self.source().tree;
        tree.around(self.place.node).map(move |id| self.at(id))
    }

    /// This code and everything in it, from top to bottom.
    pub fn inside(self) -> impl Iterator<Item = Code<'a>> {
        let tree = &self.source().tree;
        tree.inside(self.place.node).map(move |id| self.at(id))
    }

    /// The arguments of a call, macro or attribute. Empty for anything else.
    pub fn args(self) -> Vec<Code<'a>> {
        match self.kind() {
            Kind::Call { args, .. }
            | Kind::MethodCall { args, .. }
            | Kind::Macro { args, .. }
            | Kind::Attribute { args, .. } => args.iter().map(|&arg| self.at(arg)).collect(),
            _ => Vec::new(),
        }
    }

    /// Whether the name in the code is for something in this module, such as
    /// `crate::web`. For `crate::web::Json` that is so even if `web` only passes on
    /// `axum::Json`, and [`FileCx::uses_of`](crate::FileCx::uses_of) also finds the
    /// use of `axum`.
    pub fn is_written_in(self, module: &str) -> bool {
        self.sources.project().is_written_in(self.place, module)
    }

    /// The attributes above a definition, such as `#[derive(Debug)]`.
    pub fn attributes(self) -> Vec<Code<'a>> {
        let extra = self.source().tree.extra(self.place.node).iter();
        let is_attribute = |code: &Code| matches!(code.kind(), Kind::Attribute { .. });
        extra.map(|&id| self.at(id)).filter(is_attribute).collect()
    }

    /// Whether a definition is `pub`. No for `pub(crate)`.
    pub fn is_public(self) -> bool {
        self.source().tree.marks(self.place.node).public
    }

    /// Whether a function or closure is `async`.
    pub fn is_async(self) -> bool {
        self.source().tree.marks(self.place.node).asynchronous
    }

    /// Whether a function, trait, `impl` or `extern` block is `unsafe`. A plain
    /// `unsafe` block is `Other` in [`Code::kind`].
    pub fn is_unsafe(self) -> bool {
        self.source().tree.marks(self.place.node).not_safe
    }

    /// The `a` in `a.b()`.
    pub fn receiver(self) -> Option<Code<'a>> {
        match self.kind() {
            Kind::MethodCall { receiver, .. } => Some(self.at(*receiver)),
            _ => None,
        }
    }

    /// The `a` and the `b` in `a..b`, also in a pattern. One that nobody wrote is `None`, so
    /// `..200` has only an end. Gives `None` for code that is not a range.
    pub fn range_ends(self) -> Option<(Option<Code<'a>>, Option<Code<'a>>)> {
        let Kind::Other { name, children } = self.kind() else {
            return None;
        };
        if !matches!(*name, "range" | "range_pattern") {
            return None;
        }
        let ends: Vec<Code> = children.iter().map(|&end| self.at(end)).collect();
        Some(match ends[..] {
            [start, end] => (Some(start), Some(end)),
            [end] if self.text().starts_with("..") => (None, Some(end)),
            [start] => (Some(start), None),
            _ => (None, None),
        })
    }

    /// The type of a value, variable or field. `None` if nobody wrote it down,
    /// because only the compiler knows the type of something like `db.first()`.
    pub fn type_of(self) -> Option<Type> {
        self.sources.project().outer_type_of(self.place)
    }

    /// Whether a value has a type, or points to one, as an `Arc<Db>` does to a `Db`. Names
    /// work like in [`Code::is_named`]. It is `false` if nobody wrote the type down.
    ///
    /// An `Option<Db>` is no `Db`, so that is `false` too. See [`Code::has_type_inside`].
    pub fn has_type(self, wanted: &str) -> bool {
        let project = self.sources.project();
        self.type_of().is_some_and(|ty| {
            let mut all = ty.with_target();
            all.any(|ty| project.name_ends_with(&ty.name, wanted))
        })
    }

    /// Like [`Code::has_type`], but the type can also be a part of the written one, as in
    /// `Option<&Db>`, `Vec<Db>` or `(u8, Db)`. [`input_of_type`](crate::input_of_type)
    /// finds these too.
    ///
    /// It does not look at the fields of a struct. Something like `[Db]` or
    /// `impl Into<Db>` only counts for the input, field or `let` where it is written, and
    /// not where somebody uses that.
    pub fn has_type_inside(self, wanted: &str) -> bool {
        let written = match self.kind() {
            Kind::Param { ty, .. } | Kind::Let { ty, .. } | Kind::Global { ty, .. } => *ty,
            Kind::FieldDef { ty, .. } => Some(*ty),
            _ => None,
        };
        let mut parts = written.into_iter().flat_map(|ty| self.at(ty).inside());
        if parts.any(|part| part.is_named(wanted)) {
            return true;
        }
        let project = self.sources.project();
        self.type_of().is_some_and(|ty| {
            let mut all = ty.with_parts();
            all.any(|ty| project.name_ends_with(&ty.name, wanted))
        })
    }

    /// Whether it is test code. That includes the folders `tests`, `benches` and
    /// `examples`.
    pub fn is_test(self) -> bool {
        self.source().is_test(self.place.node)
    }

    /// The tree as one line of text, such as `Field name(Path p)` for `p.name`.
    /// Print this in a test to see what a rule has to look for.
    pub fn outline(self) -> String {
        self.source().tree.outline(self.place.node)
    }

    /// Whether this name is used as a value, and not to call or build something.
    pub(crate) fn is_passed_on(self) -> bool {
        if self.sources.project().is_word_in_attribute(self.place) {
            return false;
        }
        let is_this = |node: NodeId| node == self.place.node;
        self.parent().is_some_and(|parent| match parent.kind() {
            Kind::Call { callee: name, .. }
            | Kind::Macro { path: name, .. }
            | Kind::Attribute { path: name, .. }
            | Kind::Pattern {
                path: Some(name), ..
            } => !is_this(*name),
            _ => true,
        })
    }

    /// Whether one of its [full names](Code::full_names) ends with `wanted`, so
    /// `query` and `sqlx::query` both fit `sqlx::query(...)`.
    pub fn is_named(self, wanted: &str) -> bool {
        self.sources.project().is_named(self.place, wanted)
    }

    /// Like [`Code::is_named`], for a name that makes code safe. After `pub use a::check`,
    /// `crate::check` is only surely that one if nothing else can have the name.
    pub fn is_surely_named(self, wanted: &str) -> bool {
        self.sources.project().is_surely_named(self.place, wanted)
    }

    /// Where a variable was created, which is a `Let`, `Param`, `For`, `Arm` or
    /// `LetCondition` in [`Code::kind`]. `None` if it is not a variable.
    pub fn created_by(self) -> Option<Code<'a>> {
        let names = &self.source().names;
        let binding = names.created_at(names.variable(self.place.node)?);
        let mut around = self.at(binding).around();
        around.find(|code| !matches!(code.kind(), Kind::Pattern { .. } | Kind::Named { .. }))
    }
}

impl PartialEq for Code<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.place == other.place
    }
}

impl Eq for Code<'_> {}

impl Hash for Code<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.place.hash(state);
    }
}

impl std::fmt::Debug for Code<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{} {}", self.file(), self.line(), self.text())
    }
}

/// The text of `part` without any secrets. Long text is cut off.
pub(crate) fn shorten(text: &str, part: Range<usize>, secrets: &[Range<usize>]) -> String {
    const MAX_LENGTH: usize = 200;

    let end = text[part.clone()].char_indices().nth(MAX_LENGTH);
    match end {
        Some((end, _)) => secrets::hide(text, part.start..part.start + end, secrets) + "...",
        None => secrets::hide(text, part, secrets),
    }
}
