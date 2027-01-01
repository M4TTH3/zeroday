//! The value that some code takes its own from, such as the `x` of `&x` and `x.await`.
//!
//! In another language, fewer of these are there. Java only has signs, casts, fields and items.

use crate::{Kind, NodeId, Span, Tree};

/// How some code takes its value from the one [behind](Tree::behind) it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Through {
    /// `&x` and `&mut x`.
    Ref {
        /// Whether it can change the other one.
        is_mutable: bool,
    },
    /// `*x`, `!x` and `-x`, with the sign.
    Sign(Span),
    /// `x as u8`.
    Cast,
    /// `x.await`.
    Await,
    /// `x?`, which leaves the function for an error.
    OrLeave,
    /// `x.name`.
    Field(Span),
    /// `x[0]`, with the code of the `0`.
    Item(NodeId),
    /// `{ x }`.
    Block {
        /// Whether there is nothing else in it, and no label that somebody can leave it with.
        is_alone: bool,
    },
}

impl Tree {
    /// The code that some other code takes its value from, one step back. For `&x`, that is the
    /// `x`.
    ///
    /// `None` for code that makes a value of its own, and for a call. [`Tree::call`] has those.
    pub fn behind(&self, code: NodeId) -> Option<(NodeId, Through)> {
        Some(match *self.kind(code) {
            Kind::Borrow { mutable, value } => (
                value,
                Through::Ref {
                    is_mutable: mutable,
                },
            ),
            Kind::Unary { op, value } => (value, Through::Sign(op)),
            Kind::Cast { value, .. } => (value, Through::Cast),
            Kind::Await { value } => (value, Through::Await),
            Kind::OrReturn { value } => (value, Through::OrLeave),
            Kind::Field { of, name } => (of, Through::Field(name)),
            Kind::Index { of, index } => (of, Through::Item(index)),
            Kind::Block {
                label,
                ref body,
                value: Some(value),
            } => {
                let is_alone = label.is_none() && body.is_empty();
                (value, Through::Block { is_alone })
            }
            _ => return None,
        })
    }

    /// The `x` for `&x` and `&mut x`, and all other code as it is.
    pub fn without_ref(&self, code: NodeId) -> NodeId {
        match self.behind(code) {
            Some((value, Through::Ref { .. })) => value,
            _ => code,
        }
    }
}
