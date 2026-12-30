//! What the project's own types lead to with `Deref`.
//!
//! A `struct Handle(Store)` with an `impl Deref` has all methods of the `Store`.

use std::collections::HashMap;

use crate::project::{File, FileId, Place};
use crate::{Kind, NodeId};

/// One type that a `Deref` leads to.
#[derive(Clone, Copy, Debug)]
pub struct Target {
    /// Where it is written.
    pub ty: Place,
    /// The `impl` or the type with the `T` that it can use.
    pub definition: NodeId,
    /// The `Handle<T>` in `impl<T> Deref for Handle<T>`. A type with a `derive` has none.
    pub owner: Option<NodeId>,
}

/// What each type leads to, by its full name. It is `None` if nobody can tell from the code.
#[derive(Debug, Default)]
pub struct Derefs(HashMap<String, Vec<Option<Target>>>);

impl Derefs {
    pub fn add(&mut self, id: FileId, file: &File) {
        let tree = &file.tree;
        for &node in file.names.impls() {
            if let Kind::Impl {
                target,
                interface: Some(interface),
                items,
            } = tree.kind(node)
                && tree.kind(*interface).name().map(|name| tree.text(name)) == Some("Deref")
            {
                let written = items.iter().find_map(|&item| match tree.kind(item) {
                    Kind::TypeAlias { name, ty, .. } if tree.text(*name) == "Target" => Some(*ty),
                    _ => None,
                });
                let found = written.map(|ty| Target {
                    ty: Place { file: id, node: ty },
                    definition: node,
                    owner: Some(*target),
                });
                self.note(file, *target, found);
            }
        }
        for &node in file.names.definitions() {
            let Kind::TypeDef { parts, .. } = tree.kind(node) else {
                continue;
            };
            if !derives_it(file, node) {
                continue;
            }
            // With more fields, a `#[deref]` picks one.
            let found = match parts[..] {
                [field] => match tree.kind(field) {
                    Kind::FieldDef { ty, .. } => Some(*ty),
                    _ => None,
                },
                _ => None,
            };
            let found = found.map(|ty| Target {
                ty: Place { file: id, node: ty },
                definition: node,
                owner: None,
            });
            self.note(file, node, found);
        }
    }

    fn note(&mut self, file: &File, ty: NodeId, found: Option<Target>) {
        for name in file.names.globals(ty) {
            self.0.entry(name.clone()).or_default().push(found);
        }
    }

    /// Whether a type has a `Deref`.
    pub fn has(&self, ty: &str) -> bool {
        self.0.contains_key(ty)
    }

    /// What a type leads to. Also `None` if that is not always the same, as with a `#[cfg]`.
    pub fn of(&self, ty: &str) -> Option<Target> {
        match self.0.get(ty)?[..] {
            [only] => only,
            _ => None,
        }
    }
}

/// Whether a type has a `#[derive(Deref)]`, as some libraries offer.
fn derives_it(file: &File, ty: NodeId) -> bool {
    let tree = &file.tree;
    let extra = tree.extra(ty).iter();
    let mut attributes = extra.filter(|&&id| matches!(tree.kind(id), Kind::Attribute { .. }));
    attributes.any(|&id| {
        let words = tree.tokens(tree.node(id).span).iter();
        words.into_iter().any(|&word| tree.text(word) == "Deref")
    })
}
