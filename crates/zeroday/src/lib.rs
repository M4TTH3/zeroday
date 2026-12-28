//! Scans a folder of Rust code and writes one JSON file for each issue.
//!
//! To use your own rules, make a program that passes them to [`run`]:
//!
//! ```no_run
//! use zeroday::{plugins, rules};
//!
//! fn main() -> std::process::ExitCode {
//!     zeroday::run(plugins![rules::Unwrap])
//! }
//! ```
//!
//! [`sdk`] has everything to write a rule, and [`check`] tests one.
//!
//! A scan goes through these modules in order:
//!
//! 1. `files` finds the files.
//! 2. `scan` reads them.
//! 3. `engine` runs the rules.
//! 4. `issue` gives each finding a steady ID.
//! 5. `output` writes the results.

mod check;
mod cli;
mod engine;
mod files;
mod issue;
mod output;
mod packages;
pub mod rules;
mod scan;

pub use check::{Check, check};
pub use cli::run;
pub use zeroday_sdk as sdk;

/// Makes the list of rules for [`run`].
#[macro_export]
macro_rules! plugins {
    ($($rule:expr),* $(,)?) => {
        Vec::from([$(Box::new($rule) as Box<dyn $crate::sdk::Plugin>),*])
    };
}
