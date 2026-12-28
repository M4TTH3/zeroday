//! One shape for code from any language.
//!
//! A [`Tree`] holds one file. Every piece of code in it is a [`Node`] with a
//! [`Kind`]. Rules work with these, so they never see a parser.
//!
//! [`Names`] says what each name in a file refers to, and a [`Project`] connects
//! all files.

mod calls;
mod kind;
mod names;
mod project;
mod tree;
mod types;

pub use calls::Calls;
pub use kind::{Kind, Literal};
pub use names::{Definition, Meaning, Module, Names, VariableId};
pub use project::{File, FileId, Package, Place, Project};
pub use tree::{Node, NodeId, Span, Tree, TreeBuilder, Unread, Why};
pub use types::Type;
