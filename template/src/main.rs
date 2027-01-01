//! Our own rules for zeroday.

mod libraries;
mod rules;

use zeroday::plugins;
use zeroday::rules::{ArchivePath, CommandInjection, PathTraversal, RequestForgery, SqlInjection};

fn main() -> std::process::ExitCode {
    let rules = plugins![
        SqlInjection,
        PathTraversal,
        CommandInjection,
        RequestForgery,
        ArchivePath,
        rules::NoExit,
    ];
    zeroday::run_with(rules, libraries::all())
}
