//! The rules that come with zeroday.
//!
//! Four of them follow what a visitor of a website sends, up to where it does harm.
//! They know axum, actix-web, rocket and other web frameworks. [`ArchivePath`] does
//! the same with what is in an archive, such as a zip file.
//!
//! [`Decision`] checks something your own team decided. [`Adjust`] changes any
//! rule for your project, such as which files it is about.

mod adjust;
mod archive;
mod command;
mod decision;
mod path;
mod request;
mod sql;
mod unwrap;

pub use adjust::{Adjust, Adjusted, leave_out, with_limits};
pub use archive::ArchivePath;
pub use command::CommandInjection;
pub use decision::{Decision, Syntax};
pub use path::PathTraversal;
pub use request::RequestForgery;
pub use sql::SqlInjection;
pub use unwrap::Unwrap;
