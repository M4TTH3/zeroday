//! Functions that a trait only promises, such as the `fn send(&self);` in `trait Mail`.

use super::same_name::{Others, count};
use super::{Calls, MAX_COMPARED, others};
use crate::{Certainty, Kind, Place, Project};

impl Project {
    /// For a function or constant in the `impl` of an own trait, the same one in the trait. That
    /// is where most people write what it is for.
    pub fn in_trait(&self, item: Place) -> Option<Place> {
        let file = self.file(item.file);
        let tree = &file.tree;
        let name = tree.text(tree.kind(item.node).name()?);
        let Kind::Impl {
            interface: Some(interface),
            ..
        } = *tree.kind(tree.node(item.node).parent?)
        else {
            return None;
        };
        let traits = file.names.globals(interface).iter();
        let mut found = traits
            .flat_map(|of| self.defined(&format!("{of}::{name}")))
            .copied();
        found.find(|&at| self.is_in_a_trait(at))
    }

    pub(super) fn is_in_a_trait(&self, item: Place) -> bool {
        let tree = &self.file(item.file).tree;
        let parent = tree.node(item.node).parent;
        parent.is_some_and(|parent| matches!(tree.kind(parent), Kind::Interface { .. }))
    }

    fn has_no_body(&self, function: Place) -> bool {
        let kind = self.file(function.file).tree.kind(function.node);
        matches!(kind, Kind::Function { body: None, .. })
    }
}

impl Calls {
    /// The functions that a call names without saying whose code runs, such as the `send` in
    /// `trait Mail` for `mail.send()` with a `mail: &dyn Mail`, and an `open` in `extern "C"`.
    ///
    /// If nobody wrote down what `mail` is, these are all methods without a body that have the
    /// name and that can be used there.
    pub fn declarations(&self, project: &Project, call: Place) -> (Vec<Place>, Certainty) {
        let file = project.file(call.file);
        let kind = file.tree.kind(call.node);
        let last = file.tree.kind(file.tree.name_node(call.node)).name();
        let last = last.map_or("", |name| file.tree.text(name));
        let is_one = |name: &str| self.in_traits.contains(name) || self.declared.contains_key(name);
        // Finding the type takes longer than comparing the name.
        if matches!(kind, Kind::MethodCall { .. }) && !is_one(last) && !is_one("$") {
            return (Vec::new(), Certainty::Sure);
        }
        let names = project.full_names(call);
        let is_it = |&at: &Place| project.has_no_body(at) || project.is_in_a_trait(at);
        let mut found: Vec<Place> = Vec::new();
        for name in &names {
            let Some((owner, method)) = name.rsplit_once("::") else {
                continue;
            };
            let direct = project.defined(name);
            found.extend(direct.iter().copied().take(MAX_COMPARED).filter(is_it));
            // What is a `dyn Store` also has the methods of a trait that `Store` needs.
            if direct.is_empty() && project.is_trait(owner) {
                for name in project.with_supertraits(vec![owner.to_owned()]) {
                    let of_trait = project.defined(&format!("{name}::{method}")).iter();
                    found.extend(of_trait.copied().filter(is_it));
                }
            }
        }
        let mut certainty = Certainty::Sure;
        if let Kind::MethodCall { args, .. } = kind
            && found.is_empty()
            && let Some(same) = self.declared.get(last)
            && project.known_method(call).is_none()
            && others(project, call, &names) == Others::Any
        {
            certainty = Certainty::SameName;
            let args = count(file, args);
            let fits = |at: &&Place| {
                let other = project.file(at.file);
                let Kind::Function { params, .. } = other.tree.kind(at.node) else {
                    return false;
                };
                let inputs = params.get(1..).map(|params| count(other, params));
                other.tree.is_method(at.node)
                    && project.reach.is_open(&file.packages, &other.packages)
                    && inputs
                        .is_some_and(|inputs| args.is_none() || inputs.is_none() || inputs == args)
            };
            found.extend(same.iter().take(MAX_COMPARED).filter(fits));
        }
        found.sort_unstable();
        found.dedup();
        found.retain(|&at| project.can_mean(call, at));
        (found, certainty)
    }
}
