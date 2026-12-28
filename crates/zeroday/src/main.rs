//! The `zeroday` program, with the rules it comes with.

use zeroday::{plugins, rules};

fn main() -> std::process::ExitCode {
    zeroday::run(plugins![rules::Unwrap,])
}
