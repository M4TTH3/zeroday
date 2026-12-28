//! Our own rules for zeroday.

mod rules;

use zeroday::plugins;
use zeroday::rules::{CommandInjection, PathTraversal, SqlInjection, Unwrap};

fn main() -> std::process::ExitCode {
    zeroday::run(plugins![
        SqlInjection,
        PathTraversal,
        CommandInjection,
        Unwrap,
        rules::NoExit,
    ])
}
