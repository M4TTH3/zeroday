//! The command line.

use std::collections::HashSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use zeroday_sdk::Plugin;

use crate::engine;
use crate::files::printable;
use crate::issue::{Status, is_rule_id};
use crate::output::OutputFolder;
use crate::scan::{self, Report};

const FAILED: u8 = 1;
const ERROR: u8 = 2;

/// Finds issues in Rust code and writes them as JSON.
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
    /// if something went wrong. Only trust the results after a 0 or 1.
    Scan {
        /// The folder to scan.
        #[arg(default_value = ".")]
        folder: PathBuf,
        /// Where to write the results. Those of an earlier scan are replaced.
        #[arg(long)]
        out: PathBuf,
        /// Exit with 1 if there are issues with this status.
        #[arg(long, value_name = "STATUS")]
        fail_on: Option<FailOn>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
#[value(rename_all = "snake_case")]
enum FailOn {
    /// Any issue that is open or untriaged.
    Open,
    /// Those, and issues that need a review.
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

/// Runs the program with these rules, and gives its exit code.
///
/// See [`plugins!`](crate::plugins) for how to make the list.
pub fn run(rules: Vec<Box<dyn Plugin>>) -> ExitCode {
    let Command::Scan {
        folder,
        out,
        fail_on,
    } = Args::parse().command;

    let result = check_rules(&rules).and_then(|()| scan_folder(&folder, &out, &rules));
    // Nobody may be reading what we print, and that is no reason to fail.
    match result {
        Ok(report) => {
            let _ = print_summary(&mut io::stdout(), &report, &out);
            ExitCode::from(exit_code(&report, fail_on))
        }
        Err(error) => {
            let _ = writeln!(io::stderr(), "error: {}", printable(&format!("{error:#}")));
            ExitCode::from(ERROR)
        }
    }
}

fn exit_code(report: &Report, fail_on: Option<FailOn>) -> u8 {
    let is_bad = |status| fail_on.is_some_and(|fail_on| fail_on.matches(status));
    if report.rule_crashed {
        ERROR
    } else if report.issues.iter().any(|issue| is_bad(issue.status)) {
        FAILED
    } else {
        0
    }
}

/// Rule IDs end up in file names, and two rules with the same one would mix up
/// their issues.
fn check_rules(rules: &[Box<dyn Plugin>]) -> Result<()> {
    let mut seen = HashSet::new();
    for rule in rules {
        let id = rule.id();
        if !is_rule_id(id) {
            bail!("the rule ID {id:?} can only have lowercase letters, digits and dashes");
        }
        if !seen.insert(id) {
            bail!("two rules have the ID {id}");
        }
    }
    Ok(())
}

fn scan_folder(folder: &Path, out: &Path, rules: &[Box<dyn Plugin>]) -> Result<Report> {
    let root = folder
        .canonicalize()
        .with_context(|| format!("cannot open {}", folder.display()))?;
    if !root.is_dir() {
        bail!("{} is not a folder", folder.display());
    }
    let output = OutputFolder::prepare(out, &root)?;
    let report = engine::with_big_stacks(|| scan::scan(&root, rules))?;
    output.write(&report)?;
    Ok(report)
}

fn print_summary(to: &mut impl Write, report: &Report, out: &Path) -> io::Result<()> {
    writeln!(
        to,
        "Scanned {}, wrote {} to {}",
        count(report.files_scanned, "file"),
        count(report.issues.len(), "issue"),
        printable(&out.display().to_string())
    )?;
    for (status, number) in report.counts() {
        if number > 0 {
            writeln!(to, "  {number} {}", status.name())?;
        }
    }
    if report.rule_crashed {
        writeln!(to, "Error: a rule crashed, so the results are not complete")?;
    }
    if !report.problems.is_empty() {
        writeln!(
            to,
            "Warning: {}, listed in {}",
            count(report.problems.len(), "problem"),
            printable(&out.join("manifest.json").display().to_string())
        )?;
    }
    Ok(())
}

fn count(number: usize, thing: &str) -> String {
    let end = if number == 1 { "" } else { "s" };
    format!("{number} {thing}{end}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{plugins, rules::Unwrap};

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

    #[test]
    fn rule_ids_are_checked() {
        struct Named(&'static str);
        impl Plugin for Named {
            fn id(&self) -> &'static str {
                self.0
            }
        }
        assert!(check_rules(&plugins![Unwrap, Named("no-exit2")]).is_ok());
        assert!(check_rules(&plugins![Unwrap, Unwrap]).is_err());
        for id in ["", "../x", "No", "a b", "-a"] {
            assert!(check_rules(&plugins![Named(id)]).is_err(), "{id}");
        }
    }
}
