//! Finds the traits that an attribute writes for a type.

use crate::{Kind, NodeId, Tree};

impl Tree {
    /// The name of each trait that something like `#[derive(Debug, Clone)]` writes for a type.
    /// That also counts in a `#[cfg_attr(..)]`, and as `#[derivative(Debug(..))]` or
    /// `#[educe(Debug = ..)]`. Empty for code that is not a type.
    ///
    /// Each is a [`Kind::Path`], or the whole [`Kind::Named`] for `Debug = ..`.
    pub fn derived(&self, ty: NodeId) -> Vec<NodeId> {
        let mut todo = match self.kind(ty) {
            Kind::TypeDef { .. } => self.extra(ty).to_vec(),
            _ => Vec::new(),
        };
        let mut found = Vec::new();
        while let Some(attribute) = todo.pop() {
            // One in a `#[cfg_attr(..)]` looks like a call.
            let (Kind::Attribute { args, .. } | Kind::Call { args, .. }) = self.kind(attribute)
            else {
                continue;
            };
            let name = self.kind(self.name_node(attribute)).name();
            match name.map_or("", |name| self.text(name)) {
                // The first one is the condition.
                "cfg_attr" => todo.extend(args.iter().skip(1)),
                "derivative" | "educe" => found.extend(args),
                // Such as `derive_where`.
                name if name.starts_with("derive") => found.extend(args),
                _ => {}
            }
        }
        found.sort_by_key(|&id| self.node(id).span.start);
        found.into_iter().map(|id| self.name_node(id)).collect()
    }

    /// Whether [`Tree::derived`] has a trait with one of these names. They have no `::` in
    /// them.
    pub fn derives(&self, ty: NodeId, is_wanted: impl Fn(&str) -> bool) -> bool {
        let names = self.derived(ty).into_iter();
        let mut names = names.filter_map(|id| self.kind(id).name());
        names.any(|name| is_wanted(self.text(name)))
    }
}
