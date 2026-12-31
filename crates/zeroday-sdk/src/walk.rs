//! Walks over the calls of the project.

use zeroday_ast::{Certainty, Kind, Leads, Place};

use crate::{Code, ProjectCx, Route};

/// Says yes or no to some code.
type Ask<'a, 's> = Box<dyn Fn(Code<'a>) -> bool + 's>;

/// A walk over the calls of the project, from [`ProjectCx::walk`]. It goes from functions down to
/// something that they end up doing, or from some code up to everybody who gets there.
///
/// It goes through calls, functions that are passed on, closures, and the project's own macros.
/// A call of a trait's method leads to each type with this trait. Tests are left out, unless the
/// rule has [`include_tests`](crate::Plugin::include_tests).
///
/// Where the types are clear, it also goes to your own methods that run without their name:
///
/// | Code | Goes to |
/// |---|---|
/// | `a + b`, `a[b]`, `a == b`, `a < b` | `add`, `index`, `eq`, `partial_cmp` |
/// | `x.into()`, `x.try_into()`, `x.parse()` | `from`, `try_from`, `from_str` |
/// | `x?` | The `from` that makes the error of the function |
/// | `x.to_string()`, `format!("{x}")`, `info!("{x:?}")` | The `fmt` of `Display` or `Debug` |
/// | `for x in list` | `into_iter` and `next` |
/// | `task.await`, `spawn(task)`, `join!(task)`, `select!` | The `poll` of an own `impl Future`, and `into_future` |
/// | `Page::default()` with a `#[derive(Default)]` | The own `default` of each field |
///
/// The `id.into()` in `fn make(id: impl Into<Id>)` can go to each `from` of `Id`. A way through
/// it fits the call that it comes from, so from `make(key)` it only goes to the one for a `Key`.
///
/// It does not know when a value ends, so it never goes to a `drop`, and it does not go to the
/// `deref` in `x.name()` either. It also misses what a library calls, such as the `next` in
/// `list.map(f)`, the `eq` in `list.contains(&x)`, and the `fmt` for a `Vec<User>`. To find these,
/// look for the `impl` with [`ProjectCx::impls_of`].
pub struct Walk<'a, 's> {
    cx: ProjectCx<'a>,
    stops: Vec<Ask<'a, 's>>,
    least: Certainty,
}

impl<'a, 's> Walk<'a, 's> {
    pub(crate) fn new(cx: ProjectCx<'a>) -> Self {
        Walk {
            cx,
            stops: Vec::new(),
            least: Certainty::OneOfFew,
        }
    }

    /// Does not look into this code, and not at what it calls. That can be a call with a closure,
    /// such as `spawn_blocking(|| ..)`, or a whole function. It can be called several times.
    ///
    /// It asks about every piece of code, also about a block, an `if` or a variable. So a question
    /// that is only right for a call, such as one about what comes next with
    /// [`Code::exits_without`], has to ask [`Code::is_call`] first.
    ///
    /// If a function of the project only gives its input to such a call, then what goes into that
    /// function is not looked into either.
    pub fn stop_at(mut self, stop: impl Fn(Code<'a>) -> bool + 's) -> Self {
        self.stops.push(Box::new(stop));
        self
    }

    /// How sure each call on the way has to be. Without this it is [`Certainty::OneOfFew`]. With
    /// [`Certainty::SameName`], it also follows an `x.save()` to each `save` if nobody wrote down
    /// what `x` is, and a `String::from(x)` to the `from` of an own `impl From<Id> for String`.
    pub fn at_least(mut self, least: Certainty) -> Self {
        self.least = least;
        self
    }

    /// Finds the ways to all code that `wanted` accepts. Ask the result for one function after
    /// another. This reads the whole project once, so do not call it for each function.
    ///
    /// `wanted` gets all code in functions and in the project's own macros. For `a::b(1)`, that is
    /// the call, but not the name `a::b` in it.
    ///
    /// ```
    /// use zeroday_sdk::{Findings, ProjectCx};
    ///
    /// /// Reports each `async fn` that ends up reading a file, which blocks everybody else.
    /// fn check_project(cx: &ProjectCx, out: &mut Findings) {
    ///     let walk = cx.walk().stop_at(|code| code.is_named("tokio::task::spawn_blocking"));
    ///     let reads = walk.down_to(|code| code.is_named("std::fs::read"));
    ///     for function in cx.functions().into_iter().filter(|function| function.is_async()) {
    ///         for way in reads.from(function) {
    ///             out.report_route(&way, "this blocks the thread");
    ///         }
    ///     }
    /// }
    /// ```
    ///
    /// # Panics
    ///
    /// For [`FileCx::project`](crate::FileCx::project), since that would read the whole project
    /// for each file. Use [`check_project`](crate::Plugin::check_project).
    pub fn down_to(&self, wanted: impl Fn(Code<'a>) -> bool) -> Ways<'a> {
        self.cx.assert_whole("Walk::down_to");
        let mut codes = Vec::new();
        for file in self.cx.files() {
            let found = file.find(|code| !is_part_of_a_name(code) && wanted(code));
            codes.extend(found.into_iter().map(|code| code.place));
        }
        let project = self.cx.project();
        let calls = project.calls();
        let leads = self.with(|walk| calls.leading_to(project, codes, walk));
        self.cx.run.note_missed(&leads.missed);
        Ways { cx: self.cx, leads }
    }

    /// The shortest way to some code from each function, closure or `async` block that `is_start`
    /// accepts. It goes no further up from there.
    ///
    /// This is for one piece of code. If you have thousands, [`Walk::down_to`] is faster.
    ///
    /// [`Walk::stop_at`] is about the way up, so nobody asks it about `code` itself.
    ///
    /// ```
    /// use zeroday_sdk::{Code, ProjectCx, Route};
    ///
    /// /// How a request gets to some code.
    /// fn ways_in<'a>(cx: &ProjectCx<'a>, code: Code<'a>) -> Vec<Route<'a>> {
    ///     let is_handler = |code: Code| code.attributes().iter().any(|a| a.is_named("handler"));
    ///     cx.walk().up_from(code, is_handler)
    /// }
    /// ```
    pub fn up_from(&self, code: Code<'a>, is_start: impl Fn(Code<'a>) -> bool) -> Vec<Route<'a>> {
        let project = self.cx.project();
        let calls = project.calls();
        let is_start = |place| is_start(self.cx.code(place));
        let (ways, missed) =
            self.with(|walk| calls.leading_up(project, code.place, &is_start, walk));
        self.cx.run.note_missed(&missed);
        ways.into_iter().map(|way| self.cx.route(way)).collect()
    }

    /// Gives this walk to `go`, in the form that the call graph knows.
    fn with<T>(&self, go: impl FnOnce(zeroday_ast::Walk) -> T) -> T {
        let stop = |place: Place| {
            let code = self.cx.code(place);
            self.stops.iter().any(|stop| stop(code))
        };
        go(zeroday_ast::Walk {
            stop: (!self.stops.is_empty()).then_some(&stop),
            least: self.least,
            with_tests: self.cx.run.includes_tests(),
        })
    }
}

/// Whether this is the `a::b` in `a::b(1)` or in `use a::b`. Then it runs nothing by itself.
fn is_part_of_a_name(code: Code) -> bool {
    let parent = code.parent();
    matches!(code.kind(), Kind::Import { .. })
        || parent.is_some_and(|parent| match parent.kind() {
            Kind::Call { callee, .. } => {
                *callee == code.place.node && matches!(code.kind(), Kind::Path { .. })
            }
            Kind::Macro { path, .. } | Kind::Attribute { path, .. } => *path == code.place.node,
            _ => false,
        })
}

/// The ways from functions to some wanted code, from [`Walk::down_to`].
pub struct Ways<'a> {
    cx: ProjectCx<'a>,
    leads: Leads,
}

impl<'a> Ways<'a> {
    /// For each place in some code that leads on to something wanted, the shortest way there. It
    /// can be a function, a part of one such as a loop or a closure, or an `impl` with all of its
    /// functions. Each way starts with a call in this code and ends with what is wanted.
    pub fn from(&self, code: Code<'a>) -> Vec<Route<'a>> {
        let ways = self.leads.from(self.cx.project(), code.place).into_iter();
        ways.map(|way| self.cx.route(way)).collect()
    }

    /// The shortest of these ways, or `None` if nothing wanted is in this code or below it. It
    /// always looks into the code that you ask about, also if [`Walk::stop_at`] says yes to it.
    ///
    /// For an `impl`, a trait, a module or a file, it starts in each function in there.
    pub fn shortest_from(&self, code: Code<'a>) -> Option<Route<'a>> {
        let way = self.leads.shortest_from(self.cx.project(), code.place)?;
        Some(self.cx.route(way))
    }
}
