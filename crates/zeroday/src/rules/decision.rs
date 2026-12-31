use std::collections::HashSet;

use regex::Regex;
use zeroday_sdk::{Code, Exit, FileCx, Findings, Kind, Plugin, ProjectCx, Scope, check_name};

/// Something your team decided about its code, such as "no recursion".
///
/// ```
/// use zeroday::check;
/// use zeroday::rules::Decision;
///
/// let settings = Decision::new("settings-in-one-place", "read settings in src/config")
///     .no_call("std::env::var")
///     .except_in("src/config");
/// check(settings)
///     .file("src/main.rs", "fn main() { std::env::var(\"PORT\"); }")
///     .file("src/config.rs", "fn port() { std::env::var(\"PORT\"); }")
///     .finds(1);
/// ```
///
/// It can have several checks, and reports what any of them finds. Write your own
/// rule for anything that is not here, or that needs a question for the AI model.
#[must_use]
pub struct Decision {
    id: &'static str,
    message: &'static str,
    why: Option<&'static str>,
    with_tests: bool,
    scope: Scope,
    checks: Vec<Check>,
}

enum Check {
    Call(&'static str),
    Use(&'static str),
    Syntax(Syntax),
    Recursion,
    ModuleLoops(&'static str),
    Text(&'static str),
    Layers {
        modules: Vec<&'static str>,
        is_strict: bool,
    },
    MustCall(&'static str),
    /// Nobody may call the first one without the second.
    CallWithout([&'static str; 2]),
    FunctionLines(usize),
    FunctionNames(Regex),
    TypeNames(Regex),
}

/// A way of writing code that a [`Decision`] can ban.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Syntax {
    /// `async fn`, `async { }` and `async || x`
    Async,
    /// `x as u8`, which can change the number.
    Cast,
    /// `dyn Show`
    Dyn,
    /// `list[0]`, which can crash.
    Index,
    /// `loop { }`
    Loop,
    /// `macro_rules!`
    MacroRules,
    /// `static mut`
    StaticMut,
    /// `unsafe { }`, and anything else marked as `unsafe`, such as a function.
    Unsafe,
    /// `while` and `while let`
    While,
}

impl Decision {
    /// Starts a decision. `message` is what each issue says, so tell people what
    /// to do instead. `id` works like [`Plugin::id`].
    pub fn new(id: &'static str, message: &'static str) -> Self {
        Decision {
            id,
            message,
            why: None,
            with_tests: false,
            scope: Scope::default(),
            checks: Vec::new(),
        }
    }

    /// Where the reason is written down, such as a link or the path of a document.
    pub fn why(mut self, place: &'static str) -> Self {
        self.why = Some(place);
        self
    }

    /// Only checks these files. Can be used several times.
    ///
    /// `src/handlers` is that folder with everything in it, and
    /// `src/handlers.rs`. Patterns such as `crates/*/src/db` work too. Paths start
    /// at the scanned folder.
    ///
    /// # Panics
    ///
    /// If there is a mistake in the pattern, or if it is a list with commas.
    #[track_caller]
    pub fn in_files(mut self, files: &'static str) -> Self {
        self.scope.add_only(files);
        self
    }

    /// Leaves out these files. Works like [`Decision::in_files`], and wins if both
    /// match.
    ///
    /// # Panics
    ///
    /// Like [`Decision::in_files`], or if no file is left.
    #[track_caller]
    pub fn except_in(mut self, files: &'static str) -> Self {
        self.scope.add_except(files);
        self
    }

    /// Also checks test code, which is left out otherwise.
    pub fn with_tests(mut self) -> Self {
        self.with_tests = true;
        self
    }

    /// Bans a function or macro, such as `std::env::var` or `println!`, under any
    /// import name. With a `!`, only the macro.
    ///
    /// A single name such as `unwrap` also bans every method called that.
    /// `Store::load` bans `x.load()` only where somebody wrote down that `x` is a
    /// `Store`.
    ///
    /// # Panics
    ///
    /// If nothing in Rust can have this name.
    #[track_caller]
    pub fn no_call(self, name: &'static str) -> Self {
        check_name(name.strip_suffix('!').unwrap_or(name));
        self.check(Check::Call(name))
    }

    /// Bans a library such as `stripe`, or a module of your own such as
    /// `crate::db`. Your own always start with `crate::`. It also counts if it
    /// comes through another module that has a `pub use` for it.
    ///
    /// # Panics
    ///
    /// If nothing in Rust can have this name.
    #[track_caller]
    pub fn no_use(self, name: &'static str) -> Self {
        check_name(name);
        self.check(Check::Use(name))
    }

    /// Bans a way of writing code.
    pub fn no_syntax(self, syntax: Syntax) -> Self {
        self.check(Check::Syntax(syntax))
    }

    /// Bans functions that call themselves, directly or through others. Works
    /// like [`ProjectCx::call_loops`], so some can be missed.
    ///
    /// With [`Decision::in_files`], one function of the circle has to be there.
    pub fn no_recursion(self) -> Self {
        self.check(Check::Recursion)
    }

    /// Bans circular dependencies between the modules directly inside this one, such
    /// as `crate` for `crate::web` and `crate::db`. What is in them counts too, so
    /// `crate::db::users` may not use `crate::web` if `web` uses `db`. Works like
    /// [`ProjectCx::module_loops`], so test code never counts.
    ///
    /// Each circle is reported at one of its uses, and the route has the others.
    /// With [`Decision::in_files`], one of them has to be there.
    ///
    /// # Panics
    ///
    /// If nothing in Rust can have this name.
    #[track_caller]
    pub fn no_module_loops(self, parent: &'static str) -> Self {
        check_name(parent);
        self.check(Check::ModuleLoops(parent))
    }

    /// Bans text in any kind of file. `pattern` works like in
    /// [`ProjectCx::find_text`].
    ///
    /// # Panics
    ///
    /// If there is a mistake in the pattern.
    #[track_caller]
    pub fn no_text(self, pattern: &'static str) -> Self {
        regex(pattern);
        self.check(Check::Text(pattern))
    }

    /// Lists modules or crates from top to bottom, such as `crate::handlers`,
    /// `crate::services` and `crate::db`. None may use one above it. Code that is
    /// in none of them may use all.
    ///
    /// If `services` has a `pub use` for something in `db`, using it as
    /// `crate::services::User` counts as a use of `services`.
    ///
    /// With several crates, `crate::db` is the `db` of any of them. Write
    /// `shop::db` for the one in the crate `shop`.
    ///
    /// # Panics
    ///
    /// If there are fewer than two, if one is inside another, or if nothing in
    /// Rust can have such a name.
    #[track_caller]
    pub fn layers(self, modules: impl IntoIterator<Item = &'static str>) -> Self {
        let modules = layers(modules.into_iter().collect());
        self.check(Check::Layers {
            modules,
            is_strict: false,
        })
    }

    /// Like [`Decision::layers`], but each may only use the one right below it.
    ///
    /// # Panics
    ///
    /// Like [`Decision::layers`].
    #[track_caller]
    pub fn strict_layers(self, modules: impl IntoIterator<Item = &'static str>) -> Self {
        let modules = layers(modules.into_iter().collect());
        self.check(Check::Layers {
            modules,
            is_strict: true,
        })
    }

    /// Every function has to call this one on every way through it, directly or through others.
    /// A way that ends with an error does not count. That includes helpers, so use
    /// [`Decision::in_files`] to say where.
    ///
    /// Calls are found like in [`Code::always_calls`], which can miss some, and then a good
    /// function is reported. A call does not count if nobody looks at its error, as in
    /// `let _ = check();`. It does not say when the call comes. For something that has to be
    /// first, or that cleans up after something else, use [`Decision::no_call_without`].
    ///
    /// # Panics
    ///
    /// If no function can have this name.
    #[track_caller]
    pub fn must_call(self, name: &'static str) -> Self {
        check_name(name.strip_suffix('!').unwrap_or(name));
        self.check(Check::MustCall(name))
    }

    /// Bans a function or macro, unless `other` always runs before it or always after it in the
    /// same function, directly or through others.
    ///
    /// ```
    /// use zeroday::check;
    /// use zeroday::rules::Decision;
    ///
    /// let safe_names = Decision::new("safe-names", "check the name with is_safe_name first")
    ///     .no_call_without("std::fs::remove_file", "is_safe_name");
    /// check(safe_names)
    ///     .file(
    ///         "src/lib.rs",
    ///         "fn delete(name: &str) { std::fs::remove_file(name); }
    ///          fn delete_safely(name: &str) {
    ///              if is_safe_name(name) { std::fs::remove_file(name); }
    ///          }",
    ///     )
    ///     .finds(1);
    /// ```
    ///
    /// It does not look at what `other` says. But if `other` comes first and nobody looks at its
    /// error, as in `let _ = check(name);`, that is no check. After the call, it only has to run, so
    /// `let _ = clean_up(name);` is fine there. Names work like in [`Decision::no_call`] and
    /// [`Decision::must_call`].
    ///
    /// # Panics
    ///
    /// If nothing can have one of these names.
    #[track_caller]
    pub fn no_call_without(self, name: &'static str, other: &'static str) -> Self {
        check_name(name.strip_suffix('!').unwrap_or(name));
        check_name(other.strip_suffix('!').unwrap_or(other));
        self.check(Check::CallWithout([name, other]))
    }

    /// The most lines a function can have.
    pub fn max_function_lines(self, lines: usize) -> Self {
        self.check(Check::FunctionLines(lines))
    }

    /// The names of functions and methods have to match this
    /// [regular expression][1], such as `^(get|set)_`. Names that somebody else
    /// chose do not count, such as `main` or the `fmt` of `impl Display`.
    ///
    /// # Panics
    ///
    /// If there is a mistake in the pattern.
    ///
    /// [1]: https://docs.rs/regex/latest/regex/#syntax
    #[track_caller]
    pub fn function_names(self, pattern: &str) -> Self {
        self.check(Check::FunctionNames(regex(pattern)))
    }

    /// The names of structs, enums, unions and traits have to match this regular
    /// expression, such as `Handler$`.
    ///
    /// # Panics
    ///
    /// If there is a mistake in the pattern.
    #[track_caller]
    pub fn type_names(self, pattern: &str) -> Self {
        self.check(Check::TypeNames(regex(pattern)))
    }

    fn check(mut self, check: Check) -> Self {
        self.checks.push(check);
        self
    }

    /// A folder or name with a typo could hide everything, so the manifest lists
    /// those that do not exist.
    fn note_unused(&self, cx: &ProjectCx) {
        self.scope.note_unused(cx, self.with_tests);
        for check in &self.checks {
            let (setting, names) = check.names();
            // Not every project uses every library, but a layer has to be there.
            let is_layer = matches!(check, Check::Layers { .. });
            let own = names
                .iter()
                .filter(|n| is_layer || n.starts_with("crate::"));
            for name in own.filter(|name| !cx.has_name(name)) {
                cx.note_unused(setting, name);
            }
        }
    }
}

impl Plugin for Decision {
    fn id(&self) -> &'static str {
        self.id
    }

    fn why(&self) -> Option<&'static str> {
        self.why
    }

    fn covers(&self, path: &str) -> bool {
        self.scope.has(path)
    }

    fn include_tests(&self) -> bool {
        self.with_tests
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        // Two checks can find the same code.
        let mut reported = HashSet::new();
        for code in self.checks.iter().flat_map(|check| check.find(cx)) {
            if reported.insert(code) {
                out.report(code, self.message);
            }
        }
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        assert!(
            !self.checks.is_empty(),
            "this decision checks nothing. Add a check, such as no_call"
        );
        for check in &self.checks {
            match check {
                Check::Recursion => {
                    let circles = cx.call_loops_through(|f| out.covers(f.file()));
                    for circle in circles {
                        out.report(circle.first(), self.message).route(&circle);
                    }
                }
                Check::ModuleLoops(parent) => {
                    for circle in cx.module_loops(parent) {
                        let mut uses = circle.steps().iter();
                        if let Some(&usage) = uses.find(|usage| out.covers(usage.file())) {
                            out.report(usage, self.message).route(&circle);
                        }
                    }
                }
                Check::Text(pattern) => {
                    for hit in cx.find_text(&self.scope.glob(), pattern) {
                        out.report(hit, self.message);
                    }
                }
                _ => {}
            }
        }
        self.note_unused(cx);
    }
}

impl Check {
    /// The setting it comes from, and the names in it that code can have.
    fn names(&self) -> (&'static str, &[&'static str]) {
        match self {
            Check::Call(name) => ("no_call", std::slice::from_ref(name)),
            Check::Use(name) => ("no_use", std::slice::from_ref(name)),
            Check::MustCall(name) => ("must_call", std::slice::from_ref(name)),
            Check::CallWithout(names) => ("no_call_without", names),
            Check::Layers { modules, is_strict } => match is_strict {
                true => ("strict_layers", modules),
                false => ("layers", modules),
            },
            _ => ("", &[]),
        }
    }

    /// What breaks the decision in one file. Empty for checks that need the whole
    /// project.
    fn find<'a>(&self, cx: &FileCx<'a>) -> Vec<Code<'a>> {
        let functions = |is_bad: &dyn Fn(Code) -> bool| {
            let mut found = cx.functions();
            found.retain(|&function| is_bad(function));
            found
        };
        match self {
            Check::Call(name) => calls(cx, name),
            Check::Use(name) => cx.uses_of(name),
            Check::Syntax(syntax) => cx.find(|code| syntax.fits(code)),
            Check::Layers { modules, is_strict } => wrong_uses(cx, modules, *is_strict),
            Check::MustCall(name) => functions(&|f| has_body(f) && !f.always_calls(name)),
            Check::CallWithout([name, other]) => {
                let mut found = calls(cx, name);
                found.retain(|&call| !is_with(call, other));
                found
            }
            Check::FunctionLines(most) => functions(&|f| f.line_count() > *most),
            Check::FunctionNames(names) => {
                functions(&|f| !names.is_match(f.name()) && !is_name_given(f))
            }
            Check::TypeNames(names) => {
                let mut types = cx.types();
                types.retain(|ty| !names.is_match(ty.name()));
                types
            }
            Check::Recursion | Check::ModuleLoops(_) | Check::Text(_) => Vec::new(),
        }
    }
}

impl Syntax {
    fn fits(self, code: Code) -> bool {
        let kind = code.kind();
        let is_other = |wanted| matches!(kind, Kind::Other { name, .. } if *name == wanted);
        match self {
            Syntax::Async => matches!(kind, Kind::Async { .. }) || code.is_async(),
            Syntax::Cast => matches!(kind, Kind::Cast { .. }),
            Syntax::Dyn => is_other("dyn"),
            Syntax::Index => matches!(kind, Kind::Index { .. }),
            Syntax::Loop => matches!(kind, Kind::Loop { .. }),
            Syntax::MacroRules => is_other("macro_rules"),
            Syntax::StaticMut => matches!(kind, Kind::Global { mutable: true, .. }),
            Syntax::Unsafe => {
                // `#[unsafe(no_mangle)]`
                let is_attribute = |path| code.at(path).text() == "unsafe";
                is_other("unsafe")
                    || code.is_unsafe()
                    || matches!(kind, Kind::Attribute { path, .. } if is_attribute(*path))
            }
            Syntax::While => matches!(kind, Kind::While { .. }),
        }
    }
}

fn calls<'a>(cx: &FileCx<'a>, name: &str) -> Vec<Code<'a>> {
    // An own macro that passes everything on can be the right way to use it.
    let macros = |name: &str| {
        let mut found = cx.macros(name);
        found.retain(|code| code.is_named(name));
        found
    };
    if let Some(name) = name.strip_suffix('!') {
        return macros(name);
    }
    let mut found = cx.calls(name);
    if !name.contains("::") {
        let methods = cx.method_calls(name).into_iter();
        found.extend(methods.filter(|call| !call.is_named(name)));
    }
    // Somebody could have forgotten the `!`.
    found.extend(macros(name));
    found
}

/// Uses of a layer from one that is below it, or if it is strict, from any that
/// is not right above it. If a layer passes on something from another one with
/// `pub use`, only the layer that the code names counts.
fn wrong_uses<'a>(cx: &FileCx<'a>, layers: &[&str], is_strict: bool) -> Vec<Code<'a>> {
    let mut found = Vec::new();
    for (number, layer) in layers.iter().enumerate() {
        let is_wrong = |usage: &Code| {
            let mut named = layers.iter().filter(|layer| usage.is_from(layer));
            if named.next().is_some_and(|named| named != layer) {
                return false;
            }
            // `#[path]` can put one file in several layers.
            layers.iter().enumerate().any(|(user, layer)| {
                let is_bad = user > number || is_strict && user + 1 < number;
                is_bad && usage.is_in(layer)
            })
        };
        found.extend(cx.uses_of(layer).into_iter().filter(is_wrong));
    }
    found
}

#[track_caller]
fn layers(modules: Vec<&'static str>) -> Vec<&'static str> {
    assert!(modules.len() > 1, "layers need at least two modules");
    for (number, one) in modules.iter().enumerate() {
        check_name(one);
        for (other_number, other) in modules.iter().enumerate() {
            let rest = other.strip_prefix(one);
            let is_inside = rest.is_some_and(|rest| rest.is_empty() || rest.starts_with("::"));
            assert!(
                number == other_number || !is_inside,
                "the layer {other} is inside {one}, so it is not clear which one counts"
            );
        }
    }
    modules
}

/// Whether a trait, a library in another language or Rust itself decides what a
/// function is called.
fn is_name_given(function: Code) -> bool {
    let around = function.parent();
    if around.and_then(Code::interface).is_some() {
        return true;
    }
    match around.map(Code::kind) {
        Some(Kind::Other { name: "extern", .. }) => true,
        Some(Kind::File { .. }) => function.name() == "main",
        _ => false,
    }
}

/// Whether something with the name `other` always runs before a call, or always after it.
fn is_with(call: Code, other: &str) -> bool {
    // What comes first is often a check, and it is worth nothing if nobody looks at its error.
    let is_before = |code: Code| does(code, |code| code.always_calls(other), other);
    // What comes later cleans up or writes something down, as in `let _ = remove_file(path);`.
    // An error on the way to it can end the function too, as in `finish(path)?;`.
    let is_later = |code: Code| {
        let is_it = |code: Code| code.always_tries(other) || code.always_calls(other);
        does(code, is_it, other)
    };
    // A function that always ends with an error has no exit without it either.
    let is_after = || {
        let runs = call.code_after(|_| false).into_iter().any(is_later);
        runs && call.exits_without(is_later).iter().all(Exit::is_error)
    };
    call.is_always_after(is_before) || is_after()
}

/// Whether some code always does something with this name. That can also be in a closure that a
/// call gets, as in `names.map(|name| check(name))`, or by its name, as in `names.map(check)`.
fn does(code: Code, is_it: impl Fn(Code) -> bool, name: &str) -> bool {
    is_it(code)
        || code.args().into_iter().any(|arg| match arg.kind() {
            Kind::Closure { .. } => {
                let exits = arg.exits_without(&is_it);
                exits.is_empty()
            }
            Kind::Path { .. } => arg.is_surely_named(name),
            _ => false,
        })
}

fn has_body(function: Code) -> bool {
    matches!(function.kind(), Kind::Function { body: Some(_), .. })
}

#[track_caller]
fn regex(pattern: &str) -> Regex {
    match Regex::new(pattern) {
        Ok(regex) => regex,
        Err(error) => panic!("bad regular expression {pattern:?}: {error}"),
    }
}
