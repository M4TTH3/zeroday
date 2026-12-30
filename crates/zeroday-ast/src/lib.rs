//! One shape for code from any language.
//!
//! A [`Tree`] holds one file. Every piece of code in it is a [`Node`] with a
//! [`Kind`]. Rules work with these, so they never see a parser.
//!
//! [`Names`] says what each name in a file refers to, and a [`Project`] connects
//! all files.

mod calls;
mod circles;
mod condition;
mod ends;
mod exports;
mod format;
mod hidden;
mod kind;
mod known;
mod life;
mod modules;
mod names;
mod order;
mod passed_on;
mod project;
mod reach;
mod std_names;
mod std_types;
mod tree;
mod types;
mod unseen;
mod uses;

pub use calls::{Calls, Guess, Leads, MAX_TARGETS, Targets, is_text_or_list};
pub use circles::{Circles, Use};
pub use ends::{ExitKind, ends, macro_name};
pub use format::{FormatPart, holes};
pub use hidden::Hidden;
pub use kind::{Kind, Literal};
pub use known::{KnownMethods, NameAt};
pub use life::{keeps_it, while_alive};
pub use modules::{Package, clean_path};
pub use names::{Meaning, Names, VariableId};
pub use order::{After, Before, Order};
pub use project::{File, FileId, Place, Project};
pub use tree::{Choice, Marks, Node, NodeId, Span, Tree, TreeBuilder, Unread, Why};
pub use types::{TUPLE, Type, UNKNOWN_ERROR};
