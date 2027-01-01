//! What somebody wrote down about a function or a type, such as its inputs and its fields.

use crate::{Kind, NodeId, Tree};

/// One input of a function or closure, such as `name: &str`.
#[derive(Clone, Copy, Debug)]
pub struct InputCode {
    /// The `name`, or what takes the value apart.
    pub pattern: NodeId,
    /// The `str`. Nobody has to write it for a closure, and a plain `self` has none.
    pub ty: Option<NodeId>,
    /// Whether the function can change what it gets.
    pub lent: Lent,
}

/// What a function can do with a value of its caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lent {
    /// It gets its own one, as in `name: String`. That is also the answer for `name: T`, where nobody
    /// knows if the `T` is a reference.
    Own,
    /// It can only look at it, as in `name: &str`.
    ToRead,
    /// It can change it, as in `name: &mut String`.
    ToWrite,
    /// The code does not say it, as for `|name|`, or the reference is further inside, as in
    /// `name: Option<&mut String>`.
    Unknown,
}

impl Tree {
    /// The inputs of a function or closure, with the `self`. Empty for other code.
    pub fn inputs(&self, function: NodeId) -> &[NodeId] {
        match self.kind(function) {
            Kind::Function { params, .. } | Kind::Closure { params, .. } => params,
            _ => &[],
        }
    }

    /// What is written for one of the [`inputs`](Tree::inputs). `None` for other code.
    pub fn input(&self, input: NodeId) -> Option<InputCode> {
        let Kind::Param {
            pattern,
            ty,
            mutable,
        } = *self.kind(input)
        else {
            return None;
        };
        let code = ty.unwrap_or(pattern);
        let says_nothing = ty.is_none() && !self.is_self_name(pattern);
        let has_mut = || {
            let mut words = self.tokens(self.node(code).span).iter();
            words.any(|&word| self.text(word) == "mut")
        };
        let lent = match mutable {
            true => Lent::ToWrite,
            false if says_nothing => Lent::Unknown,
            false if self.is_behind_reference(code) => Lent::ToRead,
            false if has_mut() => Lent::Unknown,
            false => Lent::Own,
        };
        Some(InputCode { pattern, ty, lent })
    }

    /// The type that a function or closure says it gives, such as the `u8` in `fn size() -> u8`.
    pub fn result(&self, function: NodeId) -> Option<NodeId> {
        match *self.kind(function) {
            Kind::Function { result, .. } | Kind::Closure { result, .. } => result,
            _ => None,
        }
    }

    /// The code of a function or closure. `None` for one that is only declared, and for other code.
    pub fn body(&self, function: NodeId) -> Option<NodeId> {
        match *self.kind(function) {
            Kind::Function { body, .. } => body,
            Kind::Closure { body, .. } => Some(body),
            _ => None,
        }
    }

    /// The fields of a struct or of one case of an enum, and the cases of an enum. `None` if this
    /// defines something else.
    pub fn parts(&self, ty: NodeId) -> Option<&[NodeId]> {
        match self.kind(ty) {
            Kind::TypeDef { parts, .. } | Kind::Variant { parts, .. } => Some(parts),
            _ => None,
        }
    }

    /// The `Other` in `type Name = Other`. `None` if this defines something else.
    pub fn aliased_type(&self, alias: NodeId) -> Option<NodeId> {
        match *self.kind(alias) {
            Kind::TypeAlias { ty, .. } => Some(ty),
            _ => None,
        }
    }
}
