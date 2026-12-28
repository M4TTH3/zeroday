//! The rules that come with zeroday.
//!
//! Four of them follow what a visitor of a website sends, up to where it does harm.
//! They know axum, actix-web, rocket and other web frameworks. [`ArchivePath`] does
//! the same with what is in an archive, such as a zip file.
//!
//! [`Decision`] checks something your own team decided. [`InFiles`] says which files
//! a rule is about.

mod archive;
mod command;
mod decision;
mod path;
mod request;
mod scope;
mod sql;
mod unwrap;

pub use archive::ArchivePath;
pub use command::CommandInjection;
pub use decision::{Decision, Syntax};
pub use path::PathTraversal;
pub use request::RequestForgery;
pub use scope::{InFiles, Within, leave_out};
pub use sql::SqlInjection;
pub use unwrap::Unwrap;
