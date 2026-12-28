//! Scans a folder of Rust code and writes one JSON file for each problem.
//!
//! A scan goes through these modules in order:
//!
//! 1. `files` finds the Rust files.
//! 2. `scan` reads them and runs the checks.
//! 3. `issue` gives each finding a steady ID.
//! 4. `output` writes the results.

mod cli;
mod files;
mod issue;
mod output;
mod scan;

pub use cli::run;
