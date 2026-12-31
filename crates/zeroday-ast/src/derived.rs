//! Finds the traits that an attribute writes for a type.

use crate::{Kind, NodeId, Tree};

impl Tree {
    /// Every attribute of some code, also those in a `#[cfg_attr(..)]`, which look like a call or
    /// a path.
    pub(crate) fn attributes(&self, item: NodeId) -> Vec<NodeId> {
        let is_attribute = |id: &NodeId| matches!(self.kind(*id), Kind::Attribute { .. });
        let mut todo: Vec<NodeId> = self.extra(item).to_vec();
        todo.retain(is_attribute);
        let mut found = Vec::new();
        while let Some(attribute) = todo.pop() {
            found.push(attribute);
            let (Kind::Attribute { args, .. } | Kind::Call { args, .. }) = self.kind(attribute)
            else {
                continue;
            };
            let name = self.kind(self.name_node(attribute)).name();
            if name.is_some_and(|name| self.text(name) == "cfg_attr") {
                // The first one is the condition.
                todo.extend(args.iter().skip(1));
            }
        }
        found
    }

    /// The name of each trait that something like `#[derive(Debug, Clone)]` writes for a type.
    /// That also counts in a `#[cfg_attr(..)]`, and as `#[derivative(Debug(..))]` or
    /// `#[educe(Debug = ..)]`. Empty for code that is not a type.
    ///
    /// Each is a [`Kind::Path`], or the whole [`Kind::Named`] for `Debug = ..`.
    pub fn derived(&self, ty: NodeId) -> Vec<NodeId> {
        let mut found = Vec::new();
        if !matches!(self.kind(ty), Kind::TypeDef { .. }) {
            return found;
        }
        for attribute in self.attributes(ty) {
            let (Kind::Attribute { args, .. } | Kind::Call { args, .. }) = self.kind(attribute)
            else {
                continue;
            };
            let name = self.kind(self.name_node(attribute)).name();
            match name.map_or("", |name| self.text(name)) {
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
