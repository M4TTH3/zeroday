//! The command line.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};

use crate::issue::Status;
use crate::output::OutputFolder;
use crate::scan::{self, Report};

const FINDINGS: u8 = 1;
const ERROR: u8 = 2;

/// Finds problems in Rust code and writes them as JSON.
#[derive(Parser)]
#[command(version)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Scan a folder and write one JSON file for each issue.
    ///
    /// Exits with 0 if the scan passes, 1 if --fail-on found something, and 2
    /// if the scan could not finish.
    Scan {
        /// The folder to scan.
        #[arg(default_value = ".")]
        folder: PathBuf,
        /// Where to write the results. Results of an earlier scan are replaced.
        #[arg(long)]
        out: PathBuf,
        /// Fail if there are issues like this.
        #[arg(long, value_name = "STATUS")]
        fail_on: Option<FailOn>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
#[value(rename_all = "snake_case")]
enum FailOn {
    /// Issues that are open or untriaged.
    Open,
    /// The same, and issues that nobody is sure about.
    NeedsReview,
}

impl FailOn {
    fn matches(self, status: Status) -> bool {
        match status {
            Status::Open | Status::Untriaged => true,
            Status::NeedsReview => matches!(self, FailOn::NeedsReview),
            Status::Dismissed => false,
        }
    }
}

/// Reads the command line, does what it says, and gives the exit code.
pub fn run() -> ExitCode {
    let Command::Scan {
        folder,
        out,
        fail_on,
    } = Args::parse().command;

    match scan_folder(&folder, &out) {
        Ok(report) => {
            print_summary(&report, &out);
            let failed = fail_on.is_some_and(|f| report.issues.iter().any(|i| f.matches(i.status)));
            ExitCode::from(if failed { FINDINGS } else { 0 })
        }
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::from(ERROR)
        }
    }
}

fn scan_folder(folder: &Path, out: &Path) -> Result<Report> {
    let folder = folder
        .canonicalize()
        .with_context(|| format!("cannot open {}", folder.display()))?;
    let output = OutputFolder::prepare(out)?;
    let report = scan::scan(&folder)?;
    output.write(&report)?;
    Ok(report)
}

fn print_summary(report: &Report, out: &Path) {
    println!(
        "Scanned {}, wrote {} to {}",
        count(report.files_scanned, "file"),
        count(report.issues.len(), "issue"),
        out.display()
    );
    for (status, number) in report.counts() {
        if number > 0 {
            println!("  {number} {}", status.name());
        }
    }
    if !report.problems.is_empty() {
        println!(
            "Warning: {} not fully checked, see {}",
            match report.problems.len() {
                1 => "1 path was".to_owned(),
                n => format!("{n} paths were"),
            },
            out.join("manifest.json").display()
        );
    }
}

fn count(number: usize, thing: &str) -> String {
    let end = if number == 1 { "" } else { "s" };
    format!("{number} {thing}{end}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untriaged_counts_as_open() {
        assert!(FailOn::Open.matches(Status::Untriaged));
    }

    #[test]
    fn only_needs_review_fails_on_unsure_issues() {
        assert!(!FailOn::Open.matches(Status::NeedsReview));
        assert!(FailOn::NeedsReview.matches(Status::NeedsReview));
    }

    #[test]
    fn dismissed_issues_never_fail() {
        assert!(!FailOn::NeedsReview.matches(Status::Dismissed));
    }

    #[test]
    fn counts_read_like_words() {
        assert_eq!(count(1, "file"), "1 file");
        assert_eq!(count(0, "file"), "0 files");
    }
}
