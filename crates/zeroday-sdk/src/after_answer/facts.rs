//! What the answer of a check says about the code after it.

use std::collections::{HashMap, HashSet};

use zeroday_ast::{After, Answer, ExitKind, Gives, Known, NodeId, Waits, ends, gives, waits};

use super::case::{Case, Inside};
use super::helper::{Made, without_a_look};
use super::patterns::{asked_by, case_of, case_without, fits, options};
use super::unknown::{Questions, Unknown, closure_around};
use crate::error_end::{How, Run, Spot};
use crate::macro_checks::Checked;
use crate::{Code, Kind, Literal};

/// So that strange code does not take forever. After that, more ways are possible.
const MAX_FACTS: usize = 2_000;

/// How many answers from before the check we look at. The last ones matter most, such as the
/// pattern in front of a guard.
const MAX_BEFORE: usize = 100;

/// How many functions of the project we look into for one answer.
const MAX_HELPERS: usize = 20;

/// How much of a value we look at to find out whether it depends on something.
const MAX_PARTS: usize = 50;

/// What a call gives if one of its inputs is this. `None` if nobody knows.
pub(super) type Helper = for<'a> fn(Code<'a>, Code<'a>, Case<'a>) -> Option<Made<'a>>;

/// What is known about values after a check gave one. This is so in every line that runs later, up
/// to the next round of a loop around the check. There, all of it is asked again.
pub(super) struct Facts<'a> {
    check: Code<'a>,
    /// The check and everything around it. If one of these has a value, the check ran to get it.
    ran: HashSet<Code<'a>>,
    values: HashMap<Code<'a>, Case<'a>>,
    /// Each `x.unwrap()` where `x` is an error.
    panics: HashSet<NodeId>,
    /// What the answer goes into, if we do not know what comes out.
    unknown: Vec<Unknown<'a>>,
    /// Whether somebody gets the answer that can end the function, and we do not know when.
    pub is_unsure: bool,
    /// Whether a function gets the answer that can panic, and we do not know when.
    pub can_stop: bool,
    helper: Helper,
    helpers_left: usize,
    pub asked: Asked,
}

/// What the code asks about the answer. This says what it is if nobody knows the type.
#[derive(Default)]
pub(super) struct Asked {
    /// How many `Ok(..)` or `Some(..)` somebody takes away from it.
    pub good: usize,
    /// In how many of those somebody asks for a `true` or `false`.
    pub bool_in: Option<usize>,
    /// The same for something that no `bool` has, such as a field.
    pub others_in: HashSet<usize>,
}

/// Something that we found out.
struct Fact<'a> {
    /// A value, or a pattern that gets it.
    code: Code<'a>,
    case: Case<'a>,
    /// How many `Ok(..)` of the answer are gone. `None` if this is not a part of the answer.
    inside: Option<usize>,
    /// Whether the check says this, and not something that ran before it.
    is_from_check: bool,
}

impl Asked {
    /// Somebody wants to know if it is an `Ok` or `Some`.
    fn for_good(&mut self, inside: Option<usize>) {
        self.good = self.good.max(inside.map_or(0, |inside| inside + 1));
    }

    fn for_bool(&mut self, inside: Option<usize>) {
        self.bool_in = self.bool_in.max(inside);
    }

    fn by_pattern(&mut self, pattern: Code, inside: Option<usize>) {
        match (pattern.is_for_good(), pattern.kind()) {
            (Some(_), _) => self.for_good(inside),
            (_, Kind::Literal(Literal::Bool)) => self.for_bool(inside),
            (_, Kind::Literal(_) | Kind::Path { .. } | Kind::Pattern { path: Some(_), .. }) => {
                self.others_in.extend(inside);
            }
            _ => {}
        }
    }
}

impl<'a> Fact<'a> {
    /// Something that follows from this one, and is not a part of the answer any more.
    fn about(code: Code<'a>, case: Case<'a>) -> Self {
        Fact {
            code,
            case,
            inside: None,
            is_from_check: false,
        }
    }
}

impl<'a> Facts<'a> {
    /// `before` has the answers that are needed to get to the check.
    pub fn after(check: Code<'a>, case: Case<'a>, before: &[Answer], helper: Helper) -> Self {
        let is_part = |code: &Code| !matches!(code.kind(), Kind::Function { .. });
        let around = check.around().take_while(is_part);
        let mut facts = Facts {
            check,
            ran: std::iter::once(check).chain(around).collect(),
            values: HashMap::new(),
            panics: HashSet::new(),
            unknown: Vec::new(),
            is_unsure: false,
            can_stop: false,
            helper,
            helpers_left: MAX_HELPERS,
            asked: Asked::default(),
        };
        let start = Fact {
            code: check,
            case,
            inside: Some(0),
            is_from_check: true,
        };
        let before = &before[before.len().saturating_sub(MAX_BEFORE)..];
        let known = before.iter().flat_map(|&answer| known_from(check, answer));
        let is = case.as_bool().filter(|_| asked_by(check).is_some());
        let own = is.map(|is| known_from(check, Answer::new(check.place.node, is)));
        let known = known.chain(own.into_iter().flatten());
        // The last one is the first to look at.
        let mut todo: Vec<Fact> = known.collect();
        todo.push(start);
        let mut variables = HashSet::new();
        let mut same = Vec::new();
        for fact in todo.iter().rev() {
            let name = check.source().names.variable(name_of(fact.code).place.node);
            let is_new = name.is_some_and(|name| variables.insert(name));
            if is_new && (is.is_none() || fact.code != check) {
                let uses = uses_of(fact.code).into_iter();
                same.extend(uses.map(|code| Fact { code, ..*fact }));
            }
        }
        todo.splice(0..0, same);
        while let Some(fact) = todo.pop()
            && facts.values.len() < MAX_FACTS
        {
            let count = todo.len();
            let is_from_check = fact.is_from_check;
            facts.learn(fact, &mut todo);
            for new in &mut todo[count..] {
                new.is_from_check = is_from_check;
            }
        }
        facts
    }

    /// Whether we know something about this code because of the check.
    pub fn is_about(&self, code: Code<'a>) -> bool {
        self.values.get(&code).is_some_and(|case| case.is_known())
    }

    /// Whether it depends on the answer if this code runs.
    pub fn decides(&self, code: Code<'a>) -> bool {
        let mut answers = code.answers_before().into_iter();
        answers.any(|answer| self.says(answer).is_some())
    }

    /// Who asks for something that depends on the answer, if we do not know how.
    pub fn questions_about_unknown(&self) -> Questions<'a> {
        let mut questions = Questions::about(self.unknown.iter().copied(), self.check);
        if !questions.asked.is_empty() {
            // After `if !ok { return; }`, an `x.save()?` does not run for a no.
            let ways = self.ways(&|_| false).into_iter();
            let after = ways.flat_map(|after| after.nodes).collect();
            let asked = &mut questions.asked;
            asked.retain(|code| code.can_run_after(self.check, &after));
        }
        questions
    }

    /// What can run after the check, until `stop` says yes. The second part is for the next round
    /// of a loop, where nothing is known any more.
    pub fn ways(&self, stop: &dyn Fn(Code<'a>) -> bool) -> [After; 2] {
        let check = self.check;
        let stop = |node| stop(check.at(node));
        let after = check.order().and_then(|(order, _)| {
            order.after_if(&check.source().tree, check.place.node, self, &stop)
        });
        after.unwrap_or_default()
    }

    pub fn is_error(&self, code: Code<'a>) -> bool {
        self.value_of(code).is_error()
    }

    /// What is known about a value, also if it is written in the code.
    pub fn value_of(&self, code: Code<'a>) -> Case<'a> {
        if let Some(&case) = self.values.get(&code) {
            return case;
        }
        let (case, content) = Case::written(code);
        match (case.inside, self.values.get(&content)) {
            (Inside::Unknown, Some(known)) => known.in_good(case.good),
            _ => case,
        }
    }

    fn learn(&mut self, fact: Fact<'a>, todo: &mut Vec<Fact<'a>>) {
        let Fact {
            code, case, inside, ..
        } = fact;
        if self.values.contains_key(&code) {
            return;
        }
        self.values.insert(code, case);
        if fact.is_from_check && case.is_known() {
            let is_used = matches!(code.kind(), Kind::Path { .. });
            let closure = closure_around(code, self.check).filter(|_| is_used);
            let closure = closure.map(Unknown::from);
            self.unknown
                .extend(kept_in(code).into_iter().chain(closure));
        }
        // If somebody asks for a pattern, this is about whether it fits.
        if is_pattern(code) && code != self.check {
            todo.extend(self.taken_apart(fact));
            return;
        }
        let Some(parent) = code.parent() else {
            return;
        };
        let is_it = |node: NodeId| parent.at(node) == code;
        let same = Fact {
            code: parent,
            ..fact
        };
        match *parent.kind() {
            Kind::OrReturn { .. } => {
                self.asked.for_good(inside);
                todo.extend(content(&fact, parent));
            }
            Kind::Unary { op, .. } if parent.text_of(op) == "!" => {
                self.asked.for_bool(inside);
                let is = case.as_bool().map(|is| Case::is(!is));
                todo.extend(is.map(|is| Fact::about(parent, is)));
            }
            Kind::Binary { op, left, right } => {
                let other = parent.at(if is_it(left) { right } else { left });
                let is = self.with_other(parent.text_of(op), &fact, other);
                todo.extend(is.map(|is| Fact::about(parent, Case::is(is))));
            }
            Kind::MethodCall { receiver, .. } if is_it(receiver) => {
                todo.extend(self.by_method(&fact, parent));
            }
            Kind::Call { ref args, .. } if parent.is_for_good() == Some(true) => {
                if args.len() == 1 {
                    todo.push(Fact::about(parent, case.in_good(1)));
                }
            }
            Kind::Field { .. } | Kind::Index { .. } => self.asked.others_in.extend(inside),
            Kind::While { condition, .. } if is_it(condition) => self.asked.for_bool(inside),
            Kind::If { condition, .. } if is_it(condition) => {
                self.asked.for_bool(inside);
                todo.extend(self.by_branches(&fact, parent));
            }
            Kind::If { .. } => todo.extend(self.by_branches(&fact, parent)),
            Kind::Arm { guard, .. } => {
                if guard.is_some_and(is_it) {
                    self.asked.for_bool(inside);
                }
                let around = parent.parent();
                todo.extend(around.and_then(|code| self.by_branches(&fact, code)));
            }
            Kind::Block {
                label: None, value, ..
            } if value.is_some_and(is_it) => todo.push(same),
            Kind::Other { name: "unsafe", .. } => todo.push(same),
            Kind::Macro { .. } => todo.extend(self.by_macro(&fact, parent)),
            // `let ok; ok = check();`
            Kind::Assign {
                target, op: None, ..
            } if self.ran.contains(&code) => {
                let uses = uses_of(parent.at(target)).into_iter();
                todo.extend(uses.map(|code| Fact { code, ..fact }));
            }
            Kind::List { .. }
            | Kind::Let { .. }
            | Kind::LetCondition { .. }
            | Kind::Match { .. } => todo.extend(self.by_patterns(&fact)),
            _ if parent.unwrapped_once() == Some(code) => todo.push(same),
            _ if is_same_future(code, parent) => todo.push(same),
            Kind::Call { .. } | Kind::MethodCall { .. } => {
                todo.extend(self.by_function(&fact, parent));
            }
            _ => {}
        }
    }

    /// What a function gives that gets the answer, if we know all of it.
    fn by_function(&mut self, fact: &Fact<'a>, call: Code<'a>) -> Option<Fact<'a>> {
        let &Fact { code, case, .. } = fact;
        if !case.is_known() {
            return None;
        }
        let is_left = self.helpers_left > 0;
        self.helpers_left = self.helpers_left.saturating_sub(1);
        let helper = match is_left {
            true => self.helper,
            false => without_a_look,
        };
        match helper(call, code, case) {
            Some(Made::Is(case)) => return Some(Fact::about(call, case)),
            Some(Made::Panics) => self.panics_in(fact, call),
            Some(Made::Unsure) => {
                self.can_stop |= fact.is_from_check;
                self.note_unknown(fact, call, true);
            }
            Some(Made::Anything) => {}
            // In `db.save(is_valid)?`, the `?` is about the database.
            None => {
                let is_input = matches!(call.kind(), Kind::MethodCall { .. });
                let is_input = is_input && call.receiver() != Some(code);
                let has_error = !is_input || case.is_good().is_some();
                self.note_unknown(fact, call, has_error);
                let kept = call.can_keep(code).into_iter();
                // The `?` in `save(&mut db, is_valid); db.close()?` is about the database too.
                let has_error = case.is_good().is_some();
                let kept = kept.map(|code| Unknown::in_place(code, has_error));
                self.unknown.extend(kept.filter(|_| fact.is_from_check));
            }
        }
        None
    }

    /// A call panics because of the answer. If it gives a future, that is where somebody waits for it.
    fn panics_in(&mut self, fact: &Fact<'a>, call: Code<'a>) {
        let end = call.error_end(false);
        let is_here = |run: &Run| run.how == How::Here;
        let spots = end.runs.iter().filter(|run| is_here(run));
        let spots: Vec<Option<Spot>> = spots.map(|run| run.at).collect();
        let is_sure = |spot: &Option<Spot<'a>>| spot.is_some_and(|spot| spot.is_behind(&[call]));
        if !end.is_lost
            && !spots.is_empty()
            && end.runs.len() == spots.len()
            && spots.iter().all(is_sure)
        {
            let nodes = spots.into_iter().flatten().map(|spot| spot.code.place.node);
            self.panics.extend(nodes);
            return;
        }
        // The error of a task can say that it did panic.
        self.note_unknown(fact, call, true);
        let is_elsewhere = end.runs.iter().all(|run| run.how == How::Elsewhere);
        self.is_unsure |= fact.is_from_check && (end.is_lost || !is_elsewhere);
    }

    fn note_unknown(&mut self, fact: &Fact<'a>, code: Code<'a>, has_error: bool) {
        if fact.is_from_check {
            self.unknown.push(Unknown {
                has_error,
                ..Unknown::from(code)
            });
        }
    }

    /// What a macro gives that gets the answer.
    fn by_macro(&mut self, fact: &Fact<'a>, call: Code<'a>) -> Vec<Fact<'a>> {
        let case = fact.case;
        let name = call.library_macro();
        match name {
            Some("dbg") => {
                return vec![Fact {
                    code: call,
                    ..*fact
                }];
            }
            Some("join") => return self.by_patterns(fact),
            Some("try_join") if case.is_good() == Some(false) => {
                return vec![Fact::about(call, Case::ERR)];
            }
            _ => {}
        }
        if !case.is_known() {
            return Vec::new();
        }
        match name {
            // These ask for it themselves.
            _ if ends(call.project(), call.place).is_some() => {}
            Some("ready" | "smallvec" | "vec") => self.note_unknown(fact, call, true),
            Some("try_join" | "write" | "writeln") => self.note_unknown(fact, call, false),
            Some(name) if call.only_looks() || name.ends_with("_span") => {
                self.note_unknown(fact, call, false);
            }
            // It can have a `return` in it. For one of the project, we know that.
            _ => {
                let is_own = !call.project().macros(call.name()).is_empty();
                let can_leave = !is_own || !call.ways_out().is_empty();
                self.is_unsure |= fact.is_from_check && can_leave;
                self.note_unknown(fact, call, true);
            }
        }
        Vec::new()
    }

    /// What the parts of a pattern are, and the variables that it creates.
    fn taken_apart(&self, fact: Fact<'a>) -> Vec<Fact<'a>> {
        let pattern = fact.code;
        match *pattern.kind() {
            Kind::Binding { inner, .. } => {
                let inner = inner.map(|inner| pattern.at(inner));
                let uses = uses_of(pattern).into_iter().chain(inner);
                uses.map(|code| Fact { code, ..fact }).collect()
            }
            Kind::Pattern { ref parts, .. }
                if pattern.is_for_good() == Some(true) && parts.len() == 1 =>
            {
                Vec::from_iter(content(&fact, pattern.at(parts[0])))
            }
            _ => Vec::new(),
        }
    }

    /// What a method gives.
    fn by_method(&mut self, fact: &Fact<'a>, call: Code<'a>) -> Option<Fact<'a>> {
        if !call.sure_targets().is_empty() {
            return self.by_function(fact, call);
        }
        let made = self.by_known_method(fact, call);
        // The closure in `verify(key).and_then(|ok| ..)` gets the `false` of an `Ok(false)`.
        let has_more = |case: Case| case.is_good() == Some(true) && case != Case::GOOD;
        let is_lost = made
            .as_ref()
            .is_none_or(|made| made.case.is_good() == Some(true) && !has_more(made.case));
        if is_lost && has_more(fact.case) && call.name() != "and" {
            self.note_unknown(fact, call, made.is_none());
        }
        // `found.map_or(Role::Guest, |user| user.role)`
        let is_other = matches!(
            call.name(),
            "map_or" | "map_or_else" | "unwrap_or" | "unwrap_or_default" | "unwrap_or_else"
        );
        let is_unknown = made.as_ref().is_none_or(|made| !made.case.is_known());
        if is_other && is_unknown && fact.case.is_good() == Some(false) {
            let is_other = |other: Code<'a>| {
                is_fixed(other.body().unwrap_or(other)) && !can_leave_early(other)
            };
            if call.arg(0).is_none_or(is_other) {
                self.note_unknown(fact, call, false);
            }
        }
        made
    }

    /// What a method of a library gives.
    fn by_known_method(&mut self, fact: &Fact<'a>, call: Code<'a>) -> Option<Fact<'a>> {
        let &Fact {
            code, case, inside, ..
        } = fact;
        let name = call.name();
        if is_same_future(code, call) {
            return Some(Fact {
                code: call,
                ..*fact
            });
        }
        // The closures in its `map` and `then` get what it gives later.
        if is_future(code) {
            self.note_unknown(fact, call, true);
            return None;
        }
        let is_good = case.is_good();
        let is = |is: Option<bool>| Some(Fact::about(call, Case::is(is?)));
        // The closure in `is_ok_and(|ok| ok)` gives what it gets.
        let gives_content = || {
            let closure = call.args().last()?.body()?;
            let is_input = matches!(closure.kind(), Kind::Path { .. });
            let is_input = is_input && closure.created_by()?.parent()? == closure.parent()?;
            content(fact, call).filter(|_| is_input)
        };
        let same = Fact {
            code: call,
            ..*fact
        };
        match name {
            "then" | "then_some" => {
                self.asked.for_bool(inside);
                let case = if case.as_bool()? {
                    Case::GOOD
                } else {
                    Case::NONE
                };
                return Some(Fact::about(call, case));
            }
            "is_ok" | "is_some" | "is_err" | "is_none" | "is_ok_and" | "is_some_and"
            | "is_none_or" | "map_or" | "map_or_else" | "map" | "and" | "and_then" | "err"
            | "or" | "or_else" | "filter" | "unwrap_err" | "expect_err" => {
                self.asked.for_good(inside);
            }
            _ => match gives(name) {
                Some(Gives::Same | Gives::Around | Gives::Itself) => return Some(same),
                Some(Gives::OtherError | Gives::Inside | Gives::InsideOr) => {
                    self.asked.for_good(inside);
                }
                _ => {
                    self.asked.others_in.extend(inside);
                    return self.by_function(fact, call);
                }
            },
        }
        match (name, is_good) {
            ("is_ok" | "is_some", _) => is(is_good),
            ("is_err" | "is_none", _) => is(is_good.map(|is_good| !is_good)),
            ("is_ok_and" | "is_some_and", Some(false)) => is(Some(false)),
            ("is_none_or", Some(false)) => is(Some(true)),
            ("is_ok_and" | "is_some_and" | "is_none_or" | "map_or" | "map_or_else", Some(true)) => {
                gives_content()
            }
            ("unwrap_or_else", Some(false)) if call.arg(0).is_some_and(Code::never_comes_back) => {
                self.panics.insert(call.place.node);
                None
            }
            (
                "map_or" | "map_or_else" | "or" | "or_else" | "unwrap_or" | "unwrap_or_else",
                Some(false),
            ) => self.with_other_value(fact, call),
            ("map" | "and" | "and_then" | "filter", Some(false)) => Some(same),
            ("map", Some(true)) => Some(Fact::about(call, Case::GOOD)),
            ("err", is_good) => {
                let case = if is_good? { Case::NONE } else { Case::GOOD };
                Some(Fact::about(call, case))
            }
            ("or" | "or_else", Some(true)) => Some(same),
            ("unwrap_or_default", Some(false)) => {
                // Only a `bool` gives a `false` here.
                let ty = call.type_of();
                let is_bool = ty.is_some_and(|ty| ty.names().any(|name| name == "bool"));
                is(is_bool.then_some(false))
            }
            ("expect" | "unwrap", Some(false)) | ("expect_err" | "unwrap_err", Some(true)) => {
                self.panics.insert(call.place.node);
                None
            }
            (name, _) => match gives(name)? {
                Gives::OtherError if is_good == Some(false) => Some(Fact {
                    case: if name == "ok" { Case::NONE } else { Case::ERR },
                    ..same
                }),
                Gives::OtherError => Some(same),
                Gives::Inside | Gives::InsideOr => content(fact, call),
                _ => None,
            },
        }
    }

    /// What `value.unwrap_or(false)`, `value.or_else(|e| Err(e))` and the like give after a no.
    fn with_other_value(&mut self, fact: &Fact<'a>, call: Code<'a>) -> Option<Fact<'a>> {
        let other = call.arg(0)?;
        if other.always_fails() {
            return Some(Fact::about(call, Case::ERR));
        }
        if can_leave_early(other) {
            return None;
        }
        let case = self.value_of(other.body().unwrap_or(other));
        if !case.is_known() {
            // In `check().or_else(|e| convert(e))?`, the error can come from the answer.
            let has_error = other.body().is_some() || call.name() == "or_else";
            self.note_unknown(fact, call, has_error);
        }
        Some(Fact::about(call, case))
    }

    /// What `a && b` or `a == b` gives if this is one of its sides.
    fn with_other(&mut self, op: &str, fact: &Fact<'a>, other: Code<'a>) -> Option<bool> {
        let &Fact { case, inside, .. } = fact;
        let is_and = match op {
            "&&" => true,
            "||" => false,
            "==" | "!=" => {
                let wanted = self.value_of(other);
                if wanted.is_good().is_some() {
                    self.asked.for_good(inside);
                } else if wanted.as_bool().is_some() {
                    self.asked.for_bool(inside);
                }
                return case.is_same(wanted).map(|is| is == (op == "=="));
            }
            _ => return None,
        };
        self.asked.for_bool(inside);
        let is = case.as_bool()?;
        // A check on the right side only ran because of what the left side said, and that is one of
        // the values too.
        (is != is_and || self.value_of(other).as_bool() == Some(is_and)).then_some(is)
    }

    /// What an `if` or a `match` gives, if we know which branch runs. For the `match` in
    /// `matches!(x, Some(_))`, that is whether it fits.
    fn by_branches(&mut self, fact: &Fact<'a>, code: Code<'a>) -> Option<Fact<'a>> {
        if let Kind::Match { on, ref arms } = *code.kind() {
            let is_test = |around: &Code| {
                matches!(around.kind(), Kind::Macro { .. }) && around.name().ends_with("matches")
            };
            if let Some(test) = code.parent().filter(is_test) {
                let is = self.runs(code.at(on), code.at(*arms.first()?))?;
                return Some(Fact::about(test, Case::is(is)));
            }
        }
        let branch = self.branch_of(code);
        let case = branch.map_or(Case::UNKNOWN, |branch| self.value_of(branch));
        if case.good > 0 || !matches!(case.inside, Inside::Unknown) {
            return Some(Fact::about(code, case));
        }
        // In `let role = if ok { Role::Admin } else { Role::Guest }`, the answer is in the role.
        let branches = branches_of(code);
        let has_answer = branches.contains(&fact.code);
        let is_open = has_answer || branches.into_iter().any(is_fixed);
        if is_open && fact.case.is_known() {
            let has_error = has_answer && fact.case.is_good().is_some();
            self.note_unknown(fact, code, has_error);
        }
        None
    }

    /// Which branch of an `if` or `match` runs, if we know that.
    fn branch_of(&self, code: Code<'a>) -> Option<Code<'a>> {
        let ran = |branch: &Code<'a>| self.ran.contains(branch);
        match *code.kind() {
            Kind::If {
                condition,
                then,
                otherwise,
            } => {
                let [condition, then] = [condition, then].map(|part| code.at(part));
                let otherwise = code.at(otherwise?);
                match self.value_of(condition).as_bool() {
                    Some(true) => Some(then),
                    Some(false) => Some(otherwise),
                    None => [then, otherwise].into_iter().find(ran),
                }
            }
            Kind::Match { on, ref arms } => {
                if let Some(body) = branches_of(code).into_iter().find(ran) {
                    return Some(body);
                }
                let on = code.at(on);
                let mut arms = arms.iter().map(|&arm| (arm, self.runs(on, code.at(arm))));
                match arms.find(|(_, runs)| *runs != Some(false))? {
                    (arm, Some(true)) => code.at(arm).body(),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Whether an arm runs if none before it does.
    fn runs(&self, on: Code<'a>, arm: Code<'a>) -> Option<bool> {
        let Kind::Arm { pattern, guard, .. } = *arm.kind() else {
            return None;
        };
        // Another build does not have it.
        if arm.source().tree.is_conditional(arm.place.node) {
            return None;
        }
        let guard = guard.map(|guard| arm.at(guard));
        // The guard only ran if the pattern did fit.
        let fits = match guard.is_some_and(|guard| self.ran.contains(&guard)) {
            true => Some(true),
            false => self.fits(arm.at(pattern), on),
        };
        let says = guard.map_or(Some(true), |guard| self.value_of(guard).as_bool());
        match (fits, says) {
            (Some(false), _) | (_, Some(false)) => Some(false),
            (Some(true), Some(true)) => Some(true),
            _ => None,
        }
    }

    /// Whether a value fits to a pattern, also for `(true, _)` and a `(check(), x)`.
    fn fits(&self, pattern: Code<'a>, value: Code<'a>) -> Option<bool> {
        let Some(items) = items_of(value) else {
            return fits(pattern, self.value_of(value));
        };
        let mut answer = Some(false);
        for option in options(pattern) {
            let mut all = Some(true);
            for (number, &item) in items.iter().enumerate() {
                let part = option.part_for((number, items.len()));
                // A `..` takes everything, and so does a variable.
                let is_rest = matches!(
                    option.kind(),
                    Kind::Pattern { path: None, .. } | Kind::Binding { inner: None, .. }
                );
                let fits = match part {
                    Some(part) => fits(part, self.value_of(value.at(item))),
                    None => is_rest.then_some(true),
                };
                match fits {
                    Some(true) => {}
                    Some(false) => {
                        all = Some(false);
                        break;
                    }
                    None => all = None,
                }
            }
            match all {
                Some(true) => return Some(true),
                Some(false) => {}
                None => answer = None,
            }
        }
        answer
    }

    /// What follows from a value that a `let` or a `match` looks at.
    fn by_patterns(&mut self, fact: &Fact<'a>) -> Vec<Fact<'a>> {
        let list = fact.code.parent().filter(|&list| items_of(list).is_some());
        let list = list.filter(|_| fact.case.is_known());
        let Some(places) = patterns_for(fact.code) else {
            // `let all = [check(), other()];`
            list.into_iter()
                .for_each(|list| self.note_unknown(fact, list, true));
            return Vec::new();
        };
        let mut found = Vec::new();
        for pattern in places.patterns {
            let all = options(pattern);
            let is_variable = |option: &Code| matches!(option.kind(), Kind::Binding { .. });
            if let Some(list) = list.filter(|_| all.iter().any(is_variable)) {
                self.note_unknown(fact, list, true);
            }
            let parts = all.into_iter().filter_map(|option| match places.item {
                Some(item) => option.part_for(item),
                None => Some(option),
            });
            for part in parts {
                self.asked.by_pattern(part, fact.inside);
                found.push(Fact {
                    code: part,
                    ..*fact
                });
            }
        }
        let by = places.by;
        // Another branch of a `select!` can win, and nobody knows which one.
        let mut around = by.around().take(2);
        let is_branch = around.any(Code::is_select);
        self.is_unsure |= fact.is_from_check && fact.case.is_known() && is_branch;
        let is = match *by.kind() {
            Kind::LetCondition { pattern, value } => self.fits(by.at(pattern), by.at(value)),
            _ => None,
        };
        found.extend(is.map(|is| Fact::about(by, Case::is(is))));
        found.extend(self.by_branches(fact, by));
        found
    }

    /// The answer to a question, if it is clear.
    fn says(&self, answer: Answer) -> Option<bool> {
        let question = self.check.at(answer.question);
        if answer.only_no_error {
            let Kind::OrReturn { value } = *question.kind() else {
                return None;
            };
            return self.value_of(question.at(value)).is_good();
        }
        let asked = asked_by(question);
        let is_check = question == self.check;
        // The value of a `false` in a `match` is what it has to fit, and not whether it does.
        if let Some((pattern, value)) =
            asked.filter(|(pattern, _)| *pattern == question && !is_check)
        {
            return self.fits(pattern, value);
        }
        if let Some(is) = self.values.get(&question).and_then(|case| case.as_bool()) {
            return Some(is);
        }
        if let Some((pattern, value)) = asked {
            return self.fits(pattern, value);
        }
        // `assert_eq!(check(), true)`
        let (sides, is_same) = match question.compared_by_macro()? {
            Checked::Equal(sides) => (sides, true),
            Checked::NotEqual(sides) => (sides, false),
            Checked::Value(_) => return None,
        };
        let [one, other] = sides.map(|side| self.value_of(side));
        one.is_same(other).map(|is| is == is_same)
    }
}

impl Known for Facts<'_> {
    fn can_be(&self, answer: Answer) -> bool {
        self.says(answer).is_none_or(|is| is == answer.is)
    }

    fn panics(&self, code: NodeId) -> bool {
        self.panics.contains(&code)
    }
}

/// The same fact for the `x` in `Ok(x)`, if it is not an error.
fn content<'a>(fact: &Fact<'a>, code: Code<'a>) -> Option<Fact<'a>> {
    Some(Fact {
        code,
        case: fact.case.content()?,
        inside: fact.inside.map(|inside| inside + 1),
        is_from_check: fact.is_from_check,
    })
}

/// What an answer says about the value that somebody asked for.
fn known_from<'a>(check: Code<'a>, answer: Answer) -> Vec<Fact<'a>> {
    let question = check.at(answer.question);
    if answer.only_no_error {
        let value = question.unwrapped_once();
        let good = value.map(|value| Fact::about(value, Case::GOOD));
        return good.into_iter().collect();
    }
    let Some((pattern, value)) = asked_by(question) else {
        return vec![Fact::about(question, Case::is(answer.is))];
    };
    let case = match answer.is {
        true => case_of,
        false => case_without,
    };
    let Some(all) = items_of(value) else {
        return vec![Fact::about(value, case(pattern))];
    };
    // If `(a, b)` does not fit, nobody knows which one it was.
    let items = all.iter().enumerate().filter(|_| answer.is);
    let parts = items.filter_map(|(number, &item)| {
        let part = pattern.part_for((number, all.len()))?;
        Some(Fact::about(value.at(item), case_of(part)))
    });
    parts.collect()
}

/// The values in `(a, b)`, and in a `join!(a, b)` which gives the same.
fn items_of(code: Code<'_>) -> Option<&[NodeId]> {
    match code.kind() {
        Kind::List { items } => Some(items),
        Kind::Macro { args, .. } if code.library_macro() == Some("join") => Some(args),
        _ => None,
    }
}

/// The branches of an `if` with an `else`, or of a `match`.
fn branches_of(code: Code<'_>) -> Vec<Code<'_>> {
    match *code.kind() {
        Kind::If {
            then,
            otherwise: Some(otherwise),
            ..
        } => vec![code.at(then), code.at(otherwise)],
        Kind::Match { ref arms, .. } => {
            let bodies = arms.iter().filter_map(|&arm| code.at(arm).body());
            bodies.collect()
        }
        _ => Vec::new(),
    }
}

/// Whether a branch gives something that depends on nothing else, such as `Role::Guest` or `0`. So
/// whoever has it can find out which branch did run.
fn is_fixed(branch: Code) -> bool {
    let mut value = branch;
    while let Kind::Block { value: last, .. } = *value.kind() {
        let Some(last) = last else {
            return false;
        };
        value = value.at(last);
    }
    let is_variable = |code: Code| code.created_by().is_some() || code.text() == "self";
    let mut inside = value.inside().take(MAX_PARTS);
    !inside.any(is_variable) && !value.always_leaves()
}

fn is_future(code: Code) -> bool {
    let ty = code.type_of();
    ty.is_some_and(|ty| ty.awaited().is_some())
}

/// Whether a call makes a future of another one that gives the same, as in `Box::pin(future)`.
fn is_same_future(future: Code, call: Code) -> bool {
    let is_first = || call.receiver().or_else(|| call.arg(0)) == Some(future);
    waits(call.name()) == Some(Waits::Same)
        && is_first()
        && is_future(future)
        && call.sure_targets().is_empty()
}

/// The patterns that a value has to fit to.
struct Places<'a> {
    /// The `let` or the `match`.
    by: Code<'a>,
    patterns: Vec<Code<'a>>,
    /// Which one it is in `(a, b)`, and how many there are.
    item: Option<(usize, usize)>,
}

fn patterns_for(value: Code<'_>) -> Option<Places<'_>> {
    let parent = value.parent()?;
    let (all, item) = match items_of(parent) {
        Some(items) => {
            let number = items.iter().position(|&item| parent.at(item) == value)?;
            (parent, Some((number, items.len())))
        }
        None => (value, None),
    };
    let by = all.parent()?;
    let is_all = |node: NodeId| by.at(node) == all;
    let patterns = match *by.kind() {
        Kind::LetCondition { pattern, value } if is_all(value) => vec![pattern],
        Kind::Let {
            pattern,
            value: Some(value),
            ..
        } if is_all(value) => vec![pattern],
        Kind::Match { on, ref arms } if is_all(on) => {
            let patterns = arms.iter().filter_map(|&arm| match *by.at(arm).kind() {
                Kind::Arm { pattern, .. } => Some(pattern),
                _ => None,
            });
            patterns.collect()
        }
        _ => return None,
    };
    let patterns = patterns.into_iter().map(|pattern| by.at(pattern));
    Some(Places {
        by,
        patterns: patterns.collect(),
        item,
    })
}

/// The `ok` in the input `ok: bool`.
fn name_of(code: Code<'_>) -> Code<'_> {
    match *code.kind() {
        Kind::Param { pattern, .. } => code.at(pattern),
        _ => code,
    }
}

fn is_pattern(code: Code) -> bool {
    matches!(
        code.kind(),
        Kind::Binding { .. } | Kind::Pattern { .. } | Kind::AnyOf { .. }
    )
}

/// Where else a variable is used, if it never changes. Its value is the same there.
fn uses_of(variable: Code<'_>) -> Vec<Code<'_>> {
    let uses = each_use_of(variable);
    uses.filter(|_| !is_changing(variable)).unwrap_or_default()
}

/// Where a variable is used. `None` if this is no variable.
fn each_use_of(variable: Code<'_>) -> Option<Vec<Code<'_>>> {
    let variable = name_of(variable);
    let names = &variable.source().names;
    let is_variable = matches!(variable.kind(), Kind::Binding { .. } | Kind::Path { .. });
    let id = names
        .variable(variable.place.node)
        .filter(|_| is_variable)?;
    // After `#[cfg(unix)] let ok = true;`, it can be another one.
    let is_only = |node: &&NodeId| names.versions_of(**node).count() == 1;
    let uses = names.uses_of(id).iter().filter(is_only);
    Some(uses.map(|&node| variable.at(node)).collect())
}

/// Whether a variable can have more than one value.
fn is_changing(variable: Code) -> bool {
    let variable = name_of(variable);
    let names = &variable.source().names;
    let id = names.variable(variable.place.node);
    id.is_some_and(|id| {
        let created = variable.at(names.created_at(id));
        let first = names.uses_of(id).first();
        !matches!(created.kind(), Kind::Binding { mutable: false, .. })
            || first.is_some_and(|&used| can_change(variable.at(used)))
    })
}

/// Where somebody can ask for an answer that something keeps, if we do not follow it there. That is
/// so for a variable that can change, a field and a struct.
fn kept_in(code: Code<'_>) -> Vec<Unknown<'_>> {
    if let Kind::Binding { .. } | Kind::Param { .. } = code.kind() {
        let uses = code.variable_uses().into_iter();
        let uses = uses.filter(|_| is_changing(code));
        return uses.map(Unknown::from).collect();
    }
    let Some(parent) = code.parent() else {
        return Vec::new();
    };
    match *parent.kind() {
        Kind::Assign {
            target, op, value, ..
        } if parent.at(value) == code => {
            let target = parent.at(target);
            let is_followed = op.is_none() && each_use_of(target).is_some();
            match is_followed && !is_changing(target) {
                true => Vec::new(),
                false => vec![Unknown::in_place(target, true)],
            }
        }
        Kind::Named { .. } | Kind::New { .. } | Kind::Cast { .. } | Kind::Repeat { .. } => {
            vec![Unknown::from(parent)]
        }
        _ => Vec::new(),
    }
}

/// Whether something in the function changes a variable, or what is behind it. If nobody knows what
/// some code does with it, only a `&mut` can change.
fn can_change(variable: Code) -> bool {
    let is_changed = variable.changes_of_variable();
    is_changed.surely || is_changed.maybe && variable.is_mutable_reference()
}

/// Whether a closure can end before its last value, as with a `return`.
fn can_leave_early(closure: Code) -> bool {
    let Kind::Closure { body, .. } = *closure.kind() else {
        return false;
    };
    let last = closure.at(body).last_values();
    let tree = &closure.source().tree;
    let node = closure.place.node;
    let after = closure.order_of(node).after(tree, node, &|_| false);
    after.is_none_or(|after| {
        let mut exits = after.exits.iter();
        exits.any(|&(node, kind)| match kind {
            ExitKind::End | ExitKind::Panic => false,
            // An `Err(e)` at the end is one too.
            ExitKind::Error => !last.contains(&closure.at(node)),
            _ => true,
        })
    })
}
