//! What runs after some code gave a certain answer.

mod case;
mod facts;
mod helper;
mod patterns;
mod unknown;

use std::cell::LazyCell;
use std::collections::HashSet;

use zeroday_ast::{Answer, ExitKind, Known, NodeId, Order};

use crate::{Code, Exit, Kind};
use case::{Case, cases_of};
use facts::Facts;
use unknown::{Questions, Unknown, closure_around};

/// How many variables that change we look at for one answer. Real code has a few.
const MAX_PLACES: usize = 50;

/// How far to follow what is in such a variable. This is once for a function, and not for each
/// answer.
const MAX_STEPS: usize = 5_000;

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
    /// It does not follow an answer into a field, a list, a macro of yours, a branch of `select!`, or
    /// a variable that something in the function can change, because it is `mut` or a
    /// `&mut Option<User>`. After `let mut ok = false; if verify(key) { ok = true; }`, both ways of an
    /// `if ok` can run, so it gives too many ways and not too few. [`AfterAnswer::is_known`] says so.
    /// For a check in a closure or an `async` block, this is only about the closure or the block. A
    /// release build does not have the check in a `debug_assert!`, so everything after that can run.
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
                let mut exit = Exit { code, kind };
                if exit.value().is_some_and(|value| facts.is_error(value)) {
                    exit.kind = ExitKind::Error;
                }
                exit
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
    ///   the project, we look into that one, but not into the ones that it calls. If one of those
    ///   gets the answer and can panic, it is not known
    /// - an answer in a field, a list, a tuple, a map, a `Cell`, an atomic or a variable that changes,
    ///   if something asks for it later, as in `if verify(key) { ok = true; }` and then
    ///   `if !ok { return Err(..); }`. After `x.ok = verify(key);`, an `x.is_bad()` asks for it too. The
    ///   `?` in `x.save()?` only does if your `save` makes an error itself, as with an `Err(..)`
    /// - an answer that picks another value, if something asks for that later, as in
    ///   `let role = if verify(key) { Role::Admin } else { Role::Guest };`
    /// - a future with a `map`, a `then` or the like, as in `verify(key).map(..).await`
    /// - an answer in a branch of `select!`, as another branch can be faster
    /// - an answer in a macro that can have a `return` in it, such as `deny!(ok)`, or in one of a
    ///   library that we do not know. It is known for `info!("{ok}")`, `assert!(ok)`, `try_join!`, and
    ///   for a `join!` with a pattern, as in `let (ok, user) = join!(..)`
    /// - an `async` function of yours that panics after a no, if something else gets its future, as
    ///   in `timeout(limit, must(ok)).await`
    pub fn is_known(&self) -> bool {
        self.is_known
            && !self.cases.iter().any(|facts| self.is_lost_in(facts))
            && !self.is_in_a_variable()
    }

    /// Whether something in the function asks for what somebody made of the answer, and we do not
    /// know what that is.
    fn is_lost_in(&self, facts: &Facts<'a>) -> bool {
        let questions = facts.questions_about_unknown();
        // For `fn f() -> bool`, the last value is no error, whatever it is.
        let can_fail = |code: Code| match *code.kind() {
            Kind::Function { result, .. } => {
                Some(result.is_some_and(|ty| is_error_type(code.at(ty))))
            }
            Kind::Closure { .. } => Some(true),
            _ => None,
        };
        let can_fail = || self.code.around().find_map(can_fail) == Some(true);
        let gives_error = || questions.exits.iter().any(|exit| exit.has_error) && can_fail();
        facts.is_unsure || facts.can_stop || questions.is_asked() || gives_error()
    }

    /// Whether a variable has the answer because only one of them changes it, as in
    /// `if verify(key) { ok = true; }`, and something asks for it later.
    fn is_in_a_variable(&self) -> bool {
        let Some((function, (order, _))) = self.code.function().zip(self.code.order()) else {
            return false;
        };
        let compared = function.compared();
        let Some(places) = compared.get().map(|all| all.places(function)) else {
            return false;
        };
        let tree = &function.source().tree;
        // Many functions change nothing, and then nobody has to follow the ways.
        let other = LazyCell::new(|| self.code.if_it_says(!self.yes));
        let mine = LazyCell::new(|| self.nodes_after());
        let others = LazyCell::new(|| other.nodes_after());
        // The answers that lead to some code. If only one of the sides can give them, the check
        // decides whether it runs. There can be a hundred of them for each line, so we look at each
        // answer once.
        let one_sided = LazyCell::new(|| {
            let is_impossible = |answer: Answer| {
                let sides = [&self.cases, &other.cases];
                sides.map(|cases| cases.iter().any(|facts| facts.can_be(answer))) != [true; 2]
            };
            let answers = order.answers().filter(|&(_, answer)| is_impossible(answer));
            order.passed(answers.map(|(point, _)| point))
        });
        let is_decided = |code: Code<'a>| {
            let mut before = one_sided.before(&order, tree, code.place.node);
            before.next().is_some()
        };
        let is_in_one = |code: &Code<'a>| {
            mine[0].contains(&code.place.node) != others[0].contains(&code.place.node)
        };
        let is_change = |code: &Code<'a>| is_in_one(code) && is_decided(*code);
        let mut seen = HashSet::new();
        let changes = places.changes(function).iter().filter(|change| {
            let runs = runs_with(function.at(change.at), self.code);
            !seen.contains(&change.number)
                && runs.iter().any(is_change)
                && seen.insert(change.number)
        });
        // Every check asks for its own inputs.
        let is_later = |code: &Code<'a>| {
            let [now, next_round] = &*mine;
            let node = code.place.node;
            !code.contains(self.code) && (now.contains(&node) || next_round.contains(&node))
        };
        let is_root = |code: &Code| Order::is_root(code.kind());
        let root = self.code.around().find(is_root).unwrap_or(function);
        changes.take(MAX_PLACES).any(|change| {
            let asked = places.asked(change, root, || {
                let target = function.at(change.target);
                let place = Unknown::in_place(target, true);
                let questions = Questions::default().up_to(MAX_STEPS, [place], self.code);
                let asked = questions.asked.iter().map(|code| code.place.node);
                (!questions.is_cut).then(|| asked.collect())
            });
            let Some(asked) = &*asked else {
                return true;
            };
            let mut asked = asked.iter().map(|&node| function.at(node));
            asked.any(|code| is_later(&code) && !is_decided(code))
        })
    }

    /// What runs after this answer, and what runs in the next round of a loop.
    fn nodes_after(&self) -> [HashSet<NodeId>; 2] {
        let mut found = [HashSet::new(), HashSet::new()];
        for facts in &self.cases {
            for (found, after) in found.iter_mut().zip(facts.ways(&|_| false)) {
                found.extend(after.nodes);
            }
        }
        found
    }
}

/// Whether a value of this type can be an error. We only know some that never are.
fn is_error_type(ty: Code) -> bool {
    let is_list = matches!(
        ty.kind(),
        Kind::Other {
            name: "array_type" | "tuple_type",
            ..
        }
    );
    !is_list && !matches!(ty.name(), "bool" | "Option")
}

/// Where some code runs in the function or closure of the check. For code in another closure, as in
/// `let mut set = || ok = true;`, that is each `set()`, or the call that gets the closure.
fn runs_with<'a>(code: Code<'a>, check: Code<'a>) -> Vec<Code<'a>> {
    let Some(closure) = closure_around(code, check) else {
        return vec![code];
    };
    let Some(parent) = closure.parent() else {
        return Vec::new();
    };
    let is_call = |code: &Code| matches!(code.kind(), Kind::Call { .. });
    match parent.kind() {
        Kind::Let { .. } => {
            let uses = parent.variable_uses().into_iter();
            let uses = uses.map(|used| used.parent().filter(is_call).unwrap_or(used));
            uses.collect()
        }
        _ => vec![parent],
    }
}
