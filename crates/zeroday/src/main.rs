//! The `zeroday` program, with the rules it comes with.

use zeroday::{plugins, rules};

fn main() -> std::process::ExitCode {
    zeroday::run(plugins![
        rules::SqlInjection,
        rules::PathTraversal,
        rules::CommandInjection,
        rules::RequestForgery,
        rules::ArchivePath,
        rules::Unwrap,
    ])
}
