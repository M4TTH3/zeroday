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
//! 2. `load` reads them.
//! 3. `engine` runs the rules on them.
//! 4. `zeroday-triage` asks an AI model which findings are false alarms.
//! 5. `issue` gives each finding a steady ID.
//! 6. `output` writes the results.
//!
//! `scan` does all but the first and the last. `questions` and `fix` try out
//! rules, and are not part of a scan.

mod check;
mod cli;
mod crash;
mod engine;
mod files;
mod fix;
mod git;
mod issue;
mod load;
mod output;
mod packages;
mod problem;
mod questions;
mod rule;
pub mod rules;
mod scan;
mod settings;
mod source;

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

/// Tests the code in the docs.
#[cfg(doctest)]
#[doc = include_str!("../../../README.md")]
#[doc = include_str!("../../../docs/rules.md")]
struct Docs;
