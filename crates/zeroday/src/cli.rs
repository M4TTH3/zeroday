//! The command line.

use std::collections::HashSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand, ValueEnum};
use zeroday_sdk::{Limits, Plugin, Trust};
use zeroday_triage::Status;

use crate::files::{self, Folder, one_line, printable};
use crate::git::Commit;
use crate::issue::is_rule_id;
use crate::output::OutputFolder;
use crate::scan::{self, Options, Report};
use crate::settings::Settings;
use crate::{engine, fix, questions};

const FAILED: u8 = 1;
const ERROR: u8 = 2;

/// Finds issues in Rust code and writes them as JSON.
///
/// Some rules ask an AI model which findings are false alarms. For that, set
/// ZERODAY_API_KEY to a key from openrouter.ai.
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
        /// Do not ask the AI model, so no code leaves this machine.
        #[arg(long)]
        no_triage: bool,
        /// Where to save answers, such as ~/.cache/zeroday.
        #[arg(long, value_name = "FOLDER")]
        cache: Option<PathBuf>,
    },
    /// Try the questions of each rule on its examples.
    ///
    /// Exits with 1 if a question hides a real bug, or if a rule does not
    /// report one of its own examples.
    CheckQuestions {
        /// Only this rule.
        #[arg(long)]
        rule: Option<String>,
    },
    /// Try a rule on the code before and after a real fix.
    ///
    /// The rule should report something that is gone after the fix, and nothing
    /// new. Exits with 1 if it does not.
    CheckRule {
        /// The ID of the rule.
        rule: String,
        /// The last commit with the bug.
        #[arg(long, value_name = "COMMIT")]
        before: String,
        /// The commit that fixed it.
        #[arg(long, value_name = "COMMIT")]
        after: String,
        /// A folder in the git repo.
        #[arg(default_value = ".")]
        folder: PathBuf,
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
    let command = Args::parse().command;
    let rules: Vec<&dyn Plugin> = rules.iter().map(|rule| &**rule).collect();
    let result = check_rules(&rules).and_then(|()| match command {
        Command::Scan {
            folder,
            out,
            fail_on,
            no_triage,
            cache,
        } => {
            let root = open(&folder)?;
            let settings = match no_triage {
                true => None,
                false => Some(Settings::read(cache.as_deref(), Some(&root))?),
            };
            let report = scan_folder(&root, &out, &rules, settings.as_ref())?;
            // Nobody may be reading what we print, and that is no reason to fail.
            let _ = print_summary(&mut io::stdout(), &report, &out);
            Ok(exit_code(&report, fail_on))
        }
        Command::CheckQuestions { rule } => {
            let rules = match rule {
                Some(id) => vec![find_rule(&rules, &id)?],
                None => rules,
            };
            check_questions(&rules)
        }
        Command::CheckRule {
            rule,
            before,
            after,
            folder,
        } => check_rule(find_rule(&rules, &rule)?, &open(&folder)?, &before, &after),
    });
    result.map_or_else(
        |error| {
            let _ = writeln!(io::stderr(), "error: {}", printable(&format!("{error:#}")));
            ExitCode::from(ERROR)
        },
        ExitCode::from,
    )
}

/// The real path of a folder.
fn open(folder: &Path) -> Result<PathBuf> {
    let root = folder
        .canonicalize()
        .with_context(|| format!("cannot open {}", folder.display()))?;
    if !root.is_dir() {
        bail!("{} is not a folder", folder.display());
    }
    Ok(root)
}

fn find_rule<'a>(rules: &[&'a dyn Plugin], id: &str) -> Result<&'a dyn Plugin> {
    let rule = rules.iter().find(|rule| rule.id() == id);
    rule.copied()
        .with_context(|| format!("there is no rule called {id}"))
}

fn check_questions(rules: &[&dyn Plugin]) -> Result<u8> {
    let settings = Settings::read(None, None)?;
    let cards = engine::with_big_stacks(|| questions::try_all(rules, &settings.triage()));
    let cards = cards.map_err(|what| anyhow!("cannot try the questions: {what}"))?;
    if cards.is_empty() {
        println!("There are no examples to try");
    }
    for ((rule, question), card) in &cards {
        println!("{rule}, {question}\n{card}");
    }
    let is_bad = cards.values().any(|card| card.is_bad());
    Ok(if is_bad { FAILED } else { 0 })
}

fn check_rule(rule: &dyn Plugin, root: &Path, before: &str, after: &str) -> Result<u8> {
    let settings = Settings::read(None, Some(root))?;
    let (old, new) = (Commit::open(root, before)?, Commit::open(root, after)?);
    let result =
        engine::with_big_stacks(|| fix::compare(rule, &old, &new, Some(settings.triage())))?;
    for (what, issues) in [("fixed", &result.gone), ("new", &result.new)] {
        for issue in issues {
            let line = format!("{what}: {}:{} {}", issue.path, issue.line, issue.message);
            println!("{}", one_line(&line));
        }
    }
    if let Some(what) = &result.failure {
        println!("Warning: some questions have no answer: {what}");
    }
    if result.same > 0 {
        println!("{} in both versions", count(result.same, "other issue"));
    }
    println!(
        "{}",
        match (result.gone.is_empty(), result.new.is_empty()) {
            (false, true) => "The rule finds the bug, and is quiet about the fix",
            (true, _) => "The rule does not find what was fixed",
            (false, false) => "The rule finds the bug, but also reports the fix",
        }
    );
    Ok(if result.is_good() { 0 } else { FAILED })
}

fn exit_code(report: &Report, fail_on: Option<FailOn>) -> u8 {
    let is_bad = |status| fail_on.is_some_and(|fail_on| fail_on.matches(status));
    // Nobody knows what a dropped finding was, so it counts as open.
    let was_dropped = report.dropped > 0 && is_bad(Status::Open);
    if report.rule_crashed {
        ERROR
    } else if was_dropped || report.issues.iter().any(|issue| is_bad(issue.status)) {
        FAILED
    } else {
        0
    }
}

/// Finds mistakes in the rules before anything runs.
fn check_rules(rules: &[&dyn Plugin]) -> Result<()> {
    let mut seen = HashSet::new();
    for rule in rules {
        let id = rule.id();
        // The ID becomes part of file names.
        if !is_rule_id(id) {
            bail!("the rule ID {id:?} can only have lowercase letters, digits and dashes");
        }
        if !seen.insert(id) {
            bail!("two rules have the ID {id}");
        }
        if !rule.limits().are_valid() {
            bail!(
                "the limits of {id} are not allowed. It has to dismiss at {} to 1, and report \
                 below that",
                Limits::LOWEST_DISMISS
            );
        }
        let has_bugs = rule.examples().iter().any(|example| example.is_bug);
        if rule.trust() == Trust::Trusted && !has_bugs {
            bail!("{id} is trusted, but it has no examples of real bugs");
        }
    }
    Ok(())
}

fn scan_folder(
    root: &Path,
    out: &Path,
    rules: &[&dyn Plugin],
    settings: Option<&Settings>,
) -> Result<Report> {
    let output = OutputFolder::prepare(out, root)?;
    let found = files::find(root)?;
    let source = Folder {
        root,
        paths: found.files,
    };
    let options = Options {
        triage: settings.map(Settings::triage),
        trust_all: false,
    };
    let scan = || scan::scan(&source, rules, &options);
    let mut report =
        engine::with_big_stacks(scan).with_context(|| format!("cannot scan {}", root.display()))?;
    report.problems.extend(found.problems);
    report.problems.sort();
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
    if let Some(what) = &report.questions.failure {
        writeln!(
            to,
            "Warning: some questions have no answer: {}",
            printable(what)
        )?;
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
    use crate::rules::Unwrap;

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
        assert!(check_rules(&[&Unwrap, &Named("no-exit2")]).is_ok());
        assert!(check_rules(&[&Unwrap, &Unwrap]).is_err());
        for id in ["", "../x", "No", "a b", "-a"] {
            assert!(check_rules(&[&Named(id)]).is_err(), "{id}");
        }
    }
}
