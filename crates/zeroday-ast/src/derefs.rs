//! What the project's own types lead to with `Deref`.
//!
//! A `struct Handle(Store)` with an `impl Deref` has all methods of the `Store`.

use std::collections::HashMap;

use crate::project::{File, FileId, Place};
use crate::{Kind, NodeId, Tree};

/// One type that a `Deref` leads to.
#[derive(Clone, Debug)]
pub struct Target {
    /// Where it is written.
    pub ty: Place,
    /// The field that it gives, such as `store` in `&self.store`. `None` if it does more.
    pub field: Option<String>,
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
                    field: field_in(tree, items),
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
                field: Some(match tree.kind(parts[0]).name() {
                    Some(name) => tree.text(name).to_owned(),
                    None => "0".to_owned(),
                }),
                definition: node,
                owner: None,
            });
            self.note(file, node, found);
        }
    }

    fn note(&mut self, file: &File, ty: NodeId, found: Option<Target>) {
        for name in file.names.globals(ty) {
            self.0.entry(name.clone()).or_default().push(found.clone());
        }
    }

    /// Whether a type has a `Deref`.
    pub fn has(&self, ty: &str) -> bool {
        self.0.contains_key(ty)
    }

    /// What a type leads to. Also `None` if that is not always the same, as with a `#[cfg]`.
    pub fn of(&self, ty: &str) -> Option<&Target> {
        match &self.0.get(ty)?[..] {
            [only] => only.as_ref(),
            _ => None,
        }
    }
}

/// The `store` in `fn deref(&self) -> &Store { &self.store }`, from what is in the `impl`.
fn field_in(tree: &Tree, items: &[NodeId]) -> Option<String> {
    let body = items.iter().find_map(|&item| match tree.kind(item) {
        Kind::Function { name, body, .. } if tree.text(*name) == "deref" => *body,
        _ => None,
    })?;
    let Kind::Block {
        body,
        value: Some(value),
        ..
    } = tree.kind(body)
    else {
        return None;
    };
    let Kind::Borrow { value, .. } = tree.kind(*value) else {
        return None;
    };
    let Kind::Field { of, name } = tree.kind(*value) else {
        return None;
    };
    let is_plain = body.iter().all(|id| id == value) && tree.text(tree.node(*of).span) == "self";
    is_plain.then(|| tree.text(*name).to_owned())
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
