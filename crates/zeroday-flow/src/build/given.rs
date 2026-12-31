//! Finds out which parts of its inputs a function still gives back, such as `self.store` after
//! `fn store(&self) -> &Store { &self.store }`. So `app.store().add(name)` changes `app.store`,
//! and nothing else of the `app`.

use std::collections::HashSet;

use zeroday_ast::{Kind, NodeId, Place};

use super::{Builder, Link, MAX_TARGETS, OpenCall, Setting};
use crate::graph::{Access, Action, Given, Value, Var};

/// What is in the result of a function. `None` if that is too much to say.
pub fn given_back(
    about: Setting,
    constants: &HashSet<NodeId>,
    function: Place,
) -> Option<Vec<Given>> {
    let (builder, result) = Builder::read(about, constants, function, true)?;
    builder.given_in(result)
}

impl Builder<'_> {
    /// Lets an input lead to itself. So everything that is made of it leads there too, also if
    /// this function only moves it on, as in `fn new(out: W) -> Self { Writer { out } }`.
    pub(super) fn mark_input(&mut self, input: Var, param: NodeId) {
        let itself = Link {
            is_shared: self.access(param) == Access::Read,
            ..Link::whole(input)
        };
        self.note(input).targets.push(itself);
    }

    /// The parts of the inputs that are in the result.
    fn given_in(&self, result: Var) -> Option<Vec<Given>> {
        let start = Link::whole(result);
        let mut found = Vec::new();
        let mut seen = HashSet::new();
        let mut todo = vec![start];
        while let Some(link) = todo.pop() {
            for next in self.behind_part(link) {
                if !seen.insert((next.at, next.to, next.part, next.is_shared)) {
                    continue;
                }
                if seen.len() > MAX_TARGETS {
                    return None;
                }
                let inputs = self.inputs_of(next.to);
                found.extend(inputs.map(|(input, access)| Given {
                    at: next.at,
                    input,
                    part: next.part,
                    is_an_item: next.is_an_item,
                    access: match (next.is_shared, access) {
                        (true, _) => Access::Read,
                        (false, Access::Read) => Access::Write,
                        (false, access) => access,
                    },
                }));
                todo.push(next);
            }
        }
        (!self.is_cut).then_some(found)
    }

    /// The numbers that an input can have, and what this function can do with it.
    fn inputs_of(&self, var: Var) -> impl Iterator<Item = (usize, Access)> {
        self.steps.iter().filter_map(move |step| match step.action {
            Action::Input(input, number) if input == var => Some((number, self.access(step.node))),
            _ => None,
        })
    }

    fn access(&self, param: NodeId) -> Access {
        match *self.tree.kind(param) {
            Kind::Param { mutable: true, .. } => Access::Write,
            Kind::Param { pattern, ty, .. }
                if self.tree.is_behind_reference(ty.unwrap_or(pattern)) =>
            {
                Access::Read
            }
            _ => Access::AsGiven,
        }
    }

    /// What the result of a call is still a part of, if we know what all of its functions give.
    pub(super) fn links_through(&self, open: &OpenCall) -> Option<Vec<Link>> {
        let given = self.given.get(&open.node)?;
        let links = given.iter().flat_map(|given| {
            let Some(&Value::In(var, node, part)) = open.values.get(given.input) else {
                return Vec::new();
            };
            let is_lent = self.is_borrowed(node) || self.notes[var.0 as usize].belongs_to_caller;
            let itself = Link {
                at: given.at,
                part: self.typed(node, part).then(given.part),
                is_an_item: self.is_an_item(node) || given.is_an_item,
                ..Link::whole(var)
            };
            let mut links = self.behind_part(itself);
            links.push(Link {
                is_shared: !is_lent,
                ..itself
            });
            for link in &mut links {
                match given.access {
                    Access::Read => link.is_shared = true,
                    Access::Write => link.is_shared = false,
                    Access::AsGiven => {}
                }
            }
            links
        });
        Some(links.collect())
    }

    /// The same as a link says, but about what is directly behind the variable that it leads to.
    fn behind_part(&self, link: Link) -> Vec<Link> {
        let note = &self.notes[link.to.0 as usize];
        let next = note.targets.iter().chain(&note.owner);
        let next = next.filter_map(|next| next.read(link.part, self.about.fields));
        let next = next.map(|next| Link {
            at: link.at.then(next.at).all_of_it(),
            is_an_item: link.is_an_item || next.is_an_item,
            is_shared: link.is_shared || next.is_shared,
            ..next
        });
        next.collect()
    }
}
