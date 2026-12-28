//! The rules that come with zeroday.
//!
//! Three of them follow what a visitor of a website sends, up to where it does
//! harm. They know axum, actix-web, rocket and other web frameworks.
//!
//! [`Decision`] checks something your own team decided.

mod command;
mod decision;
mod path;
mod sql;
mod unwrap;

pub use command::CommandInjection;
pub use decision::{Decision, Syntax};
pub use path::PathTraversal;
pub use sql::SqlInjection;
pub use unwrap::Unwrap;
