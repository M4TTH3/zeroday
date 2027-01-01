//! Finds where a function has decided what it gives, if that is a yes or a no. See
//! [`Graph::answers`](crate::graph::Graph::answers).

use std::collections::HashSet;

use zeroday_ast::steps::{self, Const, Part, Shape, Sign, StepKind};
use zeroday_ast::{Kind, NodeId, Project, Tree};

use super::reading::Reading;
use super::{Builder, FIXED};
use crate::graph::{Test, Value};
use crate::library;

impl Builder<'_> {
    /// Whether a `?` gives the answer of the whole function here, which it does not in a closure.
    pub(super) fn is_outside(&self) -> bool {
        self.has_answers && self.exits.len() == 1
    }

    /// Here the function has an answer.
    fn decide(&mut self, is_yes: bool) {
        self.split(None);
        self.answers.push((self.current, is_yes));
    }

    /// A question says on each of its ways what the answer is.
    pub(super) fn says(&mut self, question: NodeId, is_yes: bool) {
        if self.to_answer.code.contains(&question) {
            self.decide(is_yes);
        }
    }

    /// The function ends with an error. That is a no.
    pub(super) fn fail(&mut self, node: NodeId, error: Option<Value>) {
        if let Some(error) = error {
            self.fail_with(node, error);
        }
        if self.is_outside() {
            self.decide(false);
        }
        if let Some(&exit) = self.exits.last() {
            self.go(exit.leave, None);
        }
    }

    /// Some code gives the result of the function. Remembers where that is a yes or a no.
    pub(super) fn answer(
        &mut self,
        reading: &Reading,
        node: NodeId,
        var: Option<steps::Var>,
        value: Value,
    ) -> Value {
        let maker = var.and_then(|var| reading.real_maker(var));
        let maker = maker.filter(|step| step.node == node);
        let is_not = maker.is_some_and(|step| match step.kind {
            StepKind::Op {
                sign: Sign::Written(sign),
                ..
            } => self.text(sign) == "!",
            _ => false,
        });
        // For `a && b` and `!a`, each way said it already.
        if is_not || var.is_some_and(|var| reading.is_an_answer(var)) {
            return FIXED;
        }
        let known = maker.and_then(|step| match &step.kind {
            StepKind::Const { value, .. } => match value {
                Const::Bool(is_yes) => Some(*is_yes),
                Const::Missing => Some(false),
                _ => None,
            },
            StepKind::Make {
                what: Shape::Result,
                parts,
                ..
            } => match parts[..] {
                [(Part::Ok | Part::Some, _)] => Some(true),
                [(Part::Error, _)] => Some(false),
                _ => None,
            },
            // The one of another library, such as `anyhow::Ok(x)`.
            StepKind::Call { .. } => match self.name_of(node) {
                Some("Ok" | "Some") => Some(true),
                Some("Err") => Some(false),
                _ => None,
            },
            _ => None,
        });
        if let Some(is_yes) = known {
            let value = self.if_picked(node, value);
            self.decide(is_yes);
            return value;
        }
        let (yes, no, after) = (self.new_block(), self.new_block(), self.new_block());
        let is_test = matches!(
            self.tree.kind(node),
            Kind::Binary { .. } | Kind::Unary { .. }
        );
        let value = match var.filter(|_| is_test) {
            // This is only a yes or a no.
            Some(var) => {
                self.ask(reading, var, yes, no);
                FIXED
            }
            None => {
                let value = self.if_picked(node, value);
                self.go(no, Some(Test::is(value, false)));
                self.go(yes, Some(Test::is(value, true)));
                value
            }
        };
        for (block, is_yes) in [(yes, true), (no, false)] {
            self.answers.push((block, is_yes));
            self.current = block;
            self.go(after, None);
        }
        self.current = after;
        value
    }
}

/// The code that gives the result of a function, if that is a yes or a no.
#[derive(Default)]
pub(super) struct Answers {
    /// In `if name.is_empty() { return false; } name.len() < 9`, those are the `false` and the
    /// comparison. In a `Result<bool, Error>`, it is what is in the `Ok(..)`, because an error is
    /// neither a yes nor a no there.
    pub code: HashSet<NodeId>,
    /// The `Ok(..)` around those.
    pub around: HashSet<NodeId>,
}

impl Answers {
    pub fn of(tree: &Tree, function: NodeId) -> Self {
        let code = answers_of(tree, function);
        let mut answers = Answers::default();
        if !answers_inside(tree, function) {
            answers.code = code;
            return answers;
        }
        for node in code {
            let call = tree.call(node).filter(|call| call.is_function());
            match (tree.last_name(node), call) {
                (Some("Ok" | "Some"), Some(call)) => {
                    answers.around.insert(node);
                    answers.code.extend(call.args.first());
                }
                (Some("Err" | "None"), call) if call.is_some() || tree.is_name(node) => {}
                _ => {
                    answers.code.insert(node);
                }
            }
        }
        answers
    }
}

/// Whether a function gives something like a `Result<bool, Error>`.
fn answers_inside(tree: &Tree, function: NodeId) -> bool {
    let Kind::Function {
        result: Some(result),
        ..
    } = *tree.kind(function)
    else {
        return false;
    };
    let is_named =
        |node: NodeId, name| tree.kind(node).name().map(|name| tree.text(name)) == Some(name);
    matches!(tree.kind(result), Kind::NamedType { types, .. }
        if types.first().is_some_and(|&inside| is_named(inside, "bool")))
}

/// See [`Answers::code`].
fn answers_of(tree: &Tree, function: NodeId) -> HashSet<NodeId> {
    let mut found = HashSet::new();
    let Kind::Function {
        body: Some(body),
        result: Some(result),
        ..
    } = *tree.kind(function)
    else {
        return found;
    };
    let result = tree.kind(result).name().map_or("", |name| tree.text(name));
    if !matches!(result, "bool" | "Option") && !library::can_have_an_error(result) {
        return found;
    }
    // The ends, and everything where a `return` can be.
    let mut ends = vec![body];
    let mut todo = vec![body];
    while let Some(node) = todo.pop() {
        match *tree.kind(node) {
            Kind::Closure { .. } | Kind::Async { .. } | Kind::Function { .. } => continue,
            Kind::Return { value: Some(value) } => ends.push(value),
            // In `if_chain! { .. then { return true; } }`, we cannot read when it says that.
            _ if tree.call(node).is_some_and(|call| call.is_macro()) => {
                let words = tree.tokens(tree.node(node).span).iter();
                let words = words.filter(|&&word| tree.text(word) == "return");
                let inside = tree.inside(node).map(|id| tree.kind(id));
                let known = inside.filter(|kind| matches!(kind, Kind::Return { .. }));
                if words.count() != known.count() {
                    return HashSet::new();
                }
            }
            _ => {}
        }
        tree.each_child(node, &mut |child| todo.push(child));
    }
    while let Some(node) = ends.pop() {
        match tree.kind(node) {
            // With a label, a `break` can give the value too.
            Kind::Block {
                label: None, value, ..
            } => ends.extend(value),
            Kind::If {
                then, otherwise, ..
            } => {
                ends.push(*then);
                ends.extend(otherwise);
            }
            Kind::Match { arms, .. } => ends.extend(arms),
            Kind::Arm { body, .. } => ends.push(*body),
            _ => {
                found.insert(node);
            }
        }
    }
    found
}

/// What a function can give in the middle of a macro. That is a yes or a no, see
/// [`Graph::answers`]. One of a library only stops with an error, as `ensure!` does.
pub(super) fn given_by_macro(project: &Project, name: &str) -> &'static [bool] {
    let mut seen = HashSet::from([name]);
    let mut todo = vec![name];
    while let Some(name) = todo.pop() {
        for at in project.macros(name) {
            let tree = &project.file(at.file).tree;
            let mut words = tree.tokens(tree.node(at.node).span).iter();
            while let Some(&word) = words.next() {
                let mut rest = words.clone().map(|&word| tree.text(word));
                match (tree.text(word), rest.next()) {
                    ("return", Some("false" | "None"))
                        if matches!(rest.next(), None | Some("}" | ";" | ",")) => {}
                    ("return", Some("Err")) => {}
                    ("return", _) => return &[true, false],
                    // `macro_rules! stop { () => { yes!() } }`
                    (other, Some("!"))
                        if !project.macros(other).is_empty() && seen.insert(other) =>
                    {
                        todo.push(other);
                    }
                    _ => {}
                }
            }
        }
    }
    &[false]
}
