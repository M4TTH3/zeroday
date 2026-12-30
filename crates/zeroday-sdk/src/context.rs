use std::collections::HashSet;

use zeroday_ast::{Certainty, FileId, Kind, NodeId, Place, Project, Type};
use zeroday_flow::{Taint, check_name};

use crate::text::{self, TextHit};
use crate::{Code, Endpoint, Plugin, Route, RuleRun, Walk};

/// The whole project, for rules that need more than one file.
#[derive(Clone, Copy)]
pub struct ProjectCx<'a> {
    pub(crate) run: &'a RuleRun<'a>,
    rule: &'a dyn Plugin,
    /// Whether it came from a [`FileCx`].
    is_of_file: bool,
}

impl<'a> ProjectCx<'a> {
    #[doc(hidden)]
    pub fn new(run: &'a RuleRun<'a>, rule: &'a dyn Plugin) -> Self {
        ProjectCx {
            run,
            rule,
            is_of_file: false,
        }
    }

    pub(crate) fn project(self) -> &'a Project {
        self.run.sources.project()
    }

    pub(crate) fn code(self, place: Place) -> Code<'a> {
        Code::new(self.run, place)
    }

    pub(crate) fn route(self, calls: Vec<Place>) -> Route<'a> {
        Route::of_calls(self.run, calls)
    }

    pub(crate) fn includes_tests(self) -> bool {
        self.rule.include_tests()
    }

    /// For something that reads the whole project, which is far too slow once for each file.
    pub(crate) fn assert_whole(self, what: &str) {
        assert!(
            !self.is_of_file,
            "call {what} in check_project, not for each file"
        );
    }

    /// Every Rust file.
    pub fn files(self) -> impl Iterator<Item = FileCx<'a>> {
        let files = self.project().files();
        files.map(move |(file, _)| FileCx { all: self, file })
    }

    /// The path of every file, of any kind.
    pub fn paths(self) -> &'a [String] {
        self.run.sources.texts().paths()
    }

    /// Lists a setting of the rule under `problems` in the manifest, because its
    /// value matches nothing in this project. It could be a typo, and then the
    /// rule would miss things without telling anybody.
    pub fn note_unused(self, setting: &str, value: &str) {
        self.run.note(|notes| {
            notes.unused.insert((setting.to_owned(), value.to_owned()));
        });
    }

    /// Like [`FileCx::calls`], in every file.
    pub fn calls(self, name: &str) -> Vec<Code<'a>> {
        self.files().flat_map(|file| file.calls(name)).collect()
    }

    /// Like [`FileCx::method_calls`], in every file.
    pub fn method_calls(self, name: &str) -> Vec<Code<'a>> {
        let files = self.files();
        files.flat_map(|file| file.method_calls(name)).collect()
    }

    /// Like [`FileCx::macros`], in every file.
    pub fn macros(self, name: &str) -> Vec<Code<'a>> {
        self.files().flat_map(|file| file.macros(name)).collect()
    }

    /// Like [`FileCx::uses_of`], in every file.
    pub fn uses_of(self, name: &str) -> Vec<Code<'a>> {
        self.files().flat_map(|file| file.uses_of(name)).collect()
    }

    /// Like [`FileCx::functions`], in every file.
    pub fn functions(self) -> Vec<Code<'a>> {
        self.files().flat_map(FileCx::functions).collect()
    }

    /// Like [`FileCx::types`], in every file.
    pub fn types(self) -> Vec<Code<'a>> {
        self.files().flat_map(FileCx::types).collect()
    }

    /// The definitions with this name in the project, such as `crate::db::save`, `User` or
    /// `State::Open`, also a `macro_rules` such as `fail!`. Empty for a library.
    ///
    /// ```
    /// use zeroday_sdk::{Code, ProjectCx};
    ///
    /// /// The states that an order can have.
    /// fn states<'a>(cx: &ProjectCx<'a>) -> Vec<Code<'a>> {
    ///     cx.definitions_of("shop::OrderState").into_iter().flat_map(Code::parts).collect()
    /// }
    /// ```
    pub fn definitions_of(self, name: &str) -> Vec<Code<'a>> {
        let project = self.project();
        self.run.check_name("definitions_of", name);
        let mut places = match name.strip_suffix('!') {
            Some(_) => Vec::new(),
            None => [project.named(name), project.named_cases(name)].concat(),
        };
        // A `macro_rules` is known by its last name only.
        let short = name.strip_prefix("crate::").unwrap_or(name);
        places.extend(project.macros(short.trim_end_matches('!')));
        self.sorted(places)
    }

    /// The definitions of a type. Empty for one of a library, also if the project has another
    /// type with the same name.
    ///
    /// ```
    /// use zeroday_sdk::{Code, ProjectCx};
    ///
    /// /// Whether the type of a value is one of ours that has `#[derive(Debug)]`.
    /// fn can_be_shown(cx: &ProjectCx, value: Code) -> bool {
    ///     let types = value.type_of().map(|ty| cx.definitions_of_type(&ty));
    ///     types.unwrap_or_default().iter().any(|ty| ty.derives("Debug"))
    /// }
    /// ```
    pub fn definitions_of_type(self, ty: &Type) -> Vec<Code<'a>> {
        self.sorted(self.project().defined(&ty.name).to_vec())
    }

    fn sorted(self, mut places: Vec<Place>) -> Vec<Code<'a>> {
        places.sort_unstable();
        places.dedup();
        let places = places.into_iter();
        places.map(|place| Code::new(self.run, place)).collect()
    }

    /// Every endpoint of a web server, sorted by place: the code that answers, its method and
    /// whole address, and what is around it. Knows axum, actix, rocket and warp, and the usual
    /// parts of poem and salvo.
    ///
    /// ```
    /// use zeroday_sdk::{Findings, ProjectCx};
    ///
    /// /// Reports everything that can change something without a login.
    /// fn report_open(cx: &ProjectCx, out: &mut Findings) {
    ///     for endpoint in cx.endpoints() {
    ///         let has_login = endpoint.has_input("crate::auth::User")
    ///             || endpoint.is_behind("crate::auth::require_login");
    ///         if !endpoint.method().only_reads() && !has_login {
    ///             out.report(endpoint.code(), format!("anybody can call {endpoint}"));
    ///         }
    ///     }
    /// }
    /// ```
    ///
    /// If something is not clear, it says so: see [`Endpoint::path`], [`Endpoint::handlers`],
    /// [`Endpoint::possible_layers`] and [`Endpoint::is_served`]. A server that a macro of
    /// another library makes is not found.
    pub fn endpoints(self) -> Vec<Endpoint<'a>> {
        let found = self.run.sources.endpoints().iter();
        found.map(|one| Endpoint::new(self.run, one)).collect()
    }

    /// All code in the project that `wanted` accepts.
    ///
    /// This looks at all code of the project each time, and that takes a while in a large one. So
    /// call it once, and not for each function. The same goes for [`ProjectCx::calls`],
    /// [`ProjectCx::macros`] and [`ProjectCx::uses_of`]. Only [`ProjectCx::functions`] and
    /// [`ProjectCx::types`] remember what they found.
    ///
    /// ```
    /// use zeroday_sdk::{Code, Kind, ProjectCx};
    ///
    /// /// Every function with `#[handler]`.
    /// fn handlers<'a>(cx: &ProjectCx<'a>) -> Vec<Code<'a>> {
    ///     cx.find(|code| {
    ///         let has_it = || code.attributes().iter().any(|a| a.is_named("handler"));
    ///         matches!(code.kind(), Kind::Function { .. }) && has_it()
    ///     })
    /// }
    /// ```
    pub fn find(self, wanted: impl Fn(Code<'a>) -> bool) -> Vec<Code<'a>> {
        self.files().flat_map(|file| file.find(&wanted)).collect()
    }

    /// Recursion. Each result is a circle of calls that leads back to its start.
    ///
    /// Calls are followed if we know where they go. That is not the case for
    /// `x.f()` when the type of `x` is not written down or is a trait.
    ///
    /// # Panics
    ///
    /// For [`FileCx::project`], like everything here that reads the whole project each time.
    pub fn call_loops(self) -> Vec<Route<'a>> {
        self.call_loops_through(|_| true)
    }

    /// Like [`ProjectCx::call_loops`], but only circles with a function that
    /// `wanted` accepts. Each starts in one of those.
    pub fn call_loops_through(self, wanted: impl Fn(Code<'a>) -> bool) -> Vec<Route<'a>> {
        self.assert_whole("call_loops");
        // Findings in test code are dropped, so a circle only starts there if all
        // of it is test code.
        let rank = |place| {
            let function = Code::new(self.run, place);
            wanted(function).then(|| function.is_test())
        };
        let circles = self.project().calls().loops(rank).into_iter();
        circles
            .map(|calls| Route::of_circle(self.run, calls))
            .collect()
    }

    /// Circular dependencies. Looks at the modules directly inside `parent`, such as
    /// `crate` or `crate::web`, each together with everything in it. A result is a
    /// circle of uses, such as one place in `a` that needs `b`, and one in `b` that
    /// needs `a`. Every use that is part of a circle is in a result, or another use
    /// of the same module by the same one.
    ///
    /// If `a` has a `pub use` for something in `c`, using it as `crate::a::Name`
    /// only counts as a use of `a`. Test code does not count, and a use of `parent`
    /// itself does not either.
    pub fn module_loops(self, parent: &str) -> Vec<Route<'a>> {
        self.assert_whole("module_loops");
        let found = self.project().module_circles(parent);
        self.run.note(|notes| notes.is_cut |= found.is_cut);
        // A project can be so small that `crate` has one module.
        if found.modules < 2 && parent != "crate" {
            self.note_unused("module_loops", parent);
        }
        let circles = found.circles.iter();
        circles.map(|uses| Route::of_uses(self.run, uses)).collect()
    }

    /// Every call that surely goes to this function, also if it is only named, as in
    /// `list.map(f)`. This is [`Code::sure_targets`] the other way around, so it can miss some,
    /// such as a `store.save()` with a `store: &dyn Store`.
    ///
    /// Calls in tests are left out, unless the function is test code too or the rule has
    /// [`include_tests`](crate::Plugin::include_tests).
    ///
    /// # Panics
    ///
    /// If `function` is not a function.
    pub fn sure_callers(self, function: Code<'a>) -> Vec<Code<'a>> {
        self.callers_with(function, Certainty::Sure)
    }

    /// Every call that can go to this function. Use it if a rule must not miss one, for
    /// example because everybody who calls a function has to check something first:
    ///
    /// ```
    /// use zeroday_sdk::{Code, ProjectCx};
    ///
    /// /// Whether a function checks the permission, or everybody who calls it.
    /// fn is_checked<'a>(cx: &ProjectCx<'a>, function: Code<'a>) -> bool {
    ///     let checks = |function: Code| function.always_calls("crate::check_permission");
    ///     let callers = cx.possible_callers(function);
    ///     let mut callers = callers.iter().map(|call| call.function());
    ///     checks(function) || callers.len() > 0 && callers.all(|caller| caller.is_some_and(checks))
    /// }
    /// ```
    ///
    /// This also has every `x.save()` where nobody wrote down what `x` is, or where it is a
    /// trait that several types have. So some can go to another `save`, and
    /// [`Code::goes_to`] says how sure each one is. Calls in tests are left out as in
    /// [`ProjectCx::sure_callers`].
    ///
    /// It also has the calls in the body of a `macro_rules` and in an attribute, where
    /// [`Code::function`] is `None`. It has none that a library makes. If more than 16 methods have the same name, it only has the calls
    /// where the type is clear, and `problems` in the manifest says so. It is empty for a
    /// function without a body.
    ///
    /// # Panics
    ///
    /// If `function` is not a function.
    pub fn possible_callers(self, function: Code<'a>) -> Vec<Code<'a>> {
        let callers = self.callers_with(function, Certainty::SameName);
        let name = function.name();
        if self
            .project()
            .calls()
            .is_too_common(name, Certainty::SameName)
        {
            self.run.note_missed(&[name.to_owned()]);
        }
        callers
    }

    pub(crate) fn callers_with(self, function: Code<'a>, least: Certainty) -> Vec<Code<'a>> {
        assert_function(function);
        let project = self.project();
        let callers = project.calls().callers(function.place).iter();
        let callers = callers.chain(project.calls().callers_outside(project, function.place));
        let callers = callers.filter(|caller| caller.certainty >= least);
        let calls = callers.map(|caller| Code::new(self.run, caller.call));
        let with_tests = self.includes_tests() || function.is_test();
        calls.filter(|call| with_tests || !call.is_test()).collect()
    }

    /// Starts a [`Walk`] over the calls, to find out what a function ends up doing or how
    /// somebody gets to some code. For the name of one function, [`ProjectCx::reaches`] is
    /// shorter.
    pub fn walk<'s>(self) -> Walk<'a, 's> {
        Walk::new(self)
    }

    /// Whether a function can end up calling something with this name, directly or
    /// through other functions of the project. A `store.save()` with a `store: &dyn Store` leads
    /// to the `save` of each type with this trait. It does not follow an `x.save()` if nobody
    /// wrote down what `x` is. With [`ProjectCx::walk`] you can also do that, or stop at some
    /// calls.
    ///
    /// Do not use this to say that code is fine because it calls something. That is what
    /// [`Code::always_calls`] is for.
    ///
    /// Names work like in [`Code::is_call_to`], so a single name such as `save` also matches every
    /// method called that, whatever its type. A function that is only passed on counts too. Calls
    /// in tests are left out, unless the function is test code or the rule has
    /// [`include_tests`](crate::Plugin::include_tests).
    ///
    /// # Panics
    ///
    /// If `function` is not a function, or if nothing can have this name.
    pub fn reaches(self, function: Code<'a>, name: &str) -> bool {
        self.route_to(function, name).is_some()
    }

    /// The calls that lead from a function to something with this name. Works
    /// like [`ProjectCx::reaches`].
    ///
    /// # Panics
    ///
    /// Like [`ProjectCx::reaches`].
    pub fn route_to(self, function: Code<'a>, name: &str) -> Option<Route<'a>> {
        assert_function(function);
        self.run.check_name("reaches", name);
        let with_tests = self.includes_tests() || function.is_test();
        let project = self.project();
        let find = || {
            let is_wanted = |&place: &Place| {
                let code = self.code(place);
                code.is_call_to(name)
                    || matches!(code.kind(), Kind::Path { .. }) && code.is_named(name)
            };
            let calls = project.calls();
            let walk = zeroday_ast::Walk {
                stop: None,
                least: Certainty::OneOfFew,
                with_tests,
            };
            calls.leading_to(project, calls.all_calls(project).filter(is_wanted), walk)
        };
        let leads = self.run.sources.leads_to(name, with_tests, find);
        let leads = leads.get()?;
        self.run.note_missed(&leads.missed);
        let calls = leads.shortest_from(project, function.place)?;
        Some(self.route(calls))
    }

    /// Follows untrusted data to where it does harm, through all functions of
    /// the project.
    ///
    /// ```
    /// use zeroday_sdk::{Findings, ProjectCx, Taint, call, parse_to_number, web_request_params};
    ///
    /// fn check_project(cx: &ProjectCx, out: &mut Findings) {
    ///     let sql = Taint::new()
    ///         .source(web_request_params())
    ///         .sink(call("sqlx::query").arg(0))
    ///         .cleaned_by(parse_to_number());
    ///     for route in cx.taint(sql) {
    ///         out.report_route(&route, "text from a request becomes part of a SQL command");
    ///     }
    /// }
    /// ```
    ///
    /// There is one route for each place that sends untrusted data to a sink, so
    /// a sink in a helper can have several. In a struct or tuple, each field counts by
    /// itself. A list or map counts as a whole.
    ///
    /// Report every route that you get. If there are thousands, you only get the shortest
    /// ones between each two places, so a rule that leaves some out by their steps can miss
    /// a bug. Name the source or the sink more exactly instead, for example with
    /// [`any_of`](crate::any_of).
    ///
    /// # Panics
    ///
    /// If `taint` has no source or no sink. Also for [`FileCx::project`], since
    /// that would look at the whole project again for each file. Use
    /// [`check_project`](crate::Plugin::check_project).
    pub fn taint(self, taint: Taint) -> Vec<Route<'a>> {
        self.assert_whole("taint");
        self.run.note(|notes| notes.follows_data = true);
        let taint = self
            .rule
            .adjust_taint(&self, taint.clone())
            .changed_from(taint);
        let outcome = zeroday_flow::find_routes(self.project(), &taint, self.run.options());
        let too_long = outcome.skipped.into_iter().map(|place| {
            let function = Code::new(self.run, place);
            (function.file().to_owned(), function.line())
        });
        self.run.note(|notes| {
            notes.settings.extend(outcome.settings);
            let unused = outcome.unused.iter();
            let owned = |(setting, value): &(&str, String)| (setting.to_string(), value.clone());
            notes.unused.extend(unused.map(owned));
            notes
                .short_names
                .extend(outcome.short_names.iter().map(owned));
            notes.too_long.extend(too_long);
            notes.common_names.extend(outcome.common_names);
            notes.is_cut |= outcome.is_cut;
            let left_out = outcome.routes.iter().map(|route| route.more_ways);
            notes.ways_left_out += left_out.sum::<usize>();
        });
        let routes = outcome.routes.iter();
        routes
            .map(|route| Route::of_data(self.run, route))
            .collect()
    }

    /// Every place a text appears, in any kind of file.
    ///
    /// `files` says which files, such as `migrations/*.sql`, or `**/*.toml` for
    /// all folders. `pattern` is a [regular expression][1]. In it, `^` and `$`
    /// are the ends of the whole file, or of a line after `(?m)`.
    ///
    /// The whole line is part of the issue ID, so any change to it makes a new
    /// issue.
    ///
    /// # Panics
    ///
    /// If there is a mistake in `files` or `pattern`. The scan goes on with the
    /// other rules, and fails at the end. Also for [`FileCx::project`].
    ///
    /// [1]: https://docs.rs/regex/latest/regex/#syntax
    pub fn find_text(self, files: &str, pattern: &str) -> Vec<TextHit<'a>> {
        self.assert_whole("find_text");
        self.run.note(|notes| notes.reads_text = true);
        text::find(self.run, files, pattern)
    }

    /// Lists that somebody changed the [`Taint`] of a rule that has none. Call it at the
    /// end.
    #[doc(hidden)]
    pub fn note_unused_taint(self) {
        self.run
            .note(|notes| notes.has_unused_taint = !notes.follows_data);
    }

    /// The path of every file that the rule can report something in, as far as it
    /// went. Files that are all test code only count `with_tests`.
    #[doc(hidden)]
    pub fn checked_paths(self, with_tests: bool) -> HashSet<&'a str> {
        let mut reads_text = false;
        self.run.note(|notes| reads_text = notes.reads_text);
        let mut paths: HashSet<&str> = match reads_text {
            true => self.paths().iter().map(String::as_str).collect(),
            false => self.files().map(|file| file.path()).collect(),
        };
        if !with_tests {
            for file in self.files().filter(|file| file.code().is_test()) {
                paths.remove(file.path());
            }
        }
        paths
    }
}

fn assert_function(code: Code) {
    assert!(
        matches!(code.kind(), Kind::Function { .. }),
        "this is not a function: {}",
        code.outline()
    );
}

/// One Rust file.
#[derive(Clone, Copy)]
pub struct FileCx<'a> {
    all: ProjectCx<'a>,
    file: FileId,
}

impl<'a> FileCx<'a> {
    /// The project the file is in.
    pub fn project(self) -> ProjectCx<'a> {
        ProjectCx {
            is_of_file: true,
            ..self.all
        }
    }

    /// Its path from the top of the project, such as `src/main.rs`.
    pub fn path(self) -> &'a str {
        &self.all.project().file(self.file).path
    }

    /// The whole file as code. Use this for anything unusual.
    pub fn code(self) -> Code<'a> {
        let node = self.all.project().file(self.file).tree.root();
        Code {
            run: self.all.run,
            place: Place {
                file: self.file,
                node,
            },
        }
    }

    /// Every `x.name()`, whatever the type of `x` is. So this takes a single name.
    ///
    /// # Panics
    ///
    /// If no method can have this name, as in `Store::save`.
    pub fn method_calls(self, name: &str) -> Vec<Code<'a>> {
        check_name(name);
        assert!(
            !name.contains("::"),
            "{name:?} is no name of a method, but of a method and its type. Use calls for that"
        );
        self.find(|code| matches!(code.kind(), Kind::MethodCall { .. }) && code.name() == name)
    }

    /// Every call to a function, such as `sqlx::query`, also if it was imported
    /// under another name.
    ///
    /// The end of the full name has to match, so `query` finds it too. Start
    /// with `crate::` for a function of your own project.
    ///
    /// A function that is passed on counts as called. For `list.map(exit)` this
    /// gives the name `exit`, which has no [`Code::args`].
    ///
    /// `Store::clean` also finds `x.clean()`, but only if somebody wrote down
    /// that `x` is a `Store`. Use [`FileCx::method_calls`] to find all of them.
    ///
    /// A name with a `!` is for a macro, so this then does the same as [`FileCx::macros`].
    ///
    /// # Panics
    ///
    /// If nothing can have this name, such as `my-lib::load` or `self::load`.
    pub fn calls(self, name: &str) -> Vec<Code<'a>> {
        self.all.run.check_name("calls", name);
        if name.ends_with('!') {
            return self.macros(name);
        }
        self.find(|code| match code.kind() {
            Kind::Call { .. } | Kind::MethodCall { .. } => code.is_named(name),
            Kind::Path { .. } => code.is_named(name) && code.is_passed_on(),
            _ => false,
        })
    }

    /// Every use of a macro, such as `println!`. Names work like in [`FileCx::calls`].
    ///
    /// If an own macro does nothing but pass everything on, as in
    /// `macro_rules! fail { ($($all:tt)*) => { log::error!($($all)*) } }`, then each `fail!(..)`
    /// is a use of `log::error` too. [`Code::is_named`] only knows the name in the code.
    ///
    /// # Panics
    ///
    /// If nothing can have this name.
    pub fn macros(self, name: &str) -> Vec<Code<'a>> {
        self.all.run.check_name("macros", name);
        let name = name.trim_end_matches('!');
        let project = self.all.project();
        self.find(|code| {
            let is_same = |place| project.is_named(place, name);
            matches!(code.kind(), Kind::Macro { .. })
                && (code.is_named(name) || project.same_macro(code.place).is_some_and(is_same))
        })
    }

    /// Every place that uses a library or module, such as `stripe` or
    /// `crate::db`, with or without an import line.
    ///
    /// The start of the full name has to match. If `web` has `pub use axum::Json`,
    /// then `crate::web::Json` is a use of `web` and of `axum`. What comes in
    /// through an import is reported at the import only.
    ///
    /// # Panics
    ///
    /// If nothing can have this name.
    pub fn uses_of(self, name: &str) -> Vec<Code<'a>> {
        self.all.run.check_name("uses_of", name);
        let uses = self.all.project().uses_of(self.file, name).into_iter();
        uses.map(|node| self.code().at(node)).collect()
    }

    /// Every function and method, including those that are only declared.
    pub fn functions(self) -> Vec<Code<'a>> {
        self.all_at(&self.all.run.sources.defined_in(self.file).functions)
    }

    /// Every struct, enum, union and trait.
    pub fn types(self) -> Vec<Code<'a>> {
        self.all_at(&self.all.run.sources.defined_in(self.file).types)
    }

    fn all_at(self, nodes: &[NodeId]) -> Vec<Code<'a>> {
        let file = self.code();
        nodes.iter().map(|&node| file.at(node)).collect()
    }

    /// All code in the file that `wanted` accepts, from top to bottom.
    pub fn find(self, mut wanted: impl FnMut(Code<'a>) -> bool) -> Vec<Code<'a>> {
        self.code().inside().filter(|&code| wanted(code)).collect()
    }

    /// Every comment, from top to bottom. `//` starts a new one on each line.
    pub fn comments(self) -> Vec<TextHit<'a>> {
        text::comments(self.all.run, self.file)
    }
}
