//! What the answer of a check says about the code after it.

use std::collections::{HashMap, HashSet};

use zeroday_ast::{After, Answer, ExitKind, Gives, Known, NodeId, gives, only_looks};

use super::case::{Case, Inside};
use super::helper::Made;
use super::patterns::{asked_by, case_of, case_without, fits, options};
use super::unknown::{Questions, Unknown, closure_around};
use crate::{Code, Kind, Literal};

/// So that strange code does not take forever. After that, more ways are possible.
const MAX_FACTS: usize = 2_000;

/// How many answers from before the check we look at. The last ones matter most, such as the
/// pattern in front of a guard.
const MAX_BEFORE: usize = 100;

/// How many functions of the project we look into for one answer.
const MAX_HELPERS: usize = 20;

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
        Questions::about(self.unknown.iter().copied(), self.check)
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
            let kept = kept_in(code).into_iter().chain(closure);
            self.unknown.extend(kept.map(Unknown::from));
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
                todo.extend(self.of_branches(parent));
            }
            Kind::If { .. } => todo.extend(self.of_branches(parent)),
            Kind::Arm { guard, .. } => {
                if guard.is_some_and(is_it) {
                    self.asked.for_bool(inside);
                }
                todo.extend(parent.parent().and_then(|code| self.of_branches(code)));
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
        match is_left.then(|| (self.helper)(call, code, case)).flatten() {
            Some(Made::Is(case)) => return Some(Fact::about(call, case)),
            Some(Made::Panics) => match Runs::of(call) {
                Runs::At(code) => {
                    self.panics.insert(code.place.node);
                }
                // The error of a task can say that it did panic.
                Runs::Elsewhere => self.note_unknown(fact, call, true),
                Runs::Maybe => {
                    self.is_unsure |= fact.is_from_check;
                    self.note_unknown(fact, call, true);
                }
            },
            Some(Made::Unsure) => {
                self.can_stop |= fact.is_from_check;
                self.note_unknown(fact, call, true);
            }
            Some(Made::Anything) => {}
            // In `db.save(is_valid)?`, the `?` is about the database.
            None => {
                let is_input = matches!(call.kind(), Kind::MethodCall { .. });
                let is_input = is_input && call.receiver() != Some(code);
                self.note_unknown(fact, call, !is_input || case.is_good().is_some());
                self.can_stop |= fact.is_from_check && call.can_panic();
                let stored = call.stores_in();
                let stored = stored
                    .filter(|_| is_input && fact.is_from_check)
                    .into_iter();
                let uses = stored.flat_map(Code::uses_of_place);
                self.unknown.extend(uses.map(Unknown::from));
            }
        }
        None
    }

    fn note_unknown(&mut self, fact: &Fact<'a>, code: Code<'a>, has_error: bool) {
        if fact.is_from_check {
            self.unknown.push(Unknown { code, has_error });
        }
    }

    /// What a macro gives that gets the answer.
    fn by_macro(&mut self, fact: &Fact<'a>, call: Code<'a>) -> Vec<Fact<'a>> {
        let &Fact { code, case, .. } = fact;
        let name = call.library_macro();
        match name {
            Some("dbg") => {
                return vec![Fact {
                    code: call,
                    ..*fact
                }];
            }
            Some("join") if patterns_for(code).is_some() => return self.by_patterns(fact),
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
            Some(name) if name.contains("assert") || name == "ensure" => {}
            Some("join" | "ready" | "vec") => self.note_unknown(fact, call, true),
            Some("try_join" | "write" | "writeln") => self.note_unknown(fact, call, false),
            Some(name) if only_looks(name) || name.ends_with("_span") => {
                self.note_unknown(fact, call, false);
            }
            // It can have a `return` in it. For one of the project, we know that.
            _ => {
                let can_leave = name.is_some() || !call.ways_out().is_empty();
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
        made
    }

    /// What a method of a library gives.
    fn by_known_method(&mut self, fact: &Fact<'a>, call: Code<'a>) -> Option<Fact<'a>> {
        let &Fact {
            code, case, inside, ..
        } = fact;
        let name = call.name();
        // Its `map` and `then` get what it gives later.
        let is_future = || code.type_of().is_some_and(|ty| ty.awaited().is_some());
        if gives(name) != Some(Gives::Around) && is_future() {
            return None;
        }
        let is_good = case.is_good();
        let first = call.arg(0);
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
        // What the other value is, as in `unwrap_or(false)` and `unwrap_or_else(|_| false)`.
        let other = || {
            let other = first.filter(|other| !can_leave_early(*other))?;
            Some(self.value_of(other.body().unwrap_or(other)))
        };
        match (name, is_good) {
            ("is_ok" | "is_some", _) => is(is_good),
            ("is_err" | "is_none", _) => is(is_good.map(|is_good| !is_good)),
            ("is_ok_and" | "is_some_and", Some(false)) => is(Some(false)),
            ("is_none_or", Some(false)) => is(Some(true)),
            ("is_ok_and" | "is_some_and" | "is_none_or" | "map_or" | "map_or_else", Some(true)) => {
                gives_content()
            }
            ("map_or" | "map_or_else" | "or" | "unwrap_or" | "unwrap_or_else", Some(false)) => {
                Some(Fact::about(call, other()?))
            }
            ("map" | "and" | "and_then" | "filter", Some(false)) => Some(same),
            ("map", Some(true)) => Some(Fact::about(call, Case::GOOD)),
            ("err", is_good) => {
                let case = if is_good? { Case::NONE } else { Case::GOOD };
                Some(Fact::about(call, case))
            }
            ("or" | "or_else", Some(true)) => Some(same),
            // The `false` of a `bool`.
            ("unwrap_or_default", Some(false)) => is(Some(false)),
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
    fn of_branches(&self, code: Code<'a>) -> Option<Fact<'a>> {
        let ran = |branch: &Code<'a>| self.ran.contains(branch);
        let branch = match *code.kind() {
            Kind::If {
                condition,
                then,
                otherwise,
            } => {
                let [condition, then] = [condition, then].map(|part| code.at(part));
                let otherwise = code.at(otherwise?);
                match self.value_of(condition).as_bool() {
                    Some(true) => then,
                    Some(false) => otherwise,
                    None => [then, otherwise].into_iter().find(ran)?,
                }
            }
            Kind::Match { on, ref arms } => {
                let on = code.at(on);
                let is_test = |around: &Code| around.library_macro() == Some("matches");
                if let Some(test) = code.parent().filter(is_test) {
                    let is = self.runs(on, code.at(*arms.first()?))?;
                    return Some(Fact::about(test, Case::is(is)));
                }
                let bodies = arms.iter().filter_map(|&arm| code.at(arm).body());
                let mut arms = arms.iter().map(|&arm| (arm, self.runs(on, code.at(arm))));
                match bodies.clone().find(ran) {
                    Some(body) => body,
                    None => match arms.find(|(_, runs)| *runs != Some(false))? {
                        (arm, Some(true)) => code.at(arm).body()?,
                        _ => return None,
                    },
                }
            }
            _ => return None,
        };
        let case = self.value_of(branch);
        let is_known = case.good > 0 || !matches!(case.inside, Inside::Unknown);
        is_known.then(|| Fact::about(code, case))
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
        let Kind::List { items } = value.kind() else {
            return fits(pattern, self.value_of(value));
        };
        let mut answer = Some(false);
        for option in options(pattern) {
            let mut all = Some(true);
            for (number, &item) in items.iter().enumerate() {
                let part = part_for(option, number, items.len());
                match part.and_then(|part| fits(part, self.value_of(value.at(item)))) {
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
        let Some(places) = patterns_for(fact.code) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for pattern in places.patterns {
            let all = options(pattern);
            let is_only = all.len() == 1;
            let parts = all.into_iter().filter_map(|option| match places.item {
                Some((number, count)) => part_for(option, number, count),
                None => Some(option),
            });
            for part in parts {
                self.asked.by_pattern(part, fact.inside);
                if is_only {
                    found.push(Fact {
                        code: part,
                        ..*fact
                    });
                }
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
        found.extend(self.of_branches(by));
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
        let name = question.library_macro()?;
        let is_same = match name.rsplit('_').next() {
            Some("eq") => true,
            Some("ne") => false,
            _ => return None,
        };
        let [one, other] = [question.arg(0)?, question.arg(1)?].map(|side| self.value_of(side));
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
    let Kind::List { items } = value.kind() else {
        return vec![Fact::about(value, case(pattern))];
    };
    // If `(a, b)` does not fit, nobody knows which one it was.
    let items = items.iter().enumerate().filter(|_| answer.is);
    let parts = items.filter_map(|(number, &item)| {
        let part = part_for(pattern, number, items_in(value))?;
        Some(Fact::about(value.at(item), case_of(part)))
    });
    parts.collect()
}

fn items_in(list: Code) -> usize {
    match list.kind() {
        Kind::List { items } => items.len(),
        _ => 0,
    }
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
    let (all, item) = match parent.kind() {
        Kind::List { items } | Kind::Macro { args: items, .. } => {
            let is_join = || parent.library_macro() == Some("join");
            if matches!(parent.kind(), Kind::Macro { .. }) && !is_join() {
                return None;
            }
            let number = items.iter().position(|&item| parent.at(item) == value)?;
            (parent, Some((number, items.len())))
        }
        _ => (value, None),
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

/// The part for one item in `(a, b)`. `None` if a `..` can stand for it.
fn part_for(pattern: Code<'_>, number: usize, count: usize) -> Option<Code<'_>> {
    match pattern.kind() {
        Kind::Pattern { path: None, parts } if parts.len() == count => {
            let mut before = parts[..=number].iter().map(|&part| pattern.at(part));
            let has_rest = before.any(|part| part.text() == "..");
            (!has_rest).then(|| pattern.at(parts[number]))
        }
        // `_` fits to each of them.
        Kind::Pattern { path: None, parts } if parts.is_empty() => Some(pattern),
        _ => None,
    }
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

/// Where a call runs to its end. For one that gives a future, somebody has to wait for it.
enum Runs<'a> {
    /// If the call panics, nothing after this code runs.
    At(Code<'a>),
    /// Something gets the future that can stop it, as in `timeout(limit, call()).await`.
    Maybe,
    /// In a task of its own, or never.
    Elsewhere,
}

impl<'a> Runs<'a> {
    fn of(call: Code<'a>) -> Self {
        let ty = call.type_of();
        let gives_future = ty.is_some_and(|ty| ty.awaited().is_some());
        let is_awaited = |code: Code| matches!(code.kind(), Kind::Await { .. });
        if !gives_future && !call.parent().is_some_and(is_awaited) {
            return Runs::At(call);
        }
        let mut is_sure = true;
        let mut at = call;
        while let Some(parent) = at.parent() {
            let is_wait = match parent.kind() {
                Kind::Await { .. } => true,
                Kind::Macro { .. } => parent.is_await(),
                _ => parent.is_call() && parent.name() == "block_on",
            };
            if is_wait {
                // Another branch of a `select!` can be faster.
                return match is_sure && !parent.is_select() {
                    true => Runs::At(parent),
                    false => Runs::Maybe,
                };
            }
            at = match *parent.kind() {
                Kind::Let { pattern, .. } => match parent.variable_uses()[..] {
                    [] => return Runs::Elsewhere,
                    [used] if !is_changing(parent.at(pattern)) => used,
                    _ => return Runs::Maybe,
                },
                Kind::Call { .. } | Kind::MethodCall { .. } if parent.name().contains("spawn") => {
                    return Runs::Elsewhere;
                }
                Kind::MethodCall { .. } if parent.stores_in().is_some() => {
                    let uses = parent.stores_in().into_iter().flat_map(Code::uses_of_place);
                    let is_part = |code: &Code| !matches!(code.kind(), Kind::Block { .. });
                    let mut around = uses.flat_map(|code| code.around().take_while(is_part));
                    return match around.any(Code::is_await) {
                        true => Runs::Maybe,
                        false => Runs::Elsewhere,
                    };
                }
                Kind::Block { value, .. } if value != Some(at.place.node) => {
                    return Runs::Elsewhere;
                }
                Kind::Function { .. } | Kind::Closure { .. } | Kind::Async { .. } => {
                    return Runs::Elsewhere;
                }
                _ => {
                    is_sure &=
                        gives(parent.name()) == Some(Gives::Around) || parent.name() == "pin";
                    parent
                }
            };
        }
        Runs::Elsewhere
    }
}

/// Where somebody can ask for an answer that something keeps, if we do not follow it there. That is
/// so for a variable that can change, a field and a struct.
fn kept_in(code: Code<'_>) -> Vec<Code<'_>> {
    if let Kind::Binding { .. } | Kind::Param { .. } = code.kind() {
        return match is_changing(code) {
            true => code.variable_uses(),
            false => Vec::new(),
        };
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
                false => target.uses_of_place(),
            }
        }
        Kind::Named { .. } | Kind::New { .. } | Kind::Cast { .. } | Kind::Repeat { .. } => {
            vec![parent]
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
    if !matches!(closure.kind(), Kind::Closure { .. }) {
        return false;
    }
    let tree = &closure.source().tree;
    let node = closure.place.node;
    let after = closure.order_of(node).after(tree, node, &|_| false);
    after.is_none_or(|after| {
        let mut exits = after.exits.iter();
        exits.any(|(_, kind)| !matches!(kind, ExitKind::End | ExitKind::Panic))
    })
}

/// The `x` in `return x`, or the last value itself.
pub(super) fn given_by(exit: Code<'_>) -> Code<'_> {
    match *exit.kind() {
        Kind::Return { value: Some(value) } => exit.at(value),
        _ => exit,
    }
}
