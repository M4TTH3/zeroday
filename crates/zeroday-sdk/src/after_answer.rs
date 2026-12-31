//! What runs after some code gave a certain answer.

mod case;
mod facts;
mod patterns;

use std::collections::HashSet;

use zeroday_ast::{After, ExitKind};

use crate::{Code, Exit, Kind};
use case::{Case, cases_of};
use facts::Facts;

/// What can run once some code said yes, or once it said no. See [`Code::if_it_says`].
pub struct AfterAnswer<'a> {
    code: Code<'a>,
    /// One for each value that means this answer, such as `Err(..)` and `Ok(false)` for a no.
    cases: Vec<Facts<'a>>,
    is_known: bool,
}

impl<'a> Code<'a> {
    /// What can run after this said yes, or after it said no. This is how a rule asks whether a no
    /// of a check ends the function:
    ///
    /// ```
    /// use zeroday_sdk::{Code, Exit, FileCx};
    ///
    /// /// Every `verify(..)` where the function can still end well after a no.
    /// fn ignored<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let goes_on = |check: &Code| {
    ///         let no = check.if_it_says(false);
    ///         no.is_known() && no.exits_without(|_| false).iter().any(Exit::ends_well)
    ///     };
    ///     let mut checks = cx.calls("crate::auth::verify");
    ///     checks.retain(goes_on);
    ///     checks
    /// }
    /// ```
    ///
    /// Ask the check itself, and not its `?` or `.await`. As for [`Code::is_allowed_by`], a yes is
    /// `true`, `Ok` or `Some`, and `Ok(true)` if there is a `bool` in it. Everything else is a no.
    /// So for a `Result<bool, Error>`, a `verify(key)?;` goes on after a no. You can also ask a
    /// condition such as `a == b` or `let Some(x) = y`, and the `code` of a
    /// [`Condition`](crate::Condition).
    ///
    /// It follows the answer through `?`, `!`, `&&`, `match` and its guards, `matches!`, `assert!`,
    /// `let .. else`, `let ok = verify(key);` and methods such as `is_ok` and `unwrap_or`. In a
    /// `match`, it also knows that `None` does not come after the guard of a `Some(..)`.
    ///
    /// It does not follow an answer into a field, a branch of `select!` or a variable with `mut`.
    /// After `let mut ok = false; if verify(key) { ok = true; }`, both ways of an `if ok` can run,
    /// so it gives too many ways and not too few. If the check is in a loop, it can run again and
    /// say something else. For a check in a closure, this is only about the closure. A release
    /// build does not have the check in a `debug_assert!`, so everything after that can run.
    pub fn if_it_says(self, yes: bool) -> AfterAnswer<'a> {
        // Without a check, everything after it can run. That is so in a release build.
        let is_debug = |code: Code| {
            let name = code.library_macro();
            name.is_some_and(|name| name.starts_with("debug_assert"))
        };
        let (cases, is_known) = match self.around().any(is_debug) {
            true => (vec![Case::UNKNOWN], true),
            false => cases_of(self, yes),
        };
        let before = self.answers_before();
        let cases = cases.into_iter();
        let cases = cases.map(|case| Facts::after(self, case, &before));
        AfterAnswer {
            code: self,
            cases: cases.collect(),
            is_known,
        }
    }
}

impl<'a> AfterAnswer<'a> {
    /// Where the function can end after this answer, without a `wanted` in between. Use
    /// `|_| false` to get all of them.
    ///
    /// An `unwrap()` that panics because of this answer is in the list too. If the function gives
    /// the answer to its caller, as with `verify(key)` in the last line, that ends with an error
    /// for an `Err`. For a `false`, it is a normal end, and then the caller has to look at it.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx};
    ///
    /// /// Every login that can fail without a word about it in the log.
    /// fn silent<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let is_silent = |login: &Code| {
    ///         let no = login.if_it_says(false);
    ///         !no.exits_without(|code| code.is_call_to("crate::audit")).is_empty()
    ///     };
    ///     let mut logins = cx.calls("crate::auth::login");
    ///     logins.retain(is_silent);
    ///     logins
    /// }
    /// ```
    pub fn exits_without(&self, wanted: impl Fn(Code<'a>) -> bool) -> Vec<Exit<'a>> {
        let mut found = Vec::new();
        for facts in &self.cases {
            let [now, later] = self.after(facts, &wanted);
            let now = now.exits.into_iter().map(|(node, kind)| {
                let code = self.code.at(node);
                let is_error = kind != ExitKind::Panic && facts.is_error(given_by(code));
                let kind = if is_error { ExitKind::Error } else { kind };
                Exit { code, kind }
            });
            let later = later.exits.into_iter().map(|(node, kind)| Exit {
                code: self.code.at(node),
                kind,
            });
            found.extend(now.chain(later));
        }
        let mut seen = HashSet::new();
        found.retain(|exit| seen.insert((exit.code, exit.kind)));
        found.sort_by_key(|exit| (exit.code.end_in_text(), exit.kind));
        found
    }

    /// Everything that can run after this answer in the same function, until `stop` says yes. That
    /// code is not in the list. This is [`Code::code_after`] for only one of the answers.
    ///
    /// ```
    /// use zeroday_sdk::Code;
    ///
    /// /// Whether somebody who may not do it can still get to a `delete`.
    /// fn deletes_anyway(check: Code) -> bool {
    ///     let after = check.if_it_says(false).code_after(|_| false);
    ///     after.iter().any(|code| code.is_call_to("crate::db::delete"))
    /// }
    /// ```
    pub fn code_after(&self, stop: impl Fn(Code<'a>) -> bool) -> Vec<Code<'a>> {
        let ways = self.cases.iter().flat_map(|facts| self.after(facts, &stop));
        let mut nodes: Vec<_> = ways.flat_map(|after| after.nodes).collect();
        nodes.sort_unstable();
        nodes.dedup();
        self.code.sorted(nodes)
    }

    /// Whether we know what this answer looks like. If not, the lists have what runs after any
    /// answer. That is so for an `enum` of yours such as `Verdict::Denied`, also in an `Ok`, for a
    /// `(bool, String)`, and for something that has no answer. It is also so if nobody knows the type of
    /// `let user = lib::check(key)?`, since the `user` could be a `false`.
    pub fn is_known(&self) -> bool {
        self.is_known
    }

    fn after(&self, facts: &Facts<'a>, stop: &dyn Fn(Code<'a>) -> bool) -> [After; 2] {
        let code = self.code;
        let stop = |node| stop(code.at(node));
        let after = code.order().and_then(|(order, _)| {
            order.after_if(&code.source().tree, code.place.node, facts, &stop)
        });
        after.unwrap_or_default()
    }
}

/// The `x` in `return x`, or the last value itself.
fn given_by(exit: Code<'_>) -> Code<'_> {
    match *exit.kind() {
        Kind::Return { value: Some(value) } => exit.at(value),
        _ => exit,
    }
}
