//! Finds out which functions always do something, on every way through them.

use std::collections::HashSet;

use zeroday_ast::{Certainty, ExitKind, Guess, Place, Walk};

use crate::{Code, Kind};

impl<'a> Code<'a> {
    /// Whether this is a call of something with this name, or of a function of yours that always
    /// calls it before it ends well, also through others. With this, the questions about the
    /// order also work if somebody moved the call into a helper.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx};
    ///
    /// /// Deletes that nobody checked the permission for.
    /// fn unchecked<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let mut deletes = cx.calls("crate::db::delete");
    ///     deletes.retain(|delete| {
    ///         !delete.is_always_after(|code| code.always_calls("crate::auth::check"))
    ///     });
    ///     deletes
    /// }
    /// ```
    ///
    /// A helper that leaves with an error before the call still counts, because most code then
    /// stops too. If a call can go to several functions, all of them have to do it.
    pub fn always_calls(self, name: &str) -> bool {
        if self.is_call_to(name) {
            return true;
        }
        if !self.is_any_call() {
            return false;
        }
        let find = || self.functions_that_call(name);
        let always = self.sources.always_calling(name, find);
        always.get().is_some_and(|always| self.only_goes_to(always))
    }

    /// Whether this only goes to these functions.
    fn only_goes_to(self, functions: &HashSet<Place>) -> bool {
        let targets = self.possible_bodies().unwrap_or_default();
        let mut targets = targets.iter();
        let is_one = |target: &Code| functions.contains(&target.place);
        targets.next().is_some_and(is_one) && targets.all(is_one)
    }

    /// Every function of the project that always calls something with this name.
    fn functions_that_call(self, name: &str) -> HashSet<Place> {
        let at = |place: Place| Code { place, ..self };
        let project = self.sources.project();
        let calls = project.calls();
        let walk = Walk {
            stop: None,
            least: Certainty::SameName,
            with_tests: true,
        };
        let wanted = calls
            .all_calls(project)
            .filter(|&place| at(place).is_call_to(name));
        let leads = calls.leading_to(project, wanted, walk);
        let leads: HashSet<Place> = leads.functions().collect();
        let mut always = HashSet::new();
        // A function comes after those that it calls, so we already know about them.
        let functions = calls.in_order(|_| Guess::Any).into_iter().flatten();
        for function in functions.filter(|place| leads.contains(place)) {
            if !matches!(at(function).kind(), Kind::Function { .. }) {
                continue;
            }
            let is_it = |code: Code| {
                code.is_call_to(name) || code.is_any_call() && code.only_goes_to(&always)
            };
            let exits = at(function).exits_without(is_it);
            let is_bad = |kind| matches!(kind, ExitKind::Error | ExitKind::Panic);
            if exits.iter().all(|exit| is_bad(exit.kind)) {
                always.insert(function);
            }
        }
        always
    }
}
