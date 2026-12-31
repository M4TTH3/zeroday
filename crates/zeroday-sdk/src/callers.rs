//! Who calls a function, and what a function ends up calling.

use zeroday_ast::{Certainty, Kind, Place};

use crate::{Code, Route};

impl<'a> Code<'a> {
    /// Every call that surely goes to this function, also if it is only named, as in
    /// `list.map(f)`. This is [`Code::sure_targets`] the other way around, so it can miss some,
    /// such as a `store.save()` with a `store: &dyn Store`.
    ///
    /// Some calls have no function around them, so [`Code::function`] is `None` for them. They are
    /// in the body of a `macro_rules`, in an attribute such as `#[error("{}", name(x))]`, or in the
    /// value of a `const` or `static`. A name in a text is no call, as in
    /// `#[serde(default = "make")]`.
    ///
    /// Calls in tests are left out, unless the function is test code too or the rule has
    /// [`include_tests`](crate::Plugin::include_tests).
    ///
    /// # Panics
    ///
    /// If this is not a function.
    pub fn sure_callers(self) -> Vec<Code<'a>> {
        self.callers_with(Certainty::Sure)
    }

    /// Every call that can go to this function. Use it if a rule must not miss one, for
    /// example because everybody who calls a function has to check something first:
    ///
    /// ```
    /// use zeroday_sdk::Code;
    ///
    /// /// Whether a function checks the permission, or everybody who calls it.
    /// fn is_checked(function: Code) -> bool {
    ///     let checks = |function: Code| function.always_calls("crate::check_permission");
    ///     let callers = function.possible_callers();
    ///     let mut callers = callers.iter().map(|call| call.function());
    ///     checks(function) || callers.len() > 0 && callers.all(|caller| caller.is_some_and(checks))
    /// }
    /// ```
    ///
    /// This also has every `x.save()` where nobody wrote down what `x` is, or where it is a
    /// trait that several types have. So some can go to another `save`, and
    /// [`Code::goes_to`] says how sure each one is. Calls in tests are left out as in
    /// [`Code::sure_callers`].
    ///
    /// It also has calls without a function around them, as [`Code::sure_callers`] says, but none
    /// that a library makes. If more than 16 methods have the same name, it only has the calls
    /// where the type is clear, and `problems` in the manifest says so. It is empty for a function
    /// without a body.
    ///
    /// # Panics
    ///
    /// If this is not a function.
    pub fn possible_callers(self) -> Vec<Code<'a>> {
        let callers = self.callers_with(Certainty::SameName);
        let name = self.name();
        let calls = self.project().calls();
        if calls.is_too_common(name, Certainty::SameName) {
            self.run.note_missed(&[name.to_owned()]);
        }
        callers
    }

    pub(crate) fn callers_with(self, least: Certainty) -> Vec<Code<'a>> {
        self.assert_function();
        let project = self.project();
        let callers = project.calls().callers(self.place).iter();
        let callers = callers.chain(project.calls().callers_outside(project, self.place));
        let callers = callers.filter(|caller| caller.certainty >= least);
        let calls = callers.map(|caller| Code::new(self.run, caller.call));
        let with_tests = self.run.includes_tests() || self.is_test();
        calls.filter(|call| with_tests || !call.is_test()).collect()
    }

    /// What every call gives to this input of a function, if we know all of them. That is so for a
    /// private function that nobody passes on. `None` if a library, another package or some code
    /// that we cannot tell can call it too. It is also `None` if there are many calls, because then
    /// one of them can almost always give anything.
    pub(crate) fn each_given(self) -> Option<Vec<Code<'a>>> {
        const MAX_CALLS: usize = 20;

        let function = self.parent()?;
        if !matches!(function.kind(), Kind::Function { .. }) {
            return None;
        }
        let calls = self.project().calls();
        let count = calls.callers(function.place).len();
        if !(1..=MAX_CALLS).contains(&count)
            || calls.is_too_common(function.name(), Certainty::SameName)
            || function.can_be_called_by_others()
        {
            return None;
        }
        let calls = function.callers_with(Certainty::SameName);
        let given = calls.iter().map(|call| {
            let pairs = call.args_for(function);
            let pair = pairs.into_iter().find(|&(input, _)| input == self);
            pair.map(|(_, given)| given)
        });
        let given: Option<Vec<Code>> = given.collect();
        given.filter(|given| !given.is_empty())
    }

    /// Whether something outside of the project can call this function, or the code of a macro such
    /// as `#[pymethods]`.
    fn can_be_called_by_others(self) -> bool {
        let is_of_trait = |around: Code| match around.kind() {
            Kind::Interface { .. } => true,
            Kind::Impl { interface, .. } => interface.is_some(),
            _ => false,
        };
        let around = self.parent();
        let attributes = [Some(self), around].into_iter().flatten();
        let mut attributes = attributes.flat_map(Code::attributes);
        around.is_some_and(is_of_trait)
            || attributes.any(|one| !zeroday_flow::is_only_a_note(one.name()))
            || self.is_exported()
    }

    /// Whether this function can end up calling something with this name, directly or
    /// through other functions of the project. A `store.save()` with a `store: &dyn Store` leads
    /// to the `save` of each type with this trait. It does not follow an `x.save()` if nobody
    /// wrote down what `x` is. With [`ProjectCx::walk`](crate::ProjectCx::walk) you can also do
    /// that, or stop at some calls.
    ///
    /// Do not use this to say that code is fine because it calls something. That is what
    /// [`Code::always_calls`] is for.
    ///
    /// Names work like in [`Code::is_call_to`], so a single name such as `save` also matches every
    /// method called that, whatever its type. A function that is only passed on counts too. A call
    /// without a name has none to ask for, so `crate::Id::from` does not find an `x.into()`, but
    /// [`Code::possible_callers`] of that function does. Calls in tests are left out, unless the
    /// function is test code or the rule has [`include_tests`](crate::Plugin::include_tests).
    ///
    /// # Panics
    ///
    /// If this is not a function, or if nothing can have this name.
    pub fn reaches(self, name: &str) -> bool {
        self.way_to("reaches", name).is_some()
    }

    /// The calls that lead from this function to something with this name. Works
    /// like [`Code::reaches`].
    ///
    /// # Panics
    ///
    /// Like [`Code::reaches`].
    pub fn route_to(self, name: &str) -> Option<Route<'a>> {
        self.way_to("route_to", name)
    }

    /// The same for the question that the rule asked, which is shown if nothing has the name.
    fn way_to(self, question: &'static str, name: &str) -> Option<Route<'a>> {
        self.assert_function();
        self.run.check_name(question, name);
        let with_tests = self.run.includes_tests() || self.is_test();
        let project = self.project();
        let find = || {
            let is_wanted = |&place: &Place| {
                let code = Code::new(self.run, place);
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
        let calls = leads.shortest_from(project, self.place)?;
        Some(Route::of_calls(self.run, calls))
    }

    fn assert_function(self) {
        assert!(
            matches!(self.kind(), Kind::Function { .. }),
            "this is not a function: {}",
            self.outline()
        );
    }
}
