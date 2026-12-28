//! Our own rules for zeroday.

mod rules;

use zeroday::plugins;

fn main() -> std::process::ExitCode {
    zeroday::run(plugins![zeroday::rules::Unwrap, rules::NoExit])
}
