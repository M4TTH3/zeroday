//! The rules that come with zeroday.
//!
//! Five of them follow what a visitor of a website sends, up to where it does harm.
//! They know axum, actix-web, rocket and other web frameworks. [`ArchivePath`] does
//! the same with what is in an archive, such as a zip file. [`HugeAllocation`] follows
//! numbers out of a file or message, up to where they decide how much memory is used.
//! [`PanicOnInput`] follows them to where the program panics if there is less data.
//! [`FixedTempFile`] follows the name of a file in `/tmp` to the place that makes the file.
//!
//! [`SecretInLog`], [`IncompleteAddressCheck`], [`NoCertificateCheck`] and
//! [`EndlessNesting`] do not follow data. They look at names, types and calls.
//! [`SendWithoutBound`] and [`UninitializedMemory`] look at `unsafe` code.
//!
//! [`Decision`] checks something your own team decided. [`Adjust`] changes any
//! rule for your project, such as which files it is about.

mod address;
mod adjust;
mod allocation;
mod archive;
mod bound;
mod certificate;
mod command;
mod decision;
mod limit;
mod nesting;
mod panic;
mod path;
mod redirect;
mod request;
mod secret;
mod sql;
mod temp;
mod uninit;
mod unwrap;

/// How many letters a function can have if a rule looks through all of it for every call in
/// there. That is about 800 lines. In longer ones a rule says that nothing makes the call
/// safe. Without this, a file with one very long function takes hours.
const LONG: usize = 30_000;

/// Macros that only write a line of text.
const LOGS: &[&str] = &[
    "debug", "eprintln", "error", "info", "log", "println", "trace", "warn",
];

pub use address::IncompleteAddressCheck;
pub use adjust::{Adjust, Adjusted, leave_out, with_limits};
pub use allocation::HugeAllocation;
pub use archive::ArchivePath;
pub use bound::SendWithoutBound;
pub use certificate::NoCertificateCheck;
pub use command::CommandInjection;
pub use decision::{Decision, Syntax};
pub use nesting::EndlessNesting;
pub use panic::PanicOnInput;
pub use path::PathTraversal;
pub use redirect::OpenRedirect;
pub use request::RequestForgery;
pub use secret::SecretInLog;
pub use sql::SqlInjection;
pub use temp::FixedTempFile;
pub use uninit::UninitializedMemory;
pub use unwrap::Unwrap;
