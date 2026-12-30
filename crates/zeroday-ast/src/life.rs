//! How long a value is there.
//!
//! A value goes from one place to the next: out of a call into a variable, from there into
//! another variable or a function, and so on. At each place it can stay for a while, which is a
//! [`Stay`]. Everything that can run during one of them runs while the value is there.
//!
//! Where a value has no variable, this follows the rules of Rust for temporary values. See
//! <https://doc.rust-lang.org/reference/destructors.html>.

use std::collections::HashSet;

use crate::holds::{result_holds, takes_self};
use crate::same::{Gives, gives};
use crate::{File, Kind, NodeId, Order, Place, Project, Span, Tree, VariableId};

/// Everything that can run while the value of some code is still there, as for a lock. `order`
/// is the one of `root`, the function that the code is in.
pub fn while_alive(project: &Project, order: &Order, root: Place, value: NodeId) -> Vec<NodeId> {
    /// Real values go to a few places at most.
    const MAX_STAYS: usize = 200;

    let file = project.file(root.file);
    let life = Life {
        project,
        file,
        tree: &file.tree,
        root: root.node,
        place: root,
    };
    let mut found = Vec::new();
    let mut known = HashSet::from([value]);
    let mut todo = vec![value];
    while let Some(start) = todo.pop() {
        let stay = life.stay(start);
        let is_left = |node| stay.is_left_at(&file.tree, node);
        let Some(after) = order.after(&file.tree, start, &is_left) else {
            continue;
        };
        let next = after.stops.iter().filter(|&&node| stay.goes_on_at(node));
        let also = stay
            .also
            .iter()
            .filter(|&node| after.nodes.binary_search(node).is_ok());
        for &node in next.chain(also) {
            if known.len() < MAX_STAYS && known.insert(node) {
                found.push(node);
                todo.push(node);
            }
        }
        found.extend(after.nodes);
    }
    found.sort_unstable();
    found.dedup();
    found
}

/// Where a value is for some time: in a variable, or without a name in the middle of a line.
struct Stay {
    /// It is gone at the end of this code.
    scope: NodeId,
    span: Span,
    /// What is around `scope` with the same text.
    around: Vec<NodeId>,
    /// Whether the last call in `scope` still has it.
    has_end: bool,
    /// Whether `scope` is a loop where each round has a new value.
    is_each_round: bool,
    /// Parts of `scope` where it is already gone, from top to bottom.
    without: Vec<Span>,
    /// Where it goes to its next place.
    next: HashSet<NodeId>,
    /// The same, but it can also still be here. That is so for the variables of `Some(x) if y`.
    also: HashSet<NodeId>,
    /// Where another value takes its place.
    ends: HashSet<NodeId>,
}

impl Stay {
    fn until(tree: &Tree, scope: NodeId) -> Self {
        let span = tree.node(scope).span;
        let around = tree.around(scope);
        Stay {
            scope,
            span,
            around: around
                .take_while(|&id| tree.node(id).span == span)
                .collect(),
            // What comes after a block does not have its values.
            has_end: !matches!(tree.kind(scope), Kind::Block { .. }),
            is_each_round: false,
            without: Vec::new(),
            next: HashSet::new(),
            also: HashSet::new(),
            ends: HashSet::new(),
        }
    }

    /// Until right before this call, which gets the value.
    fn before(tree: &Tree, call: NodeId) -> Self {
        Stay {
            has_end: false,
            ..Self::until(tree, call)
        }
    }

    fn has(&self, tree: &Tree, node: NodeId) -> bool {
        let span = tree.node(node).span;
        let above = self
            .without
            .partition_point(|other| other.start <= span.start);
        self.span.contains(span)
            && (self.has_end || node != self.scope)
            && !self.around.contains(&node)
            && !above
                .checked_sub(1)
                .is_some_and(|at| self.without[at].contains(span))
    }

    fn goes_on_at(&self, node: NodeId) -> bool {
        self.next.contains(&node)
    }

    /// Whether the value is not here any more when this runs.
    fn is_left_at(&self, tree: &Tree, node: NodeId) -> bool {
        !self.has(tree, node)
            || self.next.contains(&node)
            || self.ends.contains(&node)
            || self.starts_again(tree, node)
    }

    /// Whether a loop goes on here with its next round, so that the value is gone.
    fn starts_again(&self, tree: &Tree, node: NodeId) -> bool {
        match *tree.kind(node) {
            Kind::Continue { label } => left_by(tree, node, label).is_some_and(|left| {
                !self.has(tree, left) || self.is_each_round && left == self.scope
            }),
            _ if !self.is_each_round => false,
            _ => match *tree.kind(self.scope) {
                Kind::While { body, .. } | Kind::For { body, .. } => body == node,
                _ => false,
            },
        }
    }
}

/// What some code has to do with the value.
#[derive(Clone, Copy, PartialEq)]
enum Has {
    /// It is the value, or has it inside.
    All,
    /// It is a part of the value, such as `x.name` or `*x`.
    Part,
    /// `&x` or `&x.name`
    Reference,
    /// It used the value, such as `x.len()`. The value itself has no name, but is still there.
    Nothing,
}

/// One step from some code to what is around it.
enum Step {
    To(NodeId, Has),
    End(Box<Stay>),
}

fn end(stay: Stay) -> Step {
    Step::End(Box::new(stay))
}

struct Life<'a> {
    project: &'a Project,
    file: &'a File,
    tree: &'a Tree,
    root: NodeId,
    /// The same with its file.
    place: Place,
}

impl Life<'_> {
    /// How long a value stays that is new here.
    fn stay(&self, start: NodeId) -> Stay {
        match *self.tree.kind(start) {
            Kind::Binding { .. } => self.in_pattern(start),
            Kind::Assign { target, .. } => self.in_target(target),
            _ => self.in_code(start),
        }
    }

    fn until(&self, scope: NodeId) -> Stay {
        Stay::until(self.tree, scope)
    }

    /// For a call or a variable in the middle of some code.
    fn in_code(&self, start: NodeId) -> Stay {
        let (mut before, mut node, mut has) = (start, start, Has::All);
        let mut patterns = self.until(self.root);
        let mut stay = loop {
            let parent = self.tree.node(node).parent;
            let Some(parent) = parent.filter(|_| node != self.root) else {
                break self.until(self.root);
            };
            if has == Has::All {
                self.take_apart(&mut patterns, parent, node, before);
            }
            match self.step(has, parent, node) {
                Step::To(next, now) => (before, node, has) = (node, next, now),
                Step::End(stay) => break *stay,
            }
        };
        stay.next.extend(patterns.next);
        stay.also = patterns.also;
        stay.without.extend(patterns.without);
        stay.without.sort_unstable();
        stay
    }

    fn step(&self, has: Has, parent: NodeId, node: NodeId) -> Step {
        let to = |has| Step::To(parent, has);
        if has != Has::All {
            return self.step_without_name(has, parent, node);
        }
        match self.tree.kind(parent) {
            Kind::MethodCall { args, method, .. } if args.contains(&node) => {
                match gives_back(self.tree.text(*method)) {
                    true => to(Has::All),
                    false => end(self.given_to(parent)),
                }
            }
            Kind::MethodCall {
                receiver, method, ..
            } if *receiver == node && !keeps_it(self.tree.text(*method)) => {
                match self.taken_by(parent, self.tree.text(*method)) {
                    Taken::No => self.step_without_name(has, parent, node),
                    Taken::AndGone => end(self.given_to(parent)),
                    Taken::AndGivenBack => to(Has::All),
                }
            }
            Kind::Call { callee, args } if args.contains(&node) => {
                match self.keeps_value(parent, *callee, args, node) {
                    true => to(Has::All),
                    false => end(self.given_to(parent)),
                }
            }
            Kind::Assign { value, .. } if *value == node && self.takes(parent, node) => {
                let mut stay = self.until(parent);
                stay.next.insert(parent);
                end(stay)
            }
            Kind::Return { .. } => end(self.until(parent)),
            Kind::Break { label, .. } => match left_by(self.tree, parent, *label) {
                Some(left) => Step::To(left, Has::All),
                None => end(self.until(parent)),
            },
            Kind::Named { .. } | Kind::New { .. } => to(Has::All),
            Kind::If { condition, .. } if *condition != node => to(Has::All),
            Kind::Match { on, .. } if *on != node => to(Has::All),
            Kind::Other { name: "unsafe", .. } => to(Has::All),
            Kind::For { .. } => self.step_without_name(has, parent, node),
            _ if self.takes(parent, node) => to(Has::All),
            _ => self.step_without_name(has, parent, node),
        }
    }

    /// The value has no variable, so it is gone at the end of the line, or already before that.
    fn step_without_name(&self, has: Has, parent: NodeId, node: NodeId) -> Step {
        let is_reference = has == Has::Reference;
        let to = |has| Step::To(parent, has);
        let stay_a_reference = || match is_reference {
            true => to(Has::Reference),
            false => to(Has::Nothing),
        };
        let end_here = || end(self.until(node));
        match self.tree.kind(parent) {
            // In `let x = &y();`, it stays as long as `x`.
            Kind::Let { .. } if is_reference => end(self.until(self.block_of(parent))),
            Kind::Let { otherwise, .. } => {
                let mut stay = self.until(parent);
                stay.without
                    .extend(otherwise.map(|id| self.tree.node(id).span));
                end(stay)
            }
            Kind::LetCondition { .. } => self.condition_end(parent, self.file.edition < 2024),
            Kind::Block { value, .. } if *value == Some(node) => {
                match is_reference || self.file.edition < 2024 {
                    true => to(has),
                    false => end_here(),
                }
            }
            Kind::If { condition, .. } if *condition != node && is_reference => to(has),
            Kind::Arm { body, .. } if *body == node && is_reference => to(has),
            Kind::Match { on, .. } if *on != node => to(has),
            Kind::Match { .. } => to(Has::Nothing),
            Kind::For { over, .. } if *over == node => to(Has::Nothing),
            Kind::Block { .. }
            | Kind::If { .. }
            | Kind::Arm { .. }
            | Kind::Loop { .. }
            | Kind::While { .. }
            | Kind::For { .. } => end_here(),
            Kind::Binary { op, .. } if matches!(self.tree.text(*op), "&&" | "||") => end_here(),
            Kind::List { .. }
            | Kind::Repeat { .. }
            | Kind::New { .. }
            | Kind::Named { .. }
            | Kind::Cast { .. }
            | Kind::Other { name: "unsafe", .. } => stay_a_reference(),
            Kind::Call { callee, args } if args.contains(&node) => {
                // `Some(&x)` has it in it, but not `Arc::clone(&x)`.
                match is_case(self.tree, *callee) {
                    true => stay_a_reference(),
                    false => to(Has::Nothing),
                }
            }
            Kind::Borrow { .. } if has != Has::Nothing => to(Has::Reference),
            Kind::Field { .. } if has != Has::Nothing => to(Has::Part),
            Kind::Index { of, .. } if *of == node && has != Has::Nothing => to(Has::Part),
            Kind::Unary { op, .. } if self.tree.text(*op) == "*" && has != Has::Nothing => {
                to(Has::Part)
            }
            _ => to(Has::Nothing),
        }
    }

    /// How long the value in `let Some(x) = y()` stays, which is a condition. Before the edition
    /// of 2024, it is still there in the `else`.
    fn condition_end(&self, condition: NodeId, is_long: bool) -> Step {
        let mut node = condition;
        while let Some(parent) = self.tree.node(node).parent {
            match self.tree.kind(parent) {
                Kind::Binary { .. } => node = parent,
                Kind::If { .. } if is_long => return Step::To(parent, Has::Nothing),
                Kind::If { otherwise, .. } => {
                    let mut stay = self.until(parent);
                    stay.without
                        .extend(otherwise.map(|id| self.tree.node(id).span));
                    return end(stay);
                }
                Kind::While { .. } => {
                    return end(Stay {
                        is_each_round: true,
                        ..self.until(parent)
                    });
                }
                Kind::Arm { .. } => return end(self.until(parent)),
                _ => break,
            }
        }
        Step::To(node, Has::Nothing)
    }

    /// Whether what a call gives has this value in it.
    fn keeps_value(&self, call: NodeId, callee: NodeId, args: &[NodeId], value: NodeId) -> bool {
        let call = Place {
            node: call,
            ..self.place
        };
        let input = args.iter().position(|&arg| arg == value).unwrap_or(0);
        let functions = self.project.calls().named_targets(self.project, call);
        let functions = functions.into_iter();
        let answers: Vec<Option<bool>> = functions
            .map(|function| result_holds(self.project, function, input))
            .collect();
        if answers.contains(&Some(true)) {
            return true;
        }
        let is_gone = !answers.is_empty() && answers.iter().all(|&answer| answer == Some(false));
        !is_gone && keeps_input(self.tree, callee)
    }

    /// A call gets the value. If somebody waits for that right away, the value is there until
    /// the end of it, as in `save(x).await`.
    fn given_to(&self, call: NodeId) -> Stay {
        let mut top = call;
        while let Some(parent) = self.tree.node(top).parent {
            match self.tree.kind(parent) {
                Kind::Await { .. } => return self.until(parent),
                Kind::MethodCall {
                    receiver, method, ..
                } if *receiver == top && keeps_it(self.tree.text(*method)) => top = parent,
                Kind::Call { callee, args }
                    if args.contains(&top) && keeps_input(self.tree, *callee) =>
                {
                    top = parent;
                }
                _ => break,
            }
        }
        Stay::before(self.tree, call)
    }

    /// For a variable that a pattern creates.
    fn in_pattern(&self, created: NodeId) -> Stay {
        let (mut before, mut top) = (created, created);
        let (mut stay, value) = loop {
            let Some(parent) = self.tree.node(top).parent else {
                break (self.until(self.root), None);
            };
            match *self.tree.kind(parent) {
                Kind::Let { value, .. } => break (self.until(self.block_of(parent)), value),
                Kind::LetCondition { value, .. } => {
                    let stay = match self.condition_end(parent, false) {
                        Step::End(stay) => *stay,
                        Step::To(..) => self.until(self.root),
                    };
                    break (stay, Some(value));
                }
                Kind::Arm { .. } => {
                    let on = self.tree.node(parent).parent.map(|id| self.tree.kind(id));
                    let on = on.and_then(|kind| match kind {
                        Kind::Match { on, .. } => Some(*on),
                        _ => None,
                    });
                    break (self.until(parent), on);
                }
                Kind::For { .. } => {
                    let stay = Stay {
                        is_each_round: true,
                        ..self.until(parent)
                    };
                    break (stay, None);
                }
                Kind::Param { .. } | Kind::Function { .. } | Kind::Closure { .. } => {
                    break (self.until(self.root), None);
                }
                _ => (before, top) = (top, parent),
            }
        };
        // In `let (a, b) = (x, y);`, only `a` has the value of `x`.
        let is_apart = match (
            self.tree.kind(top),
            value.map(|value| self.tree.kind(value)),
        ) {
            (Kind::Pattern { path: None, parts }, Some(Kind::List { items })) => {
                parts.len() == items.len()
            }
            _ => false,
        };
        let inside = self.tree.inside(if is_apart { before } else { top });
        let variables: HashSet<VariableId> = inside
            .filter(|&id| matches!(self.tree.kind(id), Kind::Binding { .. }))
            .filter_map(|id| self.file.names.variable(id))
            .collect();
        // With several, nobody knows which one has it.
        if let [variable] = Vec::from_iter(variables)[..] {
            self.follow(&mut stay, variable);
        }
        stay
    }

    /// For `target = value`. If the target is a field, nobody knows how long that is there.
    fn in_target(&self, target: NodeId) -> Stay {
        let Some(variable) = self.file.names.variable(target) else {
            return self.until(self.root);
        };
        // In another build, it can be one from further outside, which lives longer.
        let names = &self.file.names;
        let variable = names.each_version(variable).last().unwrap_or(variable);
        let mut around = self.tree.around(names.created_at(variable));
        let block = around.find(|&id| matches!(self.tree.kind(id), Kind::Block { .. }));
        let mut stay = self.until(block.unwrap_or(self.root));
        self.follow(&mut stay, variable);
        stay
    }

    /// Finds where a value leaves its variable.
    fn follow(&self, stay: &mut Stay, variable: VariableId) {
        for &node in self.file.names.uses_of(variable) {
            let mut closure = None;
            let mut around = self.tree.around(node);
            let is_here = around.any(|id| {
                if id != self.root && Order::is_root(self.tree.kind(id)) {
                    closure = Some(id);
                }
                id == self.root
            });
            let parent = self.tree.node(node).parent;
            let (true, Some(parent)) = (is_here, parent) else {
                continue;
            };
            let mut moved = self.until(self.root);
            self.take_apart(&mut moved, parent, node, node);
            if self.takes(parent, node) {
                moved.next.insert(node);
            }
            match closure {
                Some(closure) => {
                    let is_moved = !moved.next.is_empty() || !moved.also.is_empty();
                    if is_moved || has_move(self.tree, closure) {
                        stay.next.insert(closure);
                    }
                }
                None => {
                    stay.next.extend(moved.next);
                    stay.also.extend(moved.also);
                    stay.without.extend(moved.without);
                }
            }
            if let Kind::Assign {
                target, op: None, ..
            } = self.tree.kind(parent)
                && *target == node
                && closure.is_none()
            {
                stay.ends.insert(parent);
            }
        }
        stay.without.sort_unstable();
    }

    /// If `around` compares `value` with patterns, their variables have it from then on. `before`
    /// is the part of `value` that we come from.
    fn take_apart(&self, stay: &mut Stay, around: NodeId, value: NodeId, before: NodeId) {
        let created = |pattern: NodeId| {
            let pattern = self.part_for(pattern, value, before);
            let inside = self.tree.inside(pattern);
            inside.filter(|&id| {
                matches!(self.tree.kind(id), Kind::Binding { .. }) && !is_ref(self.tree, id)
            })
        };
        match self.tree.kind(around) {
            Kind::Let {
                pattern,
                value: Some(from),
                ..
            }
            | Kind::LetCondition {
                pattern,
                value: from,
            } if *from == value => stay.next.extend(created(*pattern)),
            Kind::Match { on, arms } if *on == value => {
                for &arm in arms {
                    match self.tree.kind(arm) {
                        Kind::Arm {
                            pattern,
                            guard: Some(_),
                            body,
                        } => {
                            let known = stay.also.len();
                            stay.also.extend(created(*pattern));
                            // If the guard says no, the next arm can still get it.
                            if stay.also.len() > known {
                                stay.without.push(self.tree.node(*body).span);
                            }
                        }
                        Kind::Arm { pattern, .. } => stay.next.extend(created(*pattern)),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    /// The `a` of the pattern `(a, b)`, if the value is `(before, x)`.
    fn part_for(&self, pattern: NodeId, value: NodeId, before: NodeId) -> NodeId {
        match (self.tree.kind(pattern), self.tree.kind(value)) {
            (Kind::Pattern { path: None, parts }, Kind::List { items })
                if parts.len() == items.len() =>
            {
                let index = items.iter().position(|&item| item == before);
                index.map_or(pattern, |index| parts[index])
            }
            _ => pattern,
        }
    }

    /// Whether the code around a variable takes the value out of it.
    fn takes(&self, parent: NodeId, node: NodeId) -> bool {
        match self.tree.kind(parent) {
            Kind::Call { args, .. } => args.contains(&node),
            Kind::MethodCall {
                receiver,
                method,
                args,
                ..
            } => {
                let method = self.tree.text(*method);
                args.contains(&node)
                    || *receiver == node
                        && (keeps_it(method) || self.taken_by(parent, method) != Taken::No)
            }
            Kind::Macro { path, .. } => {
                let name = self.tree.kind(*path).name();
                let name = name.map_or("", |name| self.tree.text(name));
                // After the line `pin!(x);`, there is a new `x` that has the old one.
                macro_keeps_it(name) && !(name == "pin" && self.is_line(parent))
            }
            Kind::Assign { target, value, .. } => {
                let target = self.tree.node(*target).span;
                *value == node && self.tree.text(target) != "_"
            }
            Kind::Block { value, .. } => *value == Some(node),
            Kind::Arm { body, .. } => *body == node,
            Kind::For { over, .. } => *over == node,
            Kind::Named { .. } => {
                let around = self.tree.node(parent).parent;
                around.is_some_and(|id| matches!(self.tree.kind(id), Kind::New { .. }))
            }
            Kind::New { base, .. } => *base == Some(node),
            Kind::Await { .. }
            | Kind::Break { .. }
            | Kind::Cast { .. }
            | Kind::List { .. }
            | Kind::Repeat { .. }
            | Kind::OrReturn { .. }
            | Kind::Return { .. } => true,
            _ => false,
        }
    }

    /// What a method does with the value that it is called on.
    fn taken_by(&self, call: NodeId, method: &str) -> Taken {
        let call = Place {
            node: call,
            ..self.place
        };
        let functions = self.project.calls().named_targets(self.project, call);
        if functions.is_empty() {
            // Libraries have these for a value that is done.
            return match method {
                "close" | "commit" | "finish" | "rollback" => Taken::AndGone,
                _ => Taken::No,
            };
        }
        let takes_self = |&function: &Place| takes_self(self.project, function);
        if !functions.iter().all(takes_self) {
            return Taken::No;
        }
        let gives_back = |&function: &Place| result_holds(self.project, function, 0) == Some(true);
        match functions.iter().any(gives_back) {
            true => Taken::AndGivenBack,
            false => Taken::AndGone,
        }
    }

    /// Whether this is a line of its own, so nobody uses what it gives.
    fn is_line(&self, node: NodeId) -> bool {
        let parent = self.tree.node(node).parent;
        let parent = parent.map(|parent| self.tree.kind(parent));
        matches!(parent, Some(Kind::Block { body, .. }) if body.contains(&node))
    }

    fn block_of(&self, line: NodeId) -> NodeId {
        self.tree.node(line).parent.unwrap_or(self.root)
    }
}

/// What a method does with the value that it is called on.
#[derive(Clone, Copy, PartialEq)]
enum Taken {
    /// It only borrows it.
    No,
    AndGone,
    /// What it gives has it in it, as for `fn name(self, name: &str) -> Self`.
    AndGivenBack,
}

/// Whether what a method gives still holds the value it is called on, as `x.lock().unwrap()`
/// does.
pub fn keeps_it(method: &str) -> bool {
    // A copy lives on its own, and `as_str` only borrows.
    gives(method).is_some_and(|gives| gives != Gives::Same)
}

/// Whether a method gives back what it gets, as `condition.wait(guard)` does.
fn gives_back(method: &str) -> bool {
    matches!(
        method,
        "wait" | "wait_timeout" | "wait_timeout_while" | "wait_while"
    )
}

/// Whether what a function gives has its input in it. That is so for `Some(x)` and `Wrapper(x)`,
/// and mostly for the functions of a type, such as `Box::pin(x)` and `MutexGuard::map(x, ..)`.
fn keeps_input(tree: &Tree, callee: NodeId) -> bool {
    let Kind::Path { segments, .. } = tree.kind(callee) else {
        return false;
    };
    let is_type = |&name: &Span| tree.text(name).starts_with(char::is_uppercase);
    let name = segments.last().map_or("", |&name| tree.text(name));
    segments.iter().rev().take(2).any(is_type) || matches!(name, "new" | "timeout" | "timeout_at")
}

/// Whether this is a name such as `Some` or `Wrapper`, and not a function.
fn is_case(tree: &Tree, callee: NodeId) -> bool {
    let name = tree.kind(callee).name();
    name.is_some_and(|name| tree.text(name).starts_with(char::is_uppercase))
}

/// The same as [`keeps_input`] for a macro.
fn macro_keeps_it(name: &str) -> bool {
    matches!(name, "dbg" | "join" | "pin" | "try_join" | "vec")
}

/// Whether a closure or an `async` block is written with `move`.
fn has_move(tree: &Tree, closure: NodeId) -> bool {
    let tokens = tree.tokens(tree.node(closure).span).iter();
    let mut words = tokens.map(|&token| tree.text(token));
    words
        .by_ref()
        .take_while(|word| !matches!(*word, "|" | "||" | "{"))
        .any(|word| word == "move")
}

/// Whether a variable is written as `ref x`, so that it only borrows.
fn is_ref(tree: &Tree, variable: NodeId) -> bool {
    let start = tree.node(variable).span.start as usize;
    let before = tree.source()[..start].trim_end();
    let before = before.strip_suffix("mut").map_or(before, str::trim_end);
    let word = before.strip_suffix("ref");
    word.is_some_and(|rest| !rest.ends_with(|last: char| last.is_alphanumeric() || last == '_'))
}

/// The loop or block that a `break` or `continue` is about.
fn left_by(tree: &Tree, node: NodeId, wanted: Option<Span>) -> Option<NodeId> {
    let text = |label: Option<Span>| label.map(|label| tree.text(label));
    let mut around = tree.around(node);
    around.find(|&id| match *tree.kind(id) {
        Kind::Loop { label, .. } | Kind::While { label, .. } | Kind::For { label, .. } => {
            wanted.is_none() || text(label) == text(wanted)
        }
        Kind::Block { label, .. } => wanted.is_some() && text(label) == text(wanted),
        _ => false,
    })
}
