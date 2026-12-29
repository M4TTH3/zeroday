//! Scans with the rules for the projects of the benchmark.

fn main() -> std::process::ExitCode {
    zeroday::run(bench_rules::all())
}
