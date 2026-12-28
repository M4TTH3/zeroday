//! The rules that come with zeroday.
//!
//! Three of them follow what a visitor of a website sends, up to where it does
//! harm. They know axum, actix-web, rocket and other web frameworks.

mod command;
mod path;
mod sql;
mod unwrap;

pub use command::CommandInjection;
pub use path::PathTraversal;
pub use sql::SqlInjection;
pub use unwrap::Unwrap;
