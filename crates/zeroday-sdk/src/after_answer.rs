//! What runs after some code gave a certain answer.

mod case;
mod facts;
mod helper;
mod patterns;
mod unknown;

use std::cell::LazyCell;
use std::collections::HashSet;

use zeroday_ast::{Answer, ExitKind, Known, NodeId};

use crate::{Code, Exit, Kind};
use case::{Case, cases_of};
use facts::{Facts, given_by};
use unknown::{Asked, Unknown};

/// How many changes of variables we look at for one answer. Real code has a few.
const MAX_CHANGES: usize = 50;

/// What can run once some code said yes, or once it said no. See [`Code::if_it_says`].
pub struct AfterAnswer<'a> {
    code: Code<'a>,
    /// One for each value that means this answer, such as `Err(..)` and `Ok(false)` for a no.
    cases: Vec<Facts<'a>>,
    /// Whether this is about a yes.
    yes: bool,
    /// Whether the type of the check says what this answer looks like.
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
    ///         let exits = no.exits_without(|code| code == *check);
    ///         no.is_known() && exits.iter().any(Exit::ends_well)
    ///     };
    ///     let mut checks = cx.calls("crate::auth::verify");
    ///     checks.retain(goes_on);
    ///     checks
    /// }
    /// ```
    ///
    /// The `|code| code == *check` is for a check in a loop, such as
    /// `for key in keys { if verify(key) { return Ok(()); } } Err(Denied)`. After a no, the next round
    /// can say yes, and that `Ok(())` is fine.
    ///
    /// Ask the check itself, and not its `?` or `.await`. As for [`Code::is_allowed_by`], a yes is
    /// `true`, `Ok` or `Some`, and `Ok(true)` if there is a `bool` in it. Everything else is a no.
    /// So for a `Result<bool, Error>`, a `verify(key)?;` goes on after a no. You can also ask a
    /// condition such as `a == b` or `let Some(x) = y`, and the `code` of a
    /// [`Condition`](crate::Condition).
    ///
    /// It follows the answer through `?`, `!`, `&&`, `match` and its guards, `matches!`, `assert!`,
    /// `let .. else`, `let ok = verify(key);` and methods such as `is_ok` and `unwrap_or`. In a
    /// `match`, it also knows that `None` does not come after the guard of a `Some(..)`. If a
    /// function of the project gets the answer, as in `ensure(ok)?` or `verify(key).or_deny()?`, it
    /// looks what that one gives for a yes and for a no.
    ///
    /// It does not follow an answer into a field, a branch of `select!`, or a variable that something
    /// in the function can change, because it is `mut` or a `&mut Option<User>`. After
    /// `let mut ok = false; if verify(key) { ok = true; }`, both ways of an `if ok` can run, so it
    /// gives too many ways and not too few. [`AfterAnswer::is_known`] says so. For a check in a
    /// closure, this is only about the closure. A release build does not have the check in a
    /// `debug_assert!`, so everything after that can run.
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
        let cases = cases.map(|case| Facts::after(self, case, &before, helper::made_by));
        AfterAnswer {
            code: self,
            cases: cases.collect(),
            yes,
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
    /// for an `Err`. For a `false` or a `None`, it is a normal end, and then the caller has to look
    /// at it. Only a `find(key)?` that gives a `None` is an error here too.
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
            let [now, later] = facts.ways(&wanted);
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
        let ways = self.cases.iter().flat_map(|facts| facts.ways(&stop));
        let mut nodes: Vec<_> = ways.flat_map(|after| after.nodes).collect();
        nodes.sort_unstable();
        nodes.dedup();
        self.code.sorted(nodes)
    }

    /// Whether we know what this answer looks like, and what the function does with it. If not, the
    /// lists can have ways that only another answer has. Then a rule can leave it out or tell the
    /// reader about it. That is so for
    ///
    /// - an `enum` of yours such as `Verdict::Denied`, also in an `Ok`, and a `(bool, String)`
    /// - a struct of yours with a `bool` or such an `enum` in it, as in `struct Decision { allowed: bool }`
    /// - a `lib::check(key)?;` where nobody knows the type, since there could be a `false` in the `Ok`
    /// - something that has no answer
    /// - an answer that goes into a function that nobody knows, if the way after it depends on what
    ///   comes out. So it is known for `log(ok);`, but not for `lib::ensure(ok)?`. For a function of
    ///   the project, we look into that one, but not into the ones that it calls
    /// - an answer in a field or a variable that changes, if something asks for it later, as in
    ///   `if verify(key) { ok = true; }` and then `if !ok { return Err(..); }`
    pub fn is_known(&self) -> bool {
        self.is_known
            && !self.cases.iter().any(|facts| self.is_lost_in(facts))
            && !self.is_in_a_variable()
    }

    /// Whether something in the function asks for what somebody made of the answer, and we do not
    /// know what that is.
    fn is_lost_in(&self, facts: &Facts<'a>) -> bool {
        let asked = facts.asked_about_unknown();
        // For `fn f() -> bool`, the last value is no error, whatever it is.
        let can_fail = |code: Code| match *code.kind() {
            Kind::Function { result, .. } => {
                Some(result.is_some_and(|ty| !matches!(code.at(ty).name(), "bool" | "Option")))
            }
            Kind::Closure { .. } => Some(true),
            _ => None,
        };
        let can_fail = || self.code.around().find_map(can_fail) == Some(true);
        !asked.questions.is_empty() || asked.exits.iter().any(|exit| exit.has_error) && can_fail()
    }

    /// Whether a variable has the answer because only one of them changes it, as in
    /// `if verify(key) { ok = true; }`, and something asks for it later.
    fn is_in_a_variable(&self) -> bool {
        // Many functions change nothing, and then nobody has to follow the ways.
        let sides = LazyCell::new(|| [self.yes, !self.yes].map(|yes| self.code.if_it_says(yes)));
        let nodes = LazyCell::new(|| {
            sides.each_ref().map(|side| -> HashSet<NodeId> {
                let ways = side.cases.iter().map(|facts| facts.ways(&|_| false));
                ways.flat_map(|[now, _]| now.nodes).collect()
            })
        });
        // The answers that lead to some code. If only one of the sides can give them, the check
        // decides whether it runs.
        let is_decided = |code: Code<'a>| {
            let is_impossible = |answer: Answer| {
                let mut sides = sides.iter();
                sides.any(|side| !side.cases.iter().any(|facts| facts.can_be(answer)))
            };
            code.answers_before().into_iter().any(is_impossible)
        };
        let is_in_one = |code: Code| {
            let [one, other] = nodes.each_ref().map(|all| all.contains(&code.place.node));
            one != other
        };
        let function = self.code.function().into_iter();
        let changes = function.flat_map(|function| function.changes_inside(is_in_one));
        changes.take(MAX_CHANGES).any(|change| {
            is_decided(change.at) && {
                let uses = change.uses().into_iter();
                let asked = Asked::about(uses.map(Unknown::from));
                asked.questions.into_iter().any(|code| !is_decided(code))
            }
        })
    }
}
