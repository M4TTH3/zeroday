//! Which traits a type has to have, as in `fn load<S: Store>` or `trait Store: Read`.

use std::collections::HashSet;

use crate::project::{File, Place, Project};
use crate::{Kind, NodeId};

/// How many traits one type can need. Real ones need a few, and this is looked at again for
/// each call.
const MAX_TRAITS: usize = 100;

/// Adds the full names of the traits in `: Read + Send`.
fn add_names(file: &File, bounds: NodeId, traits: &mut Vec<String>) {
    if let Kind::Other { children, .. } = file.tree.kind(bounds) {
        traits.extend(
            children
                .iter()
                .flat_map(|&id| file.names.globals(id))
                .cloned(),
        );
    }
}

impl Project {
    /// The traits that the code around `at` asks of a type parameter, and all that these need
    /// themselves.
    pub(crate) fn needed_traits(&self, at: Place, parameter: &str) -> Vec<String> {
        let file = self.file(at.file);
        let mut traits = Vec::new();
        for bound in file.tree.bounds(at.node, parameter).unwrap_or_default() {
            file.tree
                .each_child(bound, &mut |needs| add_names(file, needs, &mut traits));
        }
        self.with_supertraits(traits)
    }

    /// These traits and all that they need, such as `Read` for a `trait Store: Read`. What has
    /// a `Store` can call the methods of both.
    pub(crate) fn with_supertraits(&self, mut traits: Vec<String>) -> Vec<String> {
        let mut seen = HashSet::new();
        traits.retain(|name| seen.insert(name.clone()));
        let mut next = 0;
        while next < traits.len() && traits.len() < MAX_TRAITS {
            let mut more = Vec::new();
            for &place in self.defined(&traits[next]) {
                self.add_supertraits(place, &mut more);
            }
            traits.extend(more.into_iter().filter(|name| seen.insert(name.clone())));
            next += 1;
        }
        traits
    }

    fn add_supertraits(&self, definition: Place, traits: &mut Vec<String>) {
        let file = self.file(definition.file);
        let tree = &file.tree;
        if !matches!(tree.kind(definition.node), Kind::Interface { .. }) {
            return;
        }
        for &extra in tree.extra(definition.node) {
            match tree.kind(extra) {
                Kind::Other {
                    name: "trait_bounds",
                    ..
                } => add_names(file, extra, traits),
                // `trait Store where Self: Read` means the same.
                Kind::Other {
                    name: "where_clause",
                    children,
                } => {
                    for &predicate in children {
                        let mut parts = Vec::new();
                        tree.each_child(predicate, &mut |part| parts.push(part));
                        if let [about, bounds, ..] = parts[..]
                            && tree.text(tree.node(about).span) == "Self"
                        {
                            add_names(file, bounds, traits);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Whether this is the name of a trait of the project.
    pub(crate) fn is_trait(&self, full_name: &str) -> bool {
        let mut places = self.defined(full_name).iter();
        places.any(|at| {
            let kind = self.file(at.file).tree.kind(at.node);
            matches!(kind, Kind::Interface { .. })
        })
    }
}
