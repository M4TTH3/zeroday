//! Operators such as `a + b` and `a[b]`, if the project says what they do, as with
//! `impl Add for Money`.

use super::{Call, Calls, Found};
use crate::std_types::operator;
use crate::{Kind, NodeId, Place, Project};

impl Calls {
    /// Remembers that the project has a method such as `add` from the trait `Add`.
    pub(super) fn note_operator(&mut self, interface: &str, method: &str) {
        if interface.eq_ignore_ascii_case(method) {
            self.operators.insert(method.to_owned());
        }
    }

    /// The method that an operator goes to. `None` if this is something else.
    pub(super) fn of_operator(&self, project: &Project, at: Place) -> Option<Found> {
        let (method, ..) = operator(&project.file(at.file).tree, at.node)?;
        Some(match self.operators.contains(method) {
            true => self.of_places(project, &project.operator_methods(at)),
            false => Found::default(),
        })
    }

    /// The operators in a function that go to a method of the project. Those in functions and
    /// constants defined inside it are not a part of it.
    pub(super) fn operators_in(&self, project: &Project, function: Place) -> Vec<Call> {
        match self.operators.is_empty() {
            true => Vec::new(),
            false => self.found_in(project, function, |at| self.of_operator(project, at)),
        }
    }

    /// All code in a function where `find` has something, without what is in the functions and
    /// constants inside it.
    pub(super) fn found_in(
        &self,
        project: &Project,
        function: Place,
        find: impl Fn(Place) -> Option<Found>,
    ) -> Vec<Call> {
        let mut found = Vec::new();
        let tree = &project.file(function.file).tree;
        let mut todo = vec![function.node];
        while let Some(node) = todo.pop() {
            let is_other = matches!(tree.kind(node), Kind::Function { .. } | Kind::Global { .. });
            if is_other && node != function.node {
                continue;
            }
            let targets = find(Place { node, ..function });
            if let Some(targets) = targets.filter(|found| !found.is_empty()) {
                found.push(Call {
                    node,
                    found: targets,
                    same_name: None,
                    is_too_common: false,
                });
            }
            tree.each_child(node, &mut |child: NodeId| todo.push(child));
        }
        found
    }
}
