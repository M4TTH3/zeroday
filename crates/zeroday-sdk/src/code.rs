use std::cmp::Reverse;
use std::hash::{Hash, Hasher};
use std::ops::Range;

use zeroday_ast::{
    CallFact, Certainty, File, FormatPart, Kind, Literal, NodeId, Place, Project, Span, Targets,
    Type,
};

use crate::{RuleRun, Sources, secrets};

/// A piece of code, such as a call or a function. Two are equal if they are the
/// same place in the same file.
#[derive(Clone, Copy)]
pub struct Code<'a> {
    pub(crate) run: &'a RuleRun<'a>,
    pub(crate) place: Place,
}

impl<'a> Code<'a> {
    pub(crate) fn new(run: &'a RuleRun<'a>, place: Place) -> Self {
        Code { run, place }
    }

    pub(crate) fn sources(self) -> &'a Sources<'a> {
        self.run.sources
    }

    pub(crate) fn project(self) -> &'a Project {
        self.run.sources.project()
    }

    pub(crate) fn source(self) -> &'a File {
        self.project().file(self.place.file)
    }

    /// The bytes in the file it takes up.
    pub(crate) fn range(self) -> Range<usize> {
        let Span { start, end } = self.span();
        start as usize..end as usize
    }

    /// Where the secrets in its file are.
    pub(crate) fn secrets(self) -> &'a [Range<usize>] {
        self.sources().secrets(self.place.file)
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
    ///
    /// The input `mut id: u64` of a function is called `id`. One that takes its value apart, such
    /// as `Json(user): Json<User>`, has no name.
    ///
    /// ```
    /// use zeroday_sdk::Code;
    ///
    /// /// The input of a function with this name.
    /// fn input<'a>(function: Code<'a>, name: &str) -> Option<Code<'a>> {
    ///     function.params().into_iter().find(|input| input.name() == name)
    /// }
    /// ```
    pub fn name(self) -> &'a str {
        let tree = &self.source().tree;
        let node = match *self.kind() {
            Kind::Param { pattern, .. } => pattern,
            _ => tree.name_node(self.place.node),
        };
        tree.kind(node).name().map_or("", |name| self.text_of(name))
    }

    /// What a macro such as `info!` is called in its library, also after
    /// `use log::info as say`. `None` for a macro of the project itself, because that can do
    /// anything, and for code that is no macro.
    pub fn library_macro(self) -> Option<&'a str> {
        let Kind::Macro { path, .. } = *self.kind() else {
            return None;
        };
        zeroday_ast::macro_name(self.project(), self.source(), path)
    }

    /// Whether this is a macro of a library that only looks at its inputs, as `info!` does.
    pub(crate) fn only_looks(self) -> bool {
        let project = self.project();
        let name = self.library_macro();
        name.is_some_and(|name| project.libraries().of_macro(name).is(CallFact::OnlyLooks))
            // No code in a library file can change a value.
            || project.your_meaning(self.place).is_some()
    }

    /// The full names this may have, such as `sqlx::query` for a call, or
    /// `my_app::db::save` for a function of your own.
    ///
    /// There can be several after an import such as `use sqlx::*`. Empty for a
    /// variable, and for `x.method()` if the type of `x` is not known. A field has the name
    /// `my_app::User::email`, as in `user.email`, `User { email: text }` and the definition.
    /// The first one of `struct Token(String)` is `my_app::Token::0`, and one in a variant has a
    /// name such as `my_app::Failed::Text::reason`.
    ///
    /// A `$name` in an own `macro_rules` has all names that the calls of the macro give it.
    /// [`Code::macro_versions`] has them one by one.
    ///
    /// Your own names start with the package, or with `my_app` in a test. If two packages are called
    /// `a`, one of them has its folder in front, as in `y/a/a::save`. All questions about a name
    /// take these names too. Do not compare them with a text such as `crate::db::save`.
    /// [`Code::is_named`] knows both.
    pub fn full_names(self) -> Vec<String> {
        self.project().full_names(self.place)
    }

    /// The functions of this project that a call goes to. Empty if we do not
    /// know, or if it is in a library. A function that is only named, as in
    /// `list.map(f)`, counts as called. An operator such as `a + b` goes to the `add` of your own
    /// `impl Add`, and `x.into()` and `x?` go to a `from`. [`Walk`](crate::Walk) has a list of
    /// these.
    ///
    /// If no type of the project has the trait, it is the method in the trait. That one can have no
    /// [`Code::body`], and then [`Code::exits_without`] is empty, which does not say that it is fine.
    ///
    /// [`Code::sure_callers`] is the other way around, and
    /// [`Code::possible_targets`] also has those that are not sure.
    pub fn sure_targets(self) -> Vec<Code<'a>> {
        // It has the name of a function, but it calls nothing by itself.
        if let Kind::Function { .. } = self.kind() {
            return Vec::new();
        }
        let project = self.project();
        let places = project
            .calls()
            .sure_targets(project, self.place)
            .into_iter();
        let mut found: Vec<Code> = places.map(|place| Code { place, ..self }).collect();
        // If no type of the project has the trait, only the method in there is left.
        if found.is_empty()
            && let Some(targets) = self.all_targets().filter(Targets::is_sure)
        {
            let places = targets.functions.into_iter();
            found = places.map(|place| Code { place, ..self }).collect();
        }
        found
    }

    /// Every function of the project that a call can go to. Use it if a rule must not miss
    /// one. For a call that surely goes somewhere, this is the same as [`Code::sure_targets`].
    ///
    /// For `store.save()` with a `store: &dyn Store`, `impl Store` or `S: Store`, that is the
    /// `save` of each type with this trait. If nobody wrote down what `store` is, it is every
    /// `save` that can be used there. [`Code::goes_to`] says which of these it is. If the project
    /// has no `save` with a body, it is the one in the trait.
    ///
    /// ```
    /// use zeroday_sdk::Code;
    ///
    /// /// Whether a call can go to an `async fn` of the project.
    /// fn can_wait(call: Code) -> bool {
    ///     call.possible_targets().iter().any(|function| function.is_async())
    /// }
    /// ```
    ///
    /// If more than 16 methods have the same name, it is empty for a call where the type is not
    /// clear, and `problems` in the manifest says so.
    pub fn possible_targets(self) -> Vec<Code<'a>> {
        let targets = self.all_targets().map_or(Vec::new(), |all| all.functions);
        let places = targets.into_iter();
        places.map(|place| Code { place, ..self }).collect()
    }

    /// Whether a call can go to this function of the project, and how sure that is. `None` if
    /// it goes somewhere else. Also `None` for an `x.save()` where nobody wrote down what `x` is
    /// if more than 16 types have a `save`, and then `problems` in the manifest says so.
    ///
    /// The function can also be one without a body, such as the `save` in `trait Store`. Every call
    /// through the trait surely goes there, also if [`Code::possible_targets`] only has the `save`
    /// of each type. A `file.save()` with a `file: File` goes to the one of `File`, and
    /// [`Code::in_trait`] leads from there to the trait.
    ///
    /// ```
    /// use zeroday_sdk::{Certainty, Code};
    ///
    /// /// Whether the types say that a call can go there. An `x.save()` is not enough if
    /// /// nobody wrote down what `x` is.
    /// fn is_clear(call: Code, function: Code) -> bool {
    ///     call.goes_to(function).is_some_and(|how| how > Certainty::SameName)
    /// }
    /// ```
    pub fn goes_to(self, function: Code<'a>) -> Option<Certainty> {
        if function.body().is_none()
            && let Some((declared, certainty)) = self.declarations()
        {
            return declared.contains(&function.place).then_some(certainty);
        }
        let targets = self.all_targets()?;
        targets
            .functions
            .contains(&function.place)
            .then_some(targets.certainty)
    }

    /// Every function of the project with a body that a call can go to. The one in a trait has
    /// none, if each type has its own. Those in tests only count for calls in tests. `None` if we
    /// do not know them all, or can only go by the name of a method.
    pub(crate) fn possible_bodies(self) -> Option<Vec<Code<'a>>> {
        let targets = self.all_targets()?;
        let functions = targets.functions.into_iter();
        let mut functions: Vec<Code> = functions.map(|place| Code { place, ..self }).collect();
        functions.retain(|function| function.body().is_some());
        let is_guess = targets.certainty == Certainty::SameName && !functions.is_empty();
        if targets.is_cut || is_guess {
            return None;
        }
        let is_in_test = self.is_test();
        functions.retain(|function| is_in_test || !function.is_test());
        Some(functions)
    }

    /// Each input of a function or closure, with what this call gives for it. It counts `self`,
    /// so for `x.save(1)` the first one is `self` with `x`. Empty if they do not fit, or if the
    /// function is only passed on, as in `list.map(save)`.
    ///
    /// It is also empty if nobody wrote down what the function gets, as for the `from` in `x?`
    /// and the `fmt` in `x.to_string()` and `format!("{x}")`. For `x.into()` it has the `x`.
    ///
    /// ```
    /// use zeroday_sdk::Code;
    ///
    /// /// What the calls of a function give for its input `name`.
    /// fn given_for<'a>(calls: &[Code<'a>], function: Code<'a>, name: &str) -> Vec<Code<'a>> {
    ///     let pairs = calls.iter().flat_map(|call| call.args_for(function));
    ///     let mut found: Vec<(Code, Code)> = pairs.collect();
    ///     found.retain(|(input, _)| input.name() == name);
    ///     found.into_iter().map(|(_, given)| given).collect()
    /// }
    /// ```
    pub fn args_for(self, function: Code<'a>) -> Vec<(Code<'a>, Code<'a>)> {
        let project = self.project();
        let pairs = project.inputs_of_call(self.place, function.place);
        let pairs = pairs.into_iter();
        pairs
            .map(|(input, given)| (function.at(input), self.at(given)))
            .collect()
    }

    pub(crate) fn all_targets(self) -> Option<Targets> {
        let project = self.project();
        if let Kind::Function { .. } = self.kind() {
            return None;
        }
        let mut targets = project.calls().targets_of_call(project, self.place);
        if targets.is_cut {
            self.run.note_missed(&[self.name().to_owned()]);
        } else if targets.functions.is_empty()
            && let Some((declared, certainty)) = self.declarations()
        {
            targets.functions = declared;
            targets.certainty = certainty;
        }
        Some(targets)
    }

    /// The functions in a trait, and others without a body, that a call names. `None` if this is
    /// no call, or if it names none.
    pub(crate) fn declarations(self) -> Option<(Vec<Place>, Certainty)> {
        let is_call = matches!(
            self.kind(),
            Kind::Call { .. } | Kind::MethodCall { .. } | Kind::Path { .. }
        );
        let project = self.project();
        let all = || project.calls().declarations(project, self.place);
        is_call.then(all).filter(|(found, _)| !found.is_empty())
    }

    /// The same method in the trait, for one in an `impl` of a trait of yours. That is often the
    /// one with the docs and the attributes. It works for a constant in there too.
    /// `None` if the trait is from a library, and for anything that is in no such `impl`.
    ///
    /// ```
    /// use zeroday_sdk::Code;
    ///
    /// /// Whether somebody wrote down what a method is for, there or in the trait.
    /// fn has_docs(method: Code) -> bool {
    ///     let all = [Some(method), method.in_trait()];
    ///     all.into_iter().flatten().any(|method| !method.docs().is_empty())
    /// }
    /// ```
    ///
    /// The other way around, [`ProjectCx::impls_of`](crate::ProjectCx::impls_of) gives each `impl`
    /// of a trait.
    pub fn in_trait(self) -> Option<Code<'a>> {
        let place = self.project().in_trait(self.place)?;
        Some(Code { place, ..self })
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
        self.run.check_own_name("is_in", module);
        self.project().is_in(self.place, module)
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

    /// The type of the `impl` around it, which is `Self` there. For an `impl` itself, that is
    /// the type it is for, such as `Mail` for `impl Job for Mail` and `impl Mail`.
    ///
    /// It is the name in the `impl`, and [`Code::definitions`] of that is the `struct`. For a method
    /// in an own macro, that is the `impl` around the calls of the macro. `None` if they are for
    /// different types. [`Code::macro_versions`] has each of them.
    pub fn self_type(self) -> Option<Code<'a>> {
        if let Some(target) = self.target_of_impl() {
            return Some(target);
        }
        let mut around = std::iter::once(self).chain(self.around());
        let versions = around.find_map(|code| {
            let versions = self.project().macro_versions(code.place);
            (!versions.is_empty()).then_some(versions)
        })?;
        let calls = versions.iter().map(|version| Code {
            place: version.call(),
            ..self
        });
        let types: Vec<Code> = calls.map(Code::target_of_impl).collect::<Option<_>>()?;
        let first = *types.first()?;
        let is_same = |ty: &Code| ty.full_names() == first.full_names();
        types.iter().all(is_same).then_some(first)
    }

    /// The type in the closest `impl` around it, or in the `impl` that it is.
    fn target_of_impl(self) -> Option<Code<'a>> {
        let mut blocks = std::iter::once(self).chain(self.around());
        blocks.find_map(|block| match block.kind() {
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

    /// The arguments of a call, macro or attribute. Empty for anything else, such as the name in
    /// `list.map(save)`, which [`ProjectCx::calls`](crate::ProjectCx::calls) finds too. So use
    /// [`Code::arg`] for one of them.
    pub fn args(self) -> Vec<Code<'a>> {
        match self.kind() {
            Kind::Call { args, .. }
            | Kind::MethodCall { args, .. }
            | Kind::Macro { args, .. }
            | Kind::Attribute { args, .. } => args.iter().map(|&arg| self.at(arg)).collect(),
            _ => Vec::new(),
        }
    }

    /// One of [`Code::args`], counted from 0. `None` if it has not that many.
    pub fn arg(self, number: usize) -> Option<Code<'a>> {
        self.args().get(number).copied()
    }

    /// Whether the name in the code is for something in this module or library, such as
    /// `crate::web`. For `crate::web::Json` that is so even if `web` only passes on
    /// `axum::Json`, and [`FileCx::uses_of`](crate::FileCx::uses_of) also finds the
    /// use of `axum`.
    ///
    /// For a call or macro, this is about what it calls. It does not know in which module the
    /// method of an `x.save()` is. After `use std::fs::*`, a `read` could still be from somewhere
    /// else, so this says no, but [`Code::is_named`] says yes to `std::fs::read`.
    ///
    /// ```
    /// use zeroday_sdk::{Code, Kind, ProjectCx};
    ///
    /// /// Every call into `std::fs`, with or without an import.
    /// fn file_calls<'a>(cx: &ProjectCx<'a>) -> Vec<Code<'a>> {
    ///     let is_call = |code: Code| matches!(code.kind(), Kind::Call { .. });
    ///     cx.find(|code| is_call(code) && code.is_from("std::fs"))
    /// }
    /// ```
    ///
    /// For the module that the code itself is in, use [`Code::is_in`].
    pub fn is_from(self, module: &str) -> bool {
        self.run.check_own_name("is_from", module);
        self.project().is_written_in(self.place, module)
    }

    /// Whether other packages can use this definition, or this method, field or variant of one.
    /// [`Code::is_public`] only says that there is a `pub`.
    ///
    /// It knows private modules, `pub use`, `type`, and traits, which others also need for their
    /// methods. If a function that others can use gives them a value, they can use the methods
    /// of its type too, wherever that is. Never so for a program, but for `#[no_mangle]`.
    ///
    /// ```
    /// use zeroday_sdk::{Code, ProjectCx};
    ///
    /// /// What others can use, but nobody explained.
    /// fn without_docs<'a>(cx: &ProjectCx<'a>) -> Vec<Code<'a>> {
    ///     let mut all = cx.functions();
    ///     all.retain(|function| function.is_exported() && function.docs().is_empty());
    ///     all
    /// }
    /// ```
    pub fn is_exported(self) -> bool {
        self.project().is_exported(self.place)
    }

    /// The attributes above a definition, such as `#[derive(Debug)]`. Also those that are inside
    /// of it, such as the `#![cfg(unix)]` at the top of a file, module or function.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx};
    ///
    /// /// The files that start with `#![no_std]`.
    /// fn files_without_std<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let is_it = |attribute: &Code| attribute.name() == "no_std";
    ///     cx.find(|code| code.parent().is_none() && code.attributes().iter().any(is_it))
    /// }
    /// ```
    pub fn attributes(self) -> Vec<Code<'a>> {
        let is_attribute = |code: &Code| matches!(code.kind(), Kind::Attribute { .. });
        let extra = self.source().tree.extra(self.place.node).iter();
        let above = extra.map(|&id| self.at(id)).filter(is_attribute);
        // They come before everything else in there.
        let inside = self.items_inside().iter().map(|&id| self.at(id));
        let inside = inside.take_while(is_attribute);
        // One without anything below it is also there, but says nothing about what is around it.
        above
            .chain(inside.filter(|one| one.text().starts_with("#!")))
            .collect()
    }

    /// What is in the brackets of a definition or block. For the body of a function, the
    /// function has it.
    fn items_inside(self) -> &'a [NodeId] {
        let tree = &self.source().tree;
        match self.kind() {
            Kind::File { items }
            | Kind::Module {
                items: Some(items), ..
            }
            | Kind::Impl { items, .. }
            | Kind::Interface { items, .. }
            | Kind::Other {
                name: "extern",
                children: items,
            } => items,
            Kind::Block { body, .. } if !self.is_body_of_function() => body,
            Kind::Function {
                body: Some(body), ..
            }
            | Kind::Closure { body, .. } => match tree.kind(*body) {
                Kind::Block { body, .. } => body,
                _ => &[],
            },
            _ => &[],
        }
    }

    fn is_body_of_function(self) -> bool {
        self.parent().is_some_and(|parent| match parent.kind() {
            Kind::Function { body, .. } => *body == Some(self.place.node),
            Kind::Closure { body, .. } => *body == self.place.node,
            _ => false,
        })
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
    /// [`Code::range_includes_end`] says whether it is `a..=b`.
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

    /// Whether the end of a range is a part of it, as in `a..=b` and `..=b`. No for `a..b`, and
    /// for code that is not a range.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx, Kind};
    ///
    /// /// Every `for i in 0..=list.len()`, where the last `list[i]` is one too many.
    /// fn one_too_many<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let ends_at_length = |range: Code| {
    ///         let end = range.range_ends().and_then(|(_, end)| end);
    ///         range.range_includes_end() && end.is_some_and(|end| end.name() == "len")
    ///     };
    ///     let mut loops = cx.find(|code| matches!(code.kind(), Kind::For { .. }));
    ///     loops.retain(|code| matches!(*code.kind(), Kind::For { over, .. } if ends_at_length(code.at(over))));
    ///     loops
    /// }
    /// ```
    pub fn range_includes_end(self) -> bool {
        let Some((start, Some(end))) = self.range_ends() else {
            return false;
        };
        let start = start.map_or(self.span().start, |start| start.span().end);
        let sign = self.text_of(Span {
            start,
            end: end.span().start,
        });
        sign.contains("..=") || sign.contains("...")
    }

    /// The type of a value, variable or field, such as `Option<my_app::User>`. `None` if we
    /// cannot tell, because only the compiler knows the type of something like `db.first()`.
    /// [`Type`] says what the names look like.
    ///
    /// It is also `None` if the value stands for another one that we do not know. For
    /// `Arc::new(make())` the methods can be those of anything, so if you want to know what
    /// `x.len()` does, the answer is that nobody knows. Use [`Code::outer_type_of`] if the
    /// `Arc` is enough.
    ///
    /// ```
    /// use zeroday_sdk::Code;
    ///
    /// /// Whether something is surely no list, so that its `resize` does something else.
    /// fn is_no_list(value: Code) -> bool {
    ///     value.type_of().is_some() && !value.has_type("Vec")
    /// }
    /// ```
    pub fn type_of(self) -> Option<Type> {
        self.project().type_of(self.place)
    }

    /// Like [`Code::type_of`], but it also gives the type of something that stands for a value
    /// we do not know, such as the `Arc` for `Arc::new(make())`. Use it if you ask what the
    /// value itself is, and not what it can do.
    ///
    /// ```
    /// use zeroday_sdk::Code;
    ///
    /// /// What to call a value in a message.
    /// fn described(value: Code) -> String {
    ///     let ty = value.outer_type_of();
    ///     ty.map_or("a value".to_owned(), |ty| format!("a value of the type `{}`", ty.name))
    /// }
    /// ```
    pub fn outer_type_of(self) -> Option<Type> {
        self.project().outer_type_of(self.place)
    }

    /// Whether a value has a type, or points to one, as an `Arc<Db>` does to a `Db`. Names
    /// work like in [`Code::is_named`]. It is `false` if we cannot tell the type.
    ///
    /// An `Option<Db>` is no `Db`, so that is `false` too. See [`Code::has_type_inside`]. A
    /// call of `async fn open() -> Db` has the type `Db`, with and without an `.await`.
    pub fn has_type(self, wanted: &str) -> bool {
        self.run.check_own_name("has_type", wanted);
        let project = self.project();
        self.outer_type_of().is_some_and(|ty| {
            let given = ty.awaited().into_iter().flat_map(Type::with_target);
            let mut all = ty.with_target().chain(given);
            all.any(|ty| ty.names().any(|name| project.name_ends_with(name, wanted)))
        })
    }

    /// Whether a value is only a reference, such as `&Db` or `&mut Db`. What only has a
    /// reference to a value does not end it. `None` if we cannot tell.
    ///
    /// ```
    /// use zeroday_sdk::Code;
    ///
    /// /// Whether a function gets a transaction and ends it, as `fn commit(tx: Transaction)`.
    /// fn ends_a_transaction(function: Code) -> bool {
    ///     let mut inputs = function.params().into_iter();
    ///     inputs.any(|input| input.has_type("Transaction") && input.is_borrowed() == Some(false))
    /// }
    /// ```
    pub fn is_borrowed(self) -> Option<bool> {
        if let Some(ty) = self.outer_type_of() {
            return ty.is_borrowed();
        }
        // After `use a::*` we may not know which type it is, but we still see the `&`.
        let ty = match self.kind() {
            Kind::Param { ty: Some(ty), .. }
            | Kind::Let { ty: Some(ty), .. }
            | Kind::Global { ty: Some(ty), .. }
            | Kind::FieldDef { ty, .. } => *ty,
            Kind::NamedType { .. } => self.place.node,
            Kind::Borrow { .. } => return Some(true),
            _ => return None,
        };
        self.source().tree.is_behind_reference(ty).then_some(true)
    }

    /// Like [`Code::has_type`], but the type can also be a part of the written one, as in
    /// `Option<&Db>`, `Vec<Db>` or `(u8, Db)`. [`input_of_type`](crate::input_of_type)
    /// finds these too.
    ///
    /// It does not look at the fields of a struct. Something like `impl Fn(Db)` only counts
    /// for the input, field or `let` where it is written, and not where somebody uses that. The
    /// `$field: $ty` in a macro has the types from all calls. [`Code::macro_versions`] says which
    /// one belongs to which name.
    pub fn has_type_inside(self, wanted: &str) -> bool {
        self.run.check_own_name("has_type_inside", wanted);
        let mut parts = self.parts_of_written_type();
        parts.any(|part| part.is_named(wanted)) || self.is_type_inside(self.outer_type_of(), wanted)
    }

    /// All code in the type that somebody wrote for an input, a field or a `let`.
    pub(crate) fn parts_of_written_type(self) -> impl Iterator<Item = Code<'a>> {
        let written = match self.kind() {
            Kind::Param { ty, .. } | Kind::Let { ty, .. } | Kind::Global { ty, .. } => *ty,
            Kind::FieldDef { ty, .. } => Some(*ty),
            _ => None,
        };
        written.into_iter().flat_map(move |ty| self.at(ty).inside())
    }

    /// Whether a type is `wanted`, or has it as a part.
    pub(crate) fn is_type_inside(self, ty: Option<Type>, wanted: &str) -> bool {
        let project = self.project();
        ty.is_some_and(|ty| {
            let mut all = ty.with_parts();
            all.any(|ty| ty.names().any(|name| project.name_ends_with(name, wanted)))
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
        if self.project().is_word_in_attribute(self.place) {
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
    /// `query` and `sqlx::query` both fit `sqlx::query(...)`. A name with a `!` only fits a macro.
    ///
    /// For the method in `x.save()`, that needs the type of `x`. If nobody wrote it down, this
    /// says no to every name. [`Code::name`] and [`Code::is_call_to`] also work then.
    ///
    /// Most methods of a library are not known. Then this takes for granted that one with an
    /// input gives the same type again, so the last call in `Router::new().route(..).nest(..)` fits
    /// `axum::Router::nest`, but has no full names. [`Code::is_surely_named`] says no.
    pub fn is_named(self, wanted: &str) -> bool {
        self.run.check_own_name("is_named", wanted);
        let Some(name) = self.name_to_find(wanted) else {
            return false;
        };
        self.project().is_named(self.place, name)
    }

    /// The name without its `!`. `None` if it has one, and this is no macro.
    fn name_to_find(self, wanted: &str) -> Option<&str> {
        match wanted.strip_suffix('!') {
            Some(name) => matches!(self.kind(), Kind::Macro { .. }).then_some(name),
            None => Some(wanted),
        }
    }

    /// Like [`Code::is_named`], for a name that makes code safe. After `pub use a::check`,
    /// `crate::check` is only surely that one if nothing else can have the name.
    pub fn is_surely_named(self, wanted: &str) -> bool {
        self.run.check_own_name("is_surely_named", wanted);
        let Some(name) = self.name_to_find(wanted) else {
            return false;
        };
        self.project().is_surely_named(self.place, name)
    }

    /// Where a variable was created, which is a `Let`, `Param`, `For`, `Arm` or
    /// `LetCondition` in [`Code::kind`]. `None` if it is not a variable.
    ///
    /// With `#[cfg(unix)] let a = 1; #[cfg(windows)] let a = 2;` it is only the last one. So do not
    /// use this alone to say that code is fine.
    pub fn created_by(self) -> Option<Code<'a>> {
        let mut all = self.each_created_by().into_iter();
        all.next()
    }

    /// The same with one for each build, from the last one to the first one. Empty if it is not a
    /// variable.
    pub(crate) fn each_created_by(self) -> Vec<Code<'a>> {
        let names = &self.source().names;
        let all = names.versions_of(self.place.node);
        let all = all.map(|one| self.at(names.created_at(one)).creator());
        all.flatten().collect()
    }

    /// The `let`, input, loop or arm around the name of a new variable.
    pub(crate) fn creator(self) -> Option<Code<'a>> {
        self.around().find(|code| !code.is_part_of_pattern())
    }

    /// Whether this can be around the name of a new variable, and is not what creates it.
    pub(crate) fn is_part_of_pattern(self) -> bool {
        matches!(
            self.kind(),
            Kind::AnyOf { .. } | Kind::Binding { .. } | Kind::Named { .. } | Kind::Pattern { .. }
        )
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
