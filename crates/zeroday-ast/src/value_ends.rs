//! What happens to a value in the end.
//!
//! This follows a value like [`while_alive`](crate::while_alive), but only on the ways where it is
//! there. After `if let Ok(x) = make()`, there is no value in the `else`.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use crate::life::{Fate, Life, Stay, is_case, left_by};
use crate::same::is_of_other_enum;
use crate::ways_out::MacroJump;
use crate::{After, Answer, ExitKind, Gives, Kind, NodeId, Order, Place, Project, Tree, gives};

/// What happens to a value in the end.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum ValueEndKind {
    /// Nobody has it any more. That is at the end of a block or a line, with a `return`, `x?` or
    /// `break`, with `drop(x)`, or if another value takes its place. It is also so for a `_` or `..`
    /// in a pattern, and if a call that got it gives an error, as in `timeout(limit, x).await?`.
    Dropped,
    /// A function, a method or a macro gets it, and what that gives does not have it.
    GivenTo,
    /// The function, closure or `async` block gives it back.
    Returned,
    /// It is in a field from then on, as after `self.job = job`, or in something like `*x` or
    /// `list[0]`. That can also be a field of a variable, which can be gone soon. Then ask that
    /// variable what happens to it.
    InField,
}

/// Where a value ends, and what has it until then.
#[derive(Debug, Default)]
pub struct ValueEnds {
    /// The code where it ends.
    pub ends: Vec<(NodeId, ValueEndKind)>,
    /// All code that is this value or has it inside.
    pub values: Vec<NodeId>,
}

/// Where the value of some code can end, if `done` says no to all that runs before. `order` is the
/// one of `root`, the function that the code is in.
pub fn value_ends(
    project: &Project,
    order: &Order,
    root: Place,
    value: NodeId,
    done: &dyn Fn(NodeId) -> bool,
) -> ValueEnds {
    /// Real values go to a few places at most.
    const MAX_STAYS: usize = 200;

    let tree = &project.file(root.file).tree;
    let body = match *tree.kind(root.node) {
        Kind::Function { body, .. } => body,
        Kind::Closure { body, .. } | Kind::Async { body } => Some(body),
        _ => None,
    };
    let Some(body) = body else {
        return ValueEnds::default();
    };
    let follow = Follow {
        tree,
        life: Life::new(project, root, true),
        place: root,
        first: value,
        body,
        last: project
            .last_values(Place { node: body, ..root })
            .into_iter()
            .collect(),
        is_drop: &|call| is_drop(project, Place { node: call, ..root }),
    };
    let mut found = ValueEnds::default();
    let mut known = HashSet::from([value]);
    let mut todo = vec![(value, Past::default())];
    while let Some((start, past)) = todo.pop() {
        if let Kind::Assign { target, .. } = *tree.kind(start)
            && project.file(root.file).names.variable(target).is_none()
        {
            found.ends.push((target, ValueEndKind::InField));
            continue;
        }
        if start != value && matches!(tree.kind(start), Kind::Macro { .. }) {
            found.ends.push((start, ValueEndKind::GivenTo));
            continue;
        }
        let stay = follow.life.stay(start);
        let values = follow.pasts(&stay, past);
        let stop = |node| done(node) || stay.is_left_at(tree, node);
        // Values that somebody asked for an error.
        let asked = RefCell::new(Vec::new());
        let never = |answer| {
            let without = is_without(project, root, &values, answer);
            // A plain name fits an error too, so that is no question.
            let is_asked = match *tree.kind(answer.question) {
                Kind::LetCondition { pattern, .. } => !always_fits(
                    project,
                    Place {
                        node: pattern,
                        ..root
                    },
                ),
                _ => true,
            };
            asked.borrow_mut().extend(without.filter(|_| is_asked));
            without.is_some()
        };
        let Some(after) = order.after_unless(tree, start, &stop, &never) else {
            continue;
        };
        let next = follow.next(&stay, &after, done);
        found.ends.extend(follow.left_out(&stay, &next));
        let lost = follow.lost(&values, asked.into_inner(), &after);
        found.ends.extend(lost);
        found.ends.extend(follow.ends(&stay, &values, &after, done));
        for next in next {
            if known.len() < MAX_STAYS && known.insert(next) {
                todo.push((next, follow.past_of(next, &stay, &values, past)));
            }
        }
        found.values.extend(follow.used(&stay, start, &after));
    }
    found.ends.sort_unstable();
    found.ends.dedup();
    found.values.sort_unstable();
    found.values.dedup();
    found
}

/// What we know about a value from the places where it was before.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Past {
    /// Somebody waited for it or opened it, so it is no future.
    is_ready: bool,
    /// It went into a call that can fail, as in `timeout(limit, x)`. If that gives an error, there
    /// was a value, and it is gone now. For an error of the first call, there never was one.
    can_be_lost: bool,
    /// Whether that call got it right from another call, as in `timeout(limit, connect())`.
    is_direct: bool,
}

impl Past {
    /// After a `?` or an `Ok(x)`.
    const OPEN: Past = Past {
        is_ready: true,
        can_be_lost: false,
        is_direct: false,
    };
}

struct Follow<'a> {
    tree: &'a Tree,
    life: Life<'a>,
    /// The function that all of it is in.
    place: Place,
    /// The code that somebody asked about.
    first: NodeId,
    body: NodeId,
    /// The last values of the function.
    last: HashSet<NodeId>,
    is_drop: &'a dyn Fn(NodeId) -> bool,
}

impl Follow<'_> {
    /// Where the value goes from here.
    fn next(&self, stay: &Stay, after: &After, done: &dyn Fn(NodeId) -> bool) -> Vec<NodeId> {
        let mut found: Vec<NodeId> = Vec::new();
        let stops = after.stops.iter().filter(|&&node| !done(node));
        found.extend(stops.filter(|node| stay.next.contains(node)));
        let is_passed = |node: &&NodeId| after.nodes.binary_search(node).is_ok();
        found.extend(stay.also.iter().filter(is_passed));
        // In `let (a, b) = make();`, the way stops at the `a`, but the `b` has a part too.
        let patterns = self.patterns_of(&found);
        let others = stay.next.iter().chain(&stay.also);
        let is_in_same = |node: &&NodeId| {
            self.is_variable(node) && patterns.contains(&self.pattern_around(**node))
        };
        found.extend(others.filter(is_in_same));
        found
    }

    /// Each `_` and `..` next to a variable that gets a part of the value.
    fn left_out(&self, stay: &Stay, next: &[NodeId]) -> Vec<(NodeId, ValueEndKind)> {
        let patterns = self.patterns_of(next);
        let left_out = stay.left_out.iter().copied();
        let left_out = left_out.filter(|&node| patterns.contains(&self.pattern_around(node)));
        left_out.map(|node| (node, ValueEndKind::Dropped)).collect()
    }

    /// The patterns that these variables are in.
    fn patterns_of(&self, variables: &[NodeId]) -> HashSet<NodeId> {
        let variables = variables.iter().filter(|node| self.is_variable(node));
        variables.map(|&node| self.pattern_around(node)).collect()
    }

    fn is_variable(&self, node: &NodeId) -> bool {
        matches!(self.tree.kind(*node), Kind::Binding { .. })
    }

    /// All of the pattern that a part of it is in.
    fn pattern_around(&self, node: NodeId) -> NodeId {
        let is_part = |&id: &NodeId| {
            !matches!(
                self.tree.kind(id),
                Kind::Let { .. } | Kind::LetCondition { .. } | Kind::Arm { .. }
            )
        };
        let around = self.tree.around(node).take_while(is_part);
        around.last().unwrap_or(node)
    }

    /// All code that has the value here, with what we know about it there.
    fn pasts(&self, stay: &Stay, start: Past) -> HashMap<NodeId, Past> {
        let mut past = start;
        let mut before = None;
        let pasts = stay.values.iter().map(|&node| {
            if let Some(before) = before.filter(|_| stay.is_line) {
                past = self.past_after(past, before, node);
            }
            before = Some(node);
            (node, past)
        });
        pasts.collect()
    }

    /// What we know about `node`, which has the value `before` in it or gives it back.
    fn past_after(&self, past: Past, before: NodeId, node: NodeId) -> Past {
        let into_call = |can_be_lost| Past {
            can_be_lost,
            is_direct: matches!(
                self.tree.kind(before),
                Kind::Call { .. } | Kind::MethodCall { .. }
            ),
            ..past
        };
        match self.tree.kind(node) {
            Kind::Await { .. } => self.past_await(past, before),
            Kind::OrReturn { .. } => Past::OPEN,
            Kind::Call { callee, .. } => {
                into_call(!is_case(self.tree, *callee) && self.can_fail(node, true))
            }
            Kind::MethodCall {
                receiver, method, ..
            } if *receiver == before => match (self.tree.text(*method), self.gives(node)) {
                (_, Some(Gives::Inside | Gives::InsideOr | Gives::Swapped)) => Past::OPEN,
                (_, Some(_)) => past,
                (name, None) => into_call(self.can_fail(node, name == "try_into")),
            },
            Kind::MethodCall { .. } | Kind::New { .. } | Kind::Macro { .. } => Past::OPEN,
            _ => past,
        }
    }

    /// What we know after somebody waited for `code`, which has the value.
    fn past_await(&self, past: Past, code: NodeId) -> Past {
        let is_same = past.can_be_lost && !past.is_ready && self.waits_for_it(past, code);
        Past {
            is_ready: true,
            can_be_lost: past.can_be_lost && !is_same,
            ..past
        }
    }

    /// What a method of a library gives.
    fn gives(&self, call: NodeId) -> Option<Gives> {
        let Kind::MethodCall { method, .. } = *self.tree.kind(call) else {
            return None;
        };
        let gives = gives(self.tree.text(method))?;
        self.life.own_functions(call).is_empty().then_some(gives)
    }

    /// Whether a call can give an error. `or` is for one that is not in the project.
    fn can_fail(&self, call: NodeId, or: bool) -> bool {
        let functions = self.life.own_functions(call);
        let mut results = functions.iter().map(|function| {
            let tree = &self.life.project.file(function.file).tree;
            match *tree.kind(function.node) {
                Kind::Function { result, .. } => {
                    result.map_or("", |result| tree.text(tree.node(result).span))
                }
                _ => "",
            }
        });
        match functions.is_empty() {
            true => or,
            false => results.any(|ty| ty.contains("Result") || ty.contains("Option")),
        }
    }

    /// Whether the `.await` after a call such as `Box::pin(x)` or `timeout(limit, x)` waits for a
    /// future `x`. Until then, there is only the future and no value.
    fn waits_for_it(&self, past: Past, call: NodeId) -> bool {
        // These only pass on what the future gives.
        let is_around = match self.tree.kind(call) {
            Kind::Call { callee, .. } => {
                let name = self.tree.kind(*callee).name();
                let name = name.map_or("", |name| self.tree.text(name));
                matches!(name, "from" | "new" | "pin")
            }
            _ => false,
        };
        let first = Place {
            node: self.first,
            ..self.place
        };
        // If nobody knows, a variable has something like a task. Futures seldom have a name.
        let ty = self.life.project.type_of(first);
        is_around || ty.map_or(past.is_direct, |ty| ty.awaited().is_some())
    }

    /// What we know about the next place of a value.
    fn past_of(
        &self,
        next: NodeId,
        stay: &Stay,
        values: &HashMap<NodeId, Past>,
        start: Past,
    ) -> Past {
        let last = stay.values.last().filter(|_| stay.is_line);
        let last = last.and_then(|last| values.get(last)).copied();
        let from = last.unwrap_or(start);
        if !self.is_variable(&next) {
            return values.get(&next).copied().unwrap_or(from);
        }
        let mut around = self.tree.around(next);
        // After `Ok(x)`, all that could go wrong did not.
        let is_opened = |id: NodeId| match self.tree.kind(id) {
            Kind::Pattern {
                path: Some(path), ..
            } => {
                let name = self.tree.kind(*path).name();
                name.is_some_and(|name| matches!(self.tree.text(name), "Ok" | "Some"))
            }
            _ => false,
        };
        let on = around.find_map(|id| match *self.tree.kind(id) {
            _ if is_opened(id) => Some(None),
            Kind::Let { value, .. } => Some(value),
            Kind::LetCondition { value, .. } => Some(Some(value)),
            Kind::Match { on, .. } => Some(Some(on)),
            _ => None,
        });
        match on.flatten() {
            Some(on) => {
                let past = values.get(&on).copied().unwrap_or(from);
                // A branch of a `select!` waits like an `.await`.
                match self.life.select_around(stay.scope) {
                    Some(_) if stay.is_line => self.past_await(past, on),
                    _ => past,
                }
            }
            None => Past::OPEN,
        }
    }

    /// The `select!` that drops the value if another branch is faster, as for the `task` in
    /// `x = task => a(), _ = stop() => b()`. If a branch only makes a future, there was no value yet.
    fn lost_in_select(
        &self,
        stay: &Stay,
        values: &HashMap<NodeId, Past>,
        after: &After,
        done: &dyn Fn(NodeId) -> bool,
    ) -> Option<NodeId> {
        let select = self.life.select_around(stay.scope)?;
        let last = *stay.values.last().filter(|_| stay.is_line)?;
        let is_reached = stay.values.len() == 1 || after.nodes.binary_search(&last).is_ok();
        let past = values.get(&last).filter(|_| is_reached)?;
        let kind = self.tree.kind(last);
        let is_call = matches!(kind, Kind::Call { .. } | Kind::MethodCall { .. });
        let start = Past {
            is_direct: past.is_direct || last == self.first && is_call,
            ..*past
        };
        let is_future = !past.is_ready && self.waits_for_it(start, last);
        let Kind::Macro { args, .. } = self.tree.kind(select) else {
            return None;
        };
        let mut others = args.iter().filter(|&&branch| branch != stay.scope);
        let is_faster = |&branch: &NodeId| self.can_win(branch, done);
        (!is_future && others.any(is_faster)).then_some(select)
    }

    /// Whether a branch of a `select!` can be the first one, without something that is `done` in what
    /// it waits for. The one for `else` or `complete` only runs if nothing is left to wait for.
    fn can_win(&self, branch: NodeId, done: &dyn Fn(NodeId) -> bool) -> bool {
        let waits_for = match *self.tree.kind(branch) {
            Kind::If { condition, .. } => condition,
            Kind::Match { on, .. } => on,
            _ => {
                let start = self.tree.node(branch).span.start as usize;
                let before = self.tree.source()[..start].trim_end();
                let name = before.strip_suffix("=>").unwrap_or("").trim_end();
                return name.ends_with("default") || name.ends_with(')');
            }
        };
        !self.tree.inside(waits_for).any(done)
    }

    /// Where a call that got the value gave an error, so that nobody has it any more. `asked` are the
    /// values that somebody asked for it.
    fn lost(
        &self,
        values: &HashMap<NodeId, Past>,
        asked: Vec<NodeId>,
        after: &After,
    ) -> Vec<(NodeId, ValueEndKind)> {
        // The `x.unwrap_or(y)` and `x?` after such a call.
        let opened = values.keys().copied().filter(|&node| {
            let value = match *self.tree.kind(node) {
                Kind::OrReturn { value } => value,
                Kind::MethodCall { receiver, .. } if self.gives(node) == Some(Gives::InsideOr) => {
                    receiver
                }
                _ => return false,
            };
            values.get(&value).is_some_and(|past| past.can_be_lost)
        });
        let asked = asked.into_iter();
        let asked = asked.filter(|value| values.get(value).is_some_and(|past| past.can_be_lost));
        let is_reached = |node: &NodeId| {
            after.nodes.binary_search(node).is_ok() || after.stops.binary_search(node).is_ok()
        };
        let lost = opened.chain(asked).filter(is_reached);
        lost.map(|node| (node, ValueEndKind::Dropped)).collect()
    }

    /// Where the value ends while it is here.
    fn ends(
        &self,
        stay: &Stay,
        values: &HashMap<NodeId, Past>,
        after: &After,
        done: &dyn Fn(NodeId) -> bool,
    ) -> Vec<(NodeId, ValueEndKind)> {
        let mut found = Vec::new();
        // Whether it can get to the end of this stay.
        let mut is_over = false;
        for &(node, kind) in &after.exits {
            let is_last = match self.tree.kind(node) {
                Kind::Call { .. } => kind == ExitKind::End || self.last.contains(&node),
                _ => kind == ExitKind::End,
            };
            if is_last {
                is_over |= stay.scope == self.place.node;
            } else if kind == ExitKind::Panic || values.contains_key(&node) {
                // There is no value in an `x?` that ends the function.
            } else if node == stay.scope && matches!(stay.fate, Fate::Returned(_)) {
                is_over = true;
            } else {
                found.push(node);
            }
        }
        // The ones of your own macros that go on with the next round.
        let mut again = Vec::new();
        for &node in &after.nodes {
            let is_left = |left: NodeId| {
                !stay.has(self.tree, left) || left == stay.scope && stay.is_each_round
            };
            match *self.tree.kind(node) {
                _ if values.contains_key(&node) => {}
                Kind::Break { label, .. } => {
                    let left = left_by(self.tree, node, label);
                    found.extend(left.filter(|&left| is_left(left)).map(|_| node));
                }
                Kind::Macro { .. } => {
                    // Most macros are in no loop, and this is faster to find out.
                    let left = left_by(self.tree, node, None).filter(|&left| is_left(left));
                    let call = Place { node, ..self.place };
                    match left.and_then(|_| MacroJump::of(self.life.project, call)) {
                        Some(jump) if jump.has_break => found.push(node),
                        Some(_) => again.push(node),
                        None => {}
                    }
                }
                _ => {}
            }
        }
        let has_break = !found.is_empty();
        let select = self.life.select_around(stay.scope);
        let is_in_select = |node| {
            let is_it = |around| Some(around) == select || stay.selects.contains(&around);
            let has_select = select.is_some() || !stay.selects.is_empty();
            has_select && self.tree.around(node).any(is_it)
        };
        let mut is_elsewhere = false;
        for &node in after.stops.iter().filter(|&&node| !done(node)) {
            let is_jump = matches!(self.tree.kind(node), Kind::Continue { .. });
            match () {
                () if stay.next.contains(&node) => {}
                () if stay.ends.contains(&node) || is_jump => found.push(node),
                () if self.is_round(stay, node) => found.push(node),
                () if node == stay.scope => is_over = true,
                // Another branch, where the value never was.
                () if is_in_select(node) => {}
                () => is_elsewhere = true,
            }
        }
        // After the last round of `for x in list`, there is nothing left.
        let is_apart = match *self.tree.kind(stay.scope) {
            Kind::For { over, .. } => values.contains_key(&over) && !stay.next.is_empty(),
            _ => false,
        };
        let is_passed = after.nodes.binary_search(&stay.scope).is_ok();
        let has_jump = has_break || !again.is_empty();
        is_over |= is_passed && !is_apart && !(stay.is_each_round && has_jump);
        // After a guard that says no, the next arm has it.
        let has_guard = matches!(self.tree.kind(stay.scope), Kind::Arm { guard: Some(_), .. });
        found.extend(again);
        found.extend(self.lost_in_select(stay, values, after, done));
        // It went on somewhere else, and nobody knows how.
        let is_lost = is_elsewhere && !is_passed && !has_jump && !has_guard && stay.also.is_empty();
        let mut found: Vec<_> = found
            .into_iter()
            .map(|node| (node, ValueEndKind::Dropped))
            .collect();
        if is_over || is_lost {
            found.push(self.at_the_end(stay));
        }
        found
    }

    /// Whether this is the end of one round of the loop that has the value.
    fn is_round(&self, stay: &Stay, node: NodeId) -> bool {
        match *self.tree.kind(stay.scope) {
            Kind::While { body, .. } | Kind::For { body, .. } => stay.is_each_round && body == node,
            _ => false,
        }
    }

    fn at_the_end(&self, stay: &Stay) -> (NodeId, ValueEndKind) {
        match stay.fate {
            Fate::Dropped if stay.scope == self.place.node => (self.body, ValueEndKind::Dropped),
            Fate::Dropped => (stay.scope, ValueEndKind::Dropped),
            Fate::GivenTo(call) if (self.is_drop)(call) => (call, ValueEndKind::Dropped),
            Fate::GivenTo(call) => (call, ValueEndKind::GivenTo),
            Fate::Returned(code) => (code, ValueEndKind::Returned),
        }
    }

    /// The code that has the value here, without what is only around it, such as a block.
    fn used(&self, stay: &Stay, start: NodeId, after: &After) -> Vec<NodeId> {
        let is_seen = |node: &NodeId| {
            after.nodes.binary_search(node).is_ok() || after.stops.binary_search(node).is_ok()
        };
        // A closure is one piece of code here, so what is in it is not in the list.
        let is_here = |node: &NodeId| {
            let root = Order::root_of(self.tree, *node).filter(|&root| root != self.place.node);
            is_seen(root.as_ref().unwrap_or(node))
        };
        let is_value = |&node: &NodeId| {
            let is_around = self.life.is_select(node)
                || matches!(
                    self.tree.kind(node),
                    Kind::Arm { .. }
                        | Kind::Assign { .. }
                        | Kind::Binding { .. }
                        | Kind::Block { .. }
                        | Kind::If { .. }
                        | Kind::Loop { .. }
                        | Kind::Match { .. }
                        | Kind::Named { .. }
                        | Kind::Param { .. }
                );
            !is_around && (node == start || is_here(&node))
        };
        let values = stay.values.iter().copied();
        values.filter(is_value).collect()
    }
}

/// Whether this is the `drop(x)` of the standard library.
fn is_drop(project: &Project, call: Place) -> bool {
    let file = project.file(call.file);
    let Kind::Call { callee, .. } = *file.tree.kind(call.node) else {
        return false;
    };
    let names = file.names.globals(callee);
    let is_it = |name: &String| matches!(&**name, "drop" | "core::mem::drop" | "std::mem::drop");
    file.tree.text(file.tree.node(callee).span) == "drop" && names.is_empty()
        || !names.is_empty() && names.iter().all(is_it)
}

/// The value that is not there if a question has this answer. That is the `x` for a yes to
/// `x.is_none()` and to `Err(_)`, and for a no to `Ok(_)`.
fn is_without(
    project: &Project,
    root: Place,
    values: &HashMap<NodeId, Past>,
    answer: Answer,
) -> Option<NodeId> {
    let tree = &project.file(root.file).tree;
    let value_in = |node: NodeId| {
        let mut node = node;
        loop {
            if values.contains_key(&node) {
                return Some(node);
            }
            node = match tree.kind(node) {
                Kind::Borrow { value, .. } => *value,
                Kind::MethodCall {
                    receiver, method, ..
                } if matches!(tree.text(*method), "as_deref" | "as_mut" | "as_ref") => *receiver,
                _ => return None,
            };
        }
    };
    let question = answer.question;
    let (pattern, on) = match *tree.kind(question) {
        Kind::MethodCall {
            receiver, method, ..
        } => {
            let is_missing = match tree.text(method) {
                "is_err" | "is_none" => answer.is,
                "is_ok" | "is_some" => !answer.is,
                _ => false,
            };
            let value = value_in(receiver).filter(|_| is_missing)?;
            // One of your own can say anything.
            let call = Place {
                node: question,
                ..root
            };
            let functions = project.calls().named_targets(project, call);
            return functions.is_empty().then_some(value);
        }
        Kind::LetCondition { pattern, value }
        | Kind::Let {
            pattern,
            value: Some(value),
            ..
        } => (pattern, value),
        _ => {
            let arm = tree.node(question).parent;
            let on = arm.and_then(|arm| match *tree.kind(arm) {
                Kind::Arm { pattern, .. } if pattern == question => tree.node(arm).parent,
                _ => None,
            });
            match on.map(|on| tree.kind(on)) {
                Some(&Kind::Match { on, .. }) => (question, on),
                _ => return None,
            }
        }
    };
    let value = value_in(on)?;
    let pattern = Place {
        node: pattern,
        ..root
    };
    let fits = Fits::of(project, pattern);
    let is_missing = match answer.is {
        true => !fits.some,
        false => fits.all && !has_other_case(project, pattern),
    };
    is_missing.then_some(value)
}

/// Whether the `match` of this pattern has another arm for a good value with a name in it. Then the
/// `A(x)` of a library is no struct, but one of a few cases.
fn has_other_case(project: &Project, pattern: Place) -> bool {
    let tree = &project.file(pattern.file).tree;
    let arm = tree.node(pattern.node).parent;
    let on = arm.and_then(|arm| tree.node(arm).parent);
    let Some(Kind::Match { arms, .. }) = on.map(|on| tree.kind(on)) else {
        return false;
    };
    let later = arms.iter().skip_while(|&&other| Some(other) != arm).skip(1);
    let mut patterns = later.filter_map(|&arm| match *tree.kind(arm) {
        Kind::Arm { pattern, .. } => Some(pattern),
        _ => None,
    });
    patterns.any(|node| Fits::of(project, Place { node, ..pattern }).has_name)
}

/// For which good values a pattern is.
struct Fits {
    /// For at least one.
    some: bool,
    /// For all of them, as `Ok(x)` is.
    all: bool,
    /// Whether a good value has to be of some type or case, as in `Ok(Point { x, y })`.
    has_name: bool,
}

impl Fits {
    fn of(project: &Project, pattern: Place) -> Self {
        let file = project.file(pattern.file);
        let tree = &file.tree;
        let mut fits = Fits {
            some: false,
            all: false,
            has_name: false,
        };
        // An enum of your own with an `Ok` can have more than an `Err` next to it.
        let mut is_other = false;
        let mut todo = vec![pattern.node];
        while let Some(node) = todo.pop() {
            let path = match tree.kind(node) {
                Kind::Pattern {
                    path: Some(path), ..
                } => *path,
                _ => node,
            };
            let name = tree.kind(path).name().map_or("", |name| tree.text(name));
            let is_own = matches!(name, "Ok" | "Some" | "None") && is_of_other_enum(file, path);
            is_other |= is_own;
            match (tree.kind(node), name) {
                (_, "Err") => {}
                (_, "None") if !is_own => {}
                (Kind::Pattern { parts, .. }, "Ok" | "Some") => todo.extend(parts),
                (Kind::AnyOf { options }, _) => todo.extend(options),
                (kind, _) => {
                    fits.some = true;
                    fits.all |= always_fits(project, Place { node, ..pattern });
                    fits.has_name |= matches!(
                        kind,
                        Kind::Path { .. } | Kind::Pattern { path: Some(_), .. }
                    );
                }
            }
        }
        fits.all &= !is_other;
        fits
    }
}

/// Whether a pattern fits every value, as `x`, `_`, `(a, b)` and `Point { x, y }` do.
fn always_fits(project: &Project, pattern: Place) -> bool {
    let file = project.file(pattern.file);
    let tree = &file.tree;
    let is_case = |path: NodeId| {
        let is_long = matches!(tree.kind(path), Kind::Path { segments, .. } if segments.len() > 1);
        let name = tree.kind(path).name().map_or("", |name| tree.text(name));
        let names = file.names.globals(path);
        is_long
            || matches!(name, "Err" | "None" | "Ok" | "Some")
            || names.iter().any(|name| !project.cases(name).is_empty())
    };
    let mut todo = vec![pattern.node];
    while let Some(node) = todo.pop() {
        match tree.kind(node) {
            Kind::Binding { inner, .. } => todo.extend(inner),
            Kind::Named { value, .. } => todo.push(*value),
            Kind::Pattern { path, parts } => {
                let is_list = tree.text(tree.node(node).span).starts_with('[');
                if is_list || path.is_some_and(is_case) {
                    return false;
                }
                todo.extend(parts);
            }
            _ => return false,
        }
    }
    true
}
