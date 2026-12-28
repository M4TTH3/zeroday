//! Everything needed to write a zeroday rule.
//!
//! A rule is a type that implements [`Plugin`]. It gets the code through a
//! [`FileCx`] or [`ProjectCx`] and reports what it finds to [`Findings`].
//!
//! ```
//! use zeroday_sdk::{FileCx, Findings, Plugin};
//!
//! struct NoExit;
//!
//! impl Plugin for NoExit {
//!     fn id(&self) -> &'static str {
//!         "no-exit"
//!     }
//!
//!     fn check_file(&self, cx: &FileCx, out: &mut Findings) {
//!         for call in cx.calls("std::process::exit") {
//!             out.report(call, "return an error instead of stopping the program");
//!         }
//!     }
//! }
//! ```
//!
//! For anything the methods here do not cover, [`Code::kind`] gives direct
//! access to the tree. [`Code::outline`] shows what the tree of some code looks
//! like.

mod code;
mod context;
mod findings;
mod plugin;
mod text;

pub use code::{Code, Route};
pub use context::{FileCx, ProjectCx};
pub use findings::{Finding, Findings, Question, Spot, Step};
pub use plugin::Plugin;
pub use text::{TextHit, Texts};
pub use zeroday_ast::{Kind, Literal, NodeId, Type};
