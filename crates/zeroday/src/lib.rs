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
//! 2. `load` reads them, with what `index` says about their types.
//! 3. `engine` runs the rules on them.
//! 4. `issue` gives each finding a steady ID.
//! 5. `compare` picks which ways to show if there are thousands.
//! 6. `zeroday-triage` asks an AI model which findings are false alarms.
//! 7. `ignore` finds comments that ignore an issue.
//! 8. `compare` finds out which issues are new, with what `seen` remembers. Then `group`
//!    looks for a common cause.
//! 9. `output` writes the results, with the help of `sarif`.
//!
//! `scan` does the steps in between for `compare`, once for each version of the code.
//! `questions` and `fix` try out rules, and `outline` helps to write one. They are not part
//! of a scan.

mod check;
mod cli;
mod compare;
mod crash;
mod engine;
mod files;
mod fix;
mod git;
mod group;
mod ignore;
mod index;
mod inner;
mod issue;
mod libraries;
mod load;
mod outline;
mod output;
mod packages;
mod problem;
mod questions;
mod rule;
pub mod rules;
mod same;
mod sample;
mod sarif;
mod scan;
mod seen;
mod settings;
mod source;

pub use check::{Check, check};
pub use cli::{run, run_with};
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
