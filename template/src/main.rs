//! Our own rules for zeroday.

mod rules;

use zeroday::plugins;
use zeroday::rules::{ArchivePath, CommandInjection, PathTraversal, RequestForgery, SqlInjection};

fn main() -> std::process::ExitCode {
    zeroday::run(plugins![
        SqlInjection,
        PathTraversal,
        CommandInjection,
        RequestForgery,
        ArchivePath,
        rules::NoExit,
    ])
}
