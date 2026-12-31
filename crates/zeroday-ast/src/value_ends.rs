//! What happens to a value in the end.
//!
//! This follows a value like [`while_alive`](crate::while_alive), but only on the ways where it is
//! there. After `if let Ok(x) = make()`, there is no value in the `else`.

use std::collections::HashSet;

use crate::life::{Fate, Life, Stay, left_by};
use crate::{After, Answer, ExitKind, Kind, NodeId, Order, Place, Project, Tree};

/// What happens to a value in the end.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum ValueEndKind {
    /// Nobody has it any more. That is at the end of a block or a line, with a `return`, `x?` or
    /// `break`, with `drop(x)`, or if another value takes its place.
    Dropped,
    /// A function, a method or a macro gets it, and what that gives does not have it.
    GivenTo,
    /// The function, closure or `async` block gives it back.
    Returned,
    /// It is in a field from then on, as after `self.job = job`, or in something like `*x` or
    /// `list[0]`.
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
        root: root.node,
        body,
        last: tree.last_values(body).into_iter().collect(),
        is_drop: &|call| is_drop(project, Place { node: call, ..root }),
    };
    let mut found = ValueEnds::default();
    let mut known = HashSet::from([value]);
    let mut todo = vec![value];
    while let Some(start) = todo.pop() {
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
        let values: HashSet<NodeId> = stay.values.iter().copied().collect();
        let stop = |node| done(node) || stay.is_left_at(tree, node);
        let never = |answer| is_without(project, root, &values, answer);
        let Some(after) = order.after_unless(tree, start, &stop, &never) else {
            continue;
        };
        for next in follow.next(&stay, &after, done) {
            if known.len() < MAX_STAYS && known.insert(next) {
                todo.push(next);
            }
        }
        found.ends.extend(follow.ends(&stay, &values, &after, done));
        found.values.extend(follow.used(&stay, start, &after));
    }
    found.ends.sort_unstable();
    found.ends.dedup();
    found.values.sort_unstable();
    found.values.dedup();
    found
}

struct Follow<'a> {
    tree: &'a Tree,
    life: Life<'a>,
    root: NodeId,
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
        let patterns = found.iter().filter_map(|&node| self.pattern_around(node));
        let patterns: HashSet<NodeId> = patterns.collect();
        let others = stay.next.iter().chain(&stay.also);
        let is_in_same = |&&node: &&NodeId| {
            let pattern = self.pattern_around(node);
            pattern.is_some_and(|pattern| patterns.contains(&pattern))
        };
        found.extend(others.filter(is_in_same));
        found
    }

    /// All of the pattern that a new variable is in.
    fn pattern_around(&self, node: NodeId) -> Option<NodeId> {
        if !matches!(self.tree.kind(node), Kind::Binding { .. }) {
            return None;
        }
        let is_part = |&id: &NodeId| {
            !matches!(
                self.tree.kind(id),
                Kind::Let { .. } | Kind::LetCondition { .. } | Kind::Arm { .. }
            )
        };
        let around = self.tree.around(node).take_while(is_part);
        Some(around.last().unwrap_or(node))
    }

    /// Where the value ends while it is here.
    fn ends(
        &self,
        stay: &Stay,
        values: &HashSet<NodeId>,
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
                is_over |= stay.scope == self.root;
            } else if kind == ExitKind::Panic || values.contains(&node) {
                // There is no value in an `x?` that ends the function.
            } else if node == stay.scope && matches!(stay.fate, Fate::Returned(_)) {
                is_over = true;
            } else {
                found.push(node);
            }
        }
        for &node in &after.nodes {
            if let Kind::Break { label, .. } = *self.tree.kind(node)
                && let Some(left) = left_by(self.tree, node, label)
                && (!stay.has(self.tree, left) || left == stay.scope && stay.is_each_round)
                && !values.contains(&node)
            {
                found.push(node);
            }
        }
        let has_break = !found.is_empty();
        let mut is_elsewhere = false;
        for &node in after.stops.iter().filter(|&&node| !done(node)) {
            let is_jump = matches!(self.tree.kind(node), Kind::Continue { .. });
            match () {
                () if stay.next.contains(&node) => {}
                () if stay.ends.contains(&node) || is_jump => found.push(node),
                () if self.is_round(stay, node) => found.push(node),
                () if node == stay.scope => is_over = true,
                () => is_elsewhere = true,
            }
        }
        // After the last round of `for x in list`, there is nothing left.
        let is_apart = match *self.tree.kind(stay.scope) {
            Kind::For { over, .. } => values.contains(&over) && !stay.next.is_empty(),
            _ => false,
        };
        let is_passed = after.nodes.binary_search(&stay.scope).is_ok();
        is_over |= is_passed && !is_apart && !(stay.is_each_round && has_break);
        // After a guard that says no, the next arm has it.
        let has_guard = matches!(self.tree.kind(stay.scope), Kind::Arm { guard: Some(_), .. });
        // Such as one of your own macros with a `break`.
        let is_lost =
            is_elsewhere && !is_passed && !has_break && !has_guard && stay.also.is_empty();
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
            Fate::Dropped if stay.scope == self.root => (self.body, ValueEndKind::Dropped),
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
            let root = Order::root_of(self.tree, *node).filter(|&root| root != self.root);
            is_seen(root.as_ref().unwrap_or(node))
        };
        let is_value = |&node: &NodeId| {
            let is_around = matches!(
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

/// Whether there is no value if a question has this answer. That is so for a yes to `Err(_)` or
/// `x.is_none()`, and for a no to `Ok(_)`.
fn is_without(project: &Project, root: Place, values: &HashSet<NodeId>, answer: Answer) -> bool {
    let tree = &project.file(root.file).tree;
    let is_value = |node: NodeId| {
        let mut node = node;
        loop {
            if values.contains(&node) {
                return true;
            }
            node = match tree.kind(node) {
                Kind::Borrow { value, .. } => *value,
                Kind::MethodCall {
                    receiver, method, ..
                } if matches!(tree.text(*method), "as_deref" | "as_mut" | "as_ref") => *receiver,
                _ => return false,
            };
        }
    };
    let question = answer.question;
    let (pattern, on) = match *tree.kind(question) {
        Kind::MethodCall {
            receiver, method, ..
        } => {
            return match tree.text(method) {
                "is_err" | "is_none" => answer.is && is_value(receiver),
                "is_ok" | "is_some" => !answer.is && is_value(receiver),
                _ => false,
            };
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
                _ => return false,
            }
        }
    };
    let fits = || {
        Fits::of(
            project,
            Place {
                node: pattern,
                ..root
            },
        )
    };
    is_value(on)
        && match answer.is {
            true => !fits().some,
            false => fits().all,
        }
}

/// For which good values a pattern is.
struct Fits {
    /// For at least one.
    some: bool,
    /// For all of them, as `Ok(x)` is.
    all: bool,
}

impl Fits {
    fn of(project: &Project, pattern: Place) -> Self {
        let tree = &project.file(pattern.file).tree;
        let mut fits = Fits {
            some: false,
            all: false,
        };
        let mut todo = vec![pattern.node];
        while let Some(node) = todo.pop() {
            let path = match tree.kind(node) {
                Kind::Pattern {
                    path: Some(path), ..
                } => *path,
                _ => node,
            };
            let name = tree.kind(path).name().map_or("", |name| tree.text(name));
            match (tree.kind(node), name) {
                (_, "Err" | "None") => {}
                (Kind::Pattern { parts, .. }, "Ok" | "Some") => todo.extend(parts),
                (Kind::AnyOf { options }, _) => todo.extend(options),
                _ => {
                    fits.some = true;
                    fits.all |= always_fits(project, Place { node, ..pattern });
                }
            }
        }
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
