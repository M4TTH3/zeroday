//! The `zeroday` program, with the rules it comes with.

use zeroday::{plugins, rules};

fn main() -> std::process::ExitCode {
    zeroday::run(plugins![
        rules::SqlInjection,
        rules::PathTraversal,
        rules::CommandInjection,
        rules::RequestForgery,
        rules::OpenRedirect,
        rules::ArchivePath,
        rules::HugeAllocation,
        rules::PanicOnInput,
        rules::FixedTempFile,
        rules::SecretInLog,
        rules::IncompleteAddressCheck,
        rules::NoCertificateCheck,
        rules::EndlessNesting,
        rules::SendWithoutBound,
        rules::UninitializedMemory,
    ])
}
