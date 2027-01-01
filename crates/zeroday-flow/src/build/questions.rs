//! What is known on each way after a question, such as `if name == "admin"`.

use std::collections::HashSet;

use zeroday_ast::steps::{self, Sign, StepKind};
use zeroday_ast::{CallFact, File, Kind, Literal, NodeId, Project, Tree, VariableId};

use super::Builder;
use super::reading::{After, Reading};
use crate::fixed;
use crate::graph::{About, Test, Value};
use crate::letters;

/// `a == b` or `a != b`.
struct Comparison {
    node: NodeId,
    /// The code and the value of both.
    sides: [(NodeId, Value); 2],
    /// Whether the answer is a yes if they are the same.
    is_same: bool,
}

impl Builder<'_> {
    /// Goes on in `yes` if a value is true, and in `no` if not.
    pub(super) fn ask(&mut self, reading: &Reading, on: steps::Var, yes: usize, no: usize) {
        if let Some(Comparison {
            node,
            sides: [left, right],
            is_same,
        }) = self.comparison(reading, on)
        {
            if self.about.compared.contains(&self.place(node)) {
                let value = self.ask_about(node, vec![left.1, right.1], About::Compared);
                self.go(no, Some(Test::is(value, !is_same)));
                self.go(yes, Some(Test::is(value, is_same)));
                return;
            }
            if let Some((value, constant)) = self.compared(left, right) {
                let same = Some(Test {
                    value,
                    yes: None,
                    is_fixed: true,
                    fits: Some(constant),
                });
                let (is_it, is_not) = if is_same { (same, None) } else { (None, same) };
                self.go(no, is_not);
                self.go(yes, is_it);
                return;
            }
        }
        if let Some(test) = self.asked_before(reading, on) {
            self.earlier_tests += 1;
            self.read_code(test, After::Asks(yes, no), None);
            self.earlier_tests -= 1;
            return;
        }
        let value = reading.value(on);
        self.go(no, Some(Test::is(value, false)));
        self.go(yes, Some(Test::is(value, true)));
    }

    /// Whether a question is about the parts of what it asks, and not about its value.
    pub(super) fn asks_for_parts(&mut self, reading: &Reading, on: steps::Var) -> bool {
        let comparison = self.comparison(reading, on);
        let is_apart = comparison.is_some_and(|comparison| {
            let [left, right] = comparison.sides;
            self.about.compared.contains(&self.place(comparison.node))
                || self.compared(left, right).is_some()
        });
        is_apart || self.asked_before(reading, on).is_some()
    }

    /// The `a == b` or `a != b` that gives a value.
    fn comparison(&self, reading: &Reading, on: steps::Var) -> Option<Comparison> {
        let maker = reading.real_maker(on)?;
        let StepKind::Op {
            sign: Sign::Written(sign),
            args,
            ..
        } = &maker.kind
        else {
            return None;
        };
        let (&[left, right], is_same) = (&args[..], self.text(*sign) == "==") else {
            return None;
        };
        let side = |var| Some((reading.source(var)?, reading.value(var)));
        let is_it = is_same || self.text(*sign) == "!=";
        is_it.then_some(())?;
        Some(Comparison {
            node: maker.node,
            sides: [side(left)?, side(right)?],
            is_same,
        })
    }

    /// The code of a question that the function asked before, as for `if ok`.
    fn asked_before(&mut self, reading: &Reading, on: steps::Var) -> Option<NodeId> {
        let maker = reading.real_maker(on)?;
        let is_name = matches!(&maker.kind, StepKind::Copy { from, .. }
            if from.parts.is_empty() && reading.name_of(from.var).is_some());
        is_name.then(|| self.earlier_test(maker.node))?
    }

    /// The code of the test in `let ok = is_known(&name); if ok {}`. Gives `None` if the name
    /// can have changed since then.
    pub(super) fn earlier_test(&mut self, node: NodeId) -> Option<NodeId> {
        /// How many tests can be made of others, as in `let ok = !is_bad`.
        const MAX_DEPTH: usize = 3;

        if self.earlier_tests == MAX_DEPTH {
            return None;
        }
        let names = &self.file.names;
        let variable = names.variable(node)?;
        let created = names.created_at(variable);
        // After `#[cfg(test)] let ok = true;`, nobody asked anything in that build.
        let is_only = names.otherwise(variable).is_none();
        let is_fixed = matches!(
            self.tree.kind(created),
            Kind::Binding { mutable: false, .. }
        );
        if !is_only || !is_fixed {
            return None;
        }
        let around = self.tree.around(created).next()?;
        let Kind::Let {
            value: Some(test), ..
        } = *self.tree.kind(around)
        else {
            return None;
        };
        let is_test = matches!(
            self.tree.kind(test),
            Kind::Binary { .. }
                | Kind::Call { .. }
                | Kind::Macro { .. }
                | Kind::MethodCall { .. }
                | Kind::OrReturn { .. }
                | Kind::Unary { .. }
        );
        let mut used = self.tree.inside(test).filter_map(|id| names.variable(id));
        let changed = self.changed_inside.take();
        let changed =
            changed.unwrap_or_else(|| changed_inside(self.project, self.file, self.function));
        let mut is_same = |used: VariableId| {
            let created = names.created_at(used);
            let is_fixed = matches!(
                self.tree.kind(created),
                Kind::Binding { mutable: false, .. }
            );
            // `for user in users.iter_mut()` needs no `mut` to change the `user`.
            is_fixed
                && !is_a_way_to_change(self.tree, created)
                && !changed.contains(&used)
                && self.variable(created).is_none_or(|var| {
                    let note = &self.notes[var.0 as usize];
                    !note.is_shared && !note.belongs_to_caller && note.targets.is_empty()
                })
        };
        let is_same = used.all(|used| names.each_version(used).all(&mut is_same));
        self.changed_inside = Some(changed);
        (is_test && is_same).then_some(test)
    }

    /// The value and the constant in `sort == "name"`. Gives `None` if both can be anything.
    fn compared(&self, left: (NodeId, Value), right: (NodeId, Value)) -> Option<(Value, NodeId)> {
        let [one, other] = [left.0, right.0];
        let has_own = |node| {
            let fields = self.about.fields;
            fields.has_own_equality(self.project, self.place(node))
        };
        if has_own(one) || has_own(other) {
            return None;
        }
        let is_constant = |node| fixed::is_a_constant(self.project, self.place(node));
        match (is_constant(one), is_constant(other)) {
            (false, true) => Some((left.1, other)),
            (true, false) => Some((right.1, one)),
            _ => None,
        }
    }

    /// What is known if a value fits a pattern, and if it does not.
    pub(super) fn tests(&self, pattern: NodeId, value: Value) -> [Option<Test>; 2] {
        // Another error than `Err(Error::Closed)` does not mean that it is `Ok`.
        let not = self.is_yes(pattern).filter(|_| self.fits_any(pattern));
        let not = not.map(|yes| Test::is(value, !yes));
        [self.fits(pattern, value), not]
    }

    /// What is known if a value fits a pattern.
    pub(super) fn fits(&self, pattern: NodeId, value: Value) -> Option<Test> {
        let yes = self.is_yes(pattern);
        let is_fixed = fixed::is_a_fixed_pattern(self.project, self.place(pattern));
        (yes.is_some() || is_fixed || letters::has_a_character(self.tree, pattern)).then_some(
            Test {
                value,
                yes,
                is_fixed,
                fits: Some(pattern),
            },
        )
    }

    /// Whether a pattern such as `Err(_)` fits every `Err`.
    fn fits_any(&self, pattern: NodeId) -> bool {
        let Kind::Pattern { parts, .. } = self.tree.kind(pattern) else {
            return true;
        };
        parts.iter().all(|&part| match self.tree.kind(part) {
            Kind::Binding { inner, .. } => inner.is_none(),
            Kind::Pattern { path: None, parts } => parts.is_empty(),
            _ => false,
        })
    }

    /// Whether a pattern is for `true`, `Ok` or `Some`, or for the other one.
    fn is_yes(&self, pattern: NodeId) -> Option<bool> {
        let path = match self.tree.kind(pattern) {
            Kind::Pattern { path, .. } => (*path)?,
            Kind::Literal(Literal::Bool) => {
                return Some(self.text(self.tree.node(pattern).span) == "true");
            }
            _ => pattern,
        };
        match self.file.names.globals(path) {
            [name] if name == "Ok" || name == "Some" => Some(true),
            [name] if name == "Err" || name == "None" => Some(false),
            _ => None,
        }
    }
}

/// Whether a new name can change what it is about, as `user` in `for user in users.iter_mut()`
/// or in `let user = list.get_mut(0)?`.
fn is_a_way_to_change(tree: &Tree, created: NodeId) -> bool {
    let sources = tree.around(created).map(|id| match *tree.kind(id) {
        Kind::Let { value, .. } => value,
        Kind::LetCondition { value, .. } => Some(value),
        Kind::For { over, .. } => Some(over),
        Kind::Match { on, .. } => Some(on),
        // `users.iter_mut().for_each(|user| ..)`
        Kind::MethodCall { receiver, .. } => Some(receiver),
        _ => None,
    });
    let source = sources.flatten().next();
    source.is_some_and(|id| tree.text(tree.node(id).span).contains("mut"))
}

/// The variables with a part that the function changes, as in `user.name = name` and
/// `user.name.push('a')`.
fn changed_inside(project: &Project, file: &File, function: NodeId) -> HashSet<VariableId> {
    let tree = &file.tree;
    let changed = tree.inside(function).filter_map(|id| match tree.kind(id) {
        Kind::Assign { target, .. } => Some(*target),
        Kind::Borrow {
            value,
            mutable: true,
            ..
        } => Some(*value),
        Kind::MethodCall {
            receiver, method, ..
        } if project.effect_of(tree.text(*method)).is(CallFact::Fills) => Some(*receiver),
        _ => None,
    });
    let of = changed.filter_map(|mut node| {
        loop {
            node = match *tree.kind(node) {
                Kind::Field { of, .. } | Kind::Index { of, .. } => of,
                Kind::Unary { value, .. } => value,
                Kind::MethodCall { receiver, .. } => receiver,
                _ => return file.names.variable(node),
            }
        }
    });
    of.collect()
}
