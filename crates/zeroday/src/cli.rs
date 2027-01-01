//! The command line.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand, ValueEnum};
use zeroday_scip::Index;
use zeroday_sdk::{Library, Plugin};
use zeroday_triage::{Missing, Status};

use crate::compare::{Commits, scan_since};
use crate::files::{self, Folder};
use crate::git::{self, Commit};
use crate::group::groups;
use crate::inner::inner;
use crate::issue::Issue;
use crate::libraries::LibraryFiles;
use crate::outline::outline;
use crate::output::OutputFolder;
use crate::problem::{one_line, printable};
use crate::questions::{self, Tried};
use crate::rule::Rule;
use crate::scan::{Options, Report};
use crate::settings::Settings;
use crate::source::is_rust;
use crate::{engine, fix};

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
        /// Only fail because of issues that this commit does not have.
        ///
        /// The commit is scanned too. All issues are still written, and `new`
        /// says which ones are new.
        #[arg(long, value_name = "COMMIT")]
        new_since: Option<String>,
        /// Only let comments ignore an issue if they are in this commit too.
        ///
        /// Use it for a change that nobody has approved yet, so that it cannot
        /// approve itself.
        #[arg(long, value_name = "COMMIT")]
        approved_in: Option<String>,
        /// Only run this rule. Can be used several times.
        ///
        /// It is faster while you write a rule. The manifest says how long each rule took.
        #[arg(long, value_name = "NAME")]
        rule: Vec<String>,
        /// Do not ask the AI model, so no code leaves this machine.
        #[arg(long)]
        no_triage: bool,
        /// Do not listen to comments that ignore an issue, or to anything in a rule or a
        /// library file that can hide a bug.
        ///
        /// Shows the bugs that they hide, along with more false alarms. Files that a
        /// rule leaves out stay out.
        #[arg(long)]
        strict: bool,
        /// Where to save the answers of the AI model. Normally ~/.cache/zeroday.
        ///
        /// It cannot be inside the scanned folder.
        #[arg(long, value_name = "FOLDER")]
        cache: Option<PathBuf>,
        /// A SCIP file about this code, from `rust-analyzer scip`. Can be used several
        /// times.
        ///
        /// It says what a method is where nobody wrote down the type, so there are
        /// fewer guesses. Make it in the scanned folder, after the last change. If
        /// features or systems change your types, give one for each, or it can hide a
        /// bug. rust-analyzer runs build scripts and macros, so only use it on code that
        /// you trust.
        #[arg(long, value_name = "FILE", conflicts_with = "strict")]
        index: Vec<PathBuf>,
    },
    /// Try the questions of each rule on its examples.
    ///
    /// This asks the AI model, so it needs ZERODAY_API_KEY.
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
    /// Write down how zeroday understands each function, to compare two versions of zeroday.
    ///
    /// `bench/same.sh` uses it. The text can change at any time.
    #[command(hide = true)]
    Inner {
        /// The folder to read.
        folder: PathBuf,
        /// Write down everything about the function or finding on this line, such as
        /// src/main.rs:12. Without it, there is only a short code for each text.
        #[arg(long, value_name = "PLACE")]
        at: Option<String>,
    },
    /// Show how zeroday reads some code, to see what a rule has to look for.
    Outline {
        /// Code such as 'text[..200]', a file, or a line of it such as src/main.rs:12.
        #[arg(allow_hyphen_values = true)]
        code: String,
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
            Status::Dismissed | Status::Unlikely | Status::Ignored => false,
        }
    }
}

/// Runs the program with these rules, and gives its exit code.
///
/// See [`plugins!`](crate::plugins) for how to make the list.
pub fn run(rules: Vec<Box<dyn Plugin>>) -> ExitCode {
    run_with(rules, [])
}

/// The same, with your own library files. They say what the calls of a library do that zeroday
/// does not know, and count before what it knows.
///
/// ```no_run
/// use zeroday::sdk::{Library, sends_to};
/// use zeroday::{plugins, rules};
///
/// fn billing() -> Library {
///     Library::rust("billing").method("billing::Client::fetch", sends_to(1))
/// }
///
/// fn main() -> std::process::ExitCode {
///     zeroday::run_with(plugins![rules::RequestForgery], [billing()])
/// }
/// ```
pub fn run_with(
    rules: Vec<Box<dyn Plugin>>,
    libraries: impl IntoIterator<Item = Library>,
) -> ExitCode {
    let command = Args::parse().command;
    let libraries = LibraryFiles::with(libraries.into_iter().collect());
    let result = Rule::read_all(&rules).and_then(|rules| do_it(command, rules, libraries?));
    result.map_or_else(
        |error| {
            let _ = writeln!(io::stderr(), "error: {}", printable(&format!("{error:#}")));
            ExitCode::from(ERROR)
        },
        ExitCode::from,
    )
}

/// Runs one command, and gives the exit code.
fn do_it(command: Command, rules: Vec<Rule>, libraries: LibraryFiles) -> Result<u8> {
    match command {
        Command::Scan {
            folder,
            out,
            fail_on,
            new_since,
            approved_in,
            rule,
            no_triage,
            strict,
            cache,
            index,
        } => {
            let start = Instant::now();
            let (rules, left_out) = only_these(rules, &rule)?;
            let root = open(&folder)?;
            let settings = match no_triage {
                true => None,
                false => Some(Settings::read(cache.as_deref(), Some(repo_of(&root)))?),
            };
            let source = Folder {
                root: &root,
                found: files::find(&root)?,
            };
            let indexes = index.iter().map(|path| read_index(&source, path));
            let indexes: Vec<Index> = indexes.collect::<Result<_>>()?;
            let libraries = match strict {
                true => libraries.strict()?,
                false => libraries,
            };
            let options = Options {
                triage: settings.as_ref().map(Settings::triage),
                indexes: &indexes,
                libraries: &libraries,
                trust_all: false,
                strict,
                with_comments: !strict,
                left_out: &left_out,
            };
            let new_since = new_since.as_deref();
            let commits = Commits::open(&root, new_since, approved_in.as_deref())?;
            let report = scan_folder(&source, &out, &rules, &options, &commits)?;
            // Nobody may be reading what we print, and that is no reason to fail.
            let _ = print_summary(&mut io::stdout(), &report, &out, start.elapsed(), new_since);
            Ok(exit_code(&report, fail_on))
        }
        Command::CheckQuestions { rule } => {
            let rules = match rule {
                Some(id) => vec![find_rule(rules, &id)?],
                None => rules,
            };
            check_questions(&rules, &libraries)
        }
        Command::CheckRule {
            rule,
            before,
            after,
            folder,
        } => {
            let rule = find_rule(rules, &rule)?;
            check_rule(rule, &libraries, &open(&folder)?, &before, &after)
        }
        Command::Inner { folder, at } => {
            print_inner(&rules, &libraries, &open(&folder)?, at.as_deref())
        }
        Command::Outline { code } => print_outline(&code),
    }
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

/// The code that belongs to a folder and that we do not trust.
fn repo_of(root: &Path) -> &Path {
    files::repo_around(root).unwrap_or(root)
}

fn find_rule<'a>(rules: Vec<Rule<'a>>, id: &str) -> Result<Rule<'a>> {
    let mut rules = rules.into_iter();
    rules
        .find(|rule| rule.id == id)
        .with_context(|| format!("there is no rule called {id}"))
}

/// The rules with these names, and the names of all others. Without names, that is every rule.
fn only_these<'a>(
    rules: Vec<Rule<'a>>,
    wanted: &[String],
) -> Result<(Vec<Rule<'a>>, Vec<&'static str>)> {
    if wanted.is_empty() {
        return Ok((rules, Vec::new()));
    }
    if let Some(unknown) = wanted
        .iter()
        .find(|id| rules.iter().all(|rule| rule.id != **id))
    {
        let known: Vec<&str> = rules.iter().map(|rule| rule.id).collect();
        bail!(
            "there is no rule called {unknown}. There are {}",
            known.join(", ")
        );
    }
    let is_wanted = |rule: &Rule| wanted.iter().any(|id| rule.id == id);
    let (rules, others): (Vec<_>, Vec<_>) = rules.into_iter().partition(is_wanted);
    Ok((rules, others.iter().map(|rule| rule.id).collect()))
}

fn check_questions(rules: &[Rule], libraries: &LibraryFiles) -> Result<u8> {
    // The rules can be in the repo they are for.
    let here = std::env::current_dir()?.canonicalize()?;
    let settings = Settings::read(None, files::repo_around(&here))?;
    let Tried { cards, failure } =
        engine::with_big_stacks(|| questions::try_all(rules, libraries, &settings.triage()));
    if let Some(what) = failure {
        for ((rule, question), card) in &cards {
            for note in card.broken_notes() {
                println!("{rule}, {question}: {note}");
            }
        }
        bail!("cannot try the questions: {what}");
    }
    if cards.is_empty() {
        println!("There are no examples to try");
    }
    for ((rule, question), card) in &cards {
        println!("{rule}, {question}\n{card}");
    }
    let is_bad = cards.values().any(|card| card.is_bad());
    Ok(if is_bad { FAILED } else { 0 })
}

fn print_outline(code: &str) -> Result<u8> {
    let outline = engine::with_big_stacks(|| outline(code))?;
    let warnings = outline
        .problems
        .iter()
        .map(|what| format!("Warning: {what}"));
    for line in warnings.chain(outline.parts) {
        // It can be long, so nobody may be reading all of it.
        let _ = writeln!(io::stdout(), "{}", one_line(&line));
    }
    Ok(0)
}

fn print_inner(
    rules: &[Rule],
    libraries: &LibraryFiles,
    root: &Path,
    at: Option<&str>,
) -> Result<u8> {
    let source = Folder {
        root,
        found: files::find(root)?,
    };
    let lines = engine::with_big_stacks(|| inner(&source, rules, libraries, at))?;
    let mut out = BufWriter::new(io::stdout().lock());
    for line in lines {
        writeln!(out, "{}", printable(&line))?;
    }
    out.flush()?;
    Ok(0)
}

fn check_rule(
    rule: Rule,
    libraries: &LibraryFiles,
    root: &Path,
    before: &str,
    after: &str,
) -> Result<u8> {
    let settings = Settings::read(None, Some(repo_of(root)))?;
    let (old, new) = (Commit::open(root, before)?, Commit::open(root, after)?);
    let result = engine::with_big_stacks(|| {
        fix::compare(rule, libraries, &old, &new, Some(settings.triage()))
    })?;
    // The answer has to be at the end, where one looks first.
    for problem in &result.problems {
        let line = format!("Warning: {} {}", problem.path, problem.what);
        println!("{}", one_line(&line));
    }
    for (what, issues) in [("fixed", &result.gone), ("new", &result.new)] {
        for issue in issues {
            let line = format!("{what}: {}:{} {}", issue.path, issue.line, issue.message);
            println!("{}", one_line(&line));
        }
    }
    if result.rule_crashed {
        bail!("the rule crashed");
    }
    if let Some(what) = &result.failure {
        bail!("some questions have no answer: {what}");
    }
    if result.is_less_checked {
        bail!("the fix has code that could not be checked, so nobody knows if it is quiet");
    }
    if result.same > 0 {
        println!("{} in both versions", count(result.same, "issue"));
    }
    if result.unlikely != (0, 0) {
        let (before, after) = result.unlikely;
        println!("Unlikely, so nobody would look at them: {before} before the fix, {after} after");
    }
    println!(
        "{}",
        match (result.gone.is_empty(), result.new.is_empty()) {
            (false, true) if result.has_moved =>
                "The rule finds the bug, but an unlikely issue is new, which can be the same bug",
            (false, true) => "The rule finds the bug, and is quiet about the fix",
            (true, _) => "Nothing that the rule reports went away with the fix",
            (false, false) => "The rule finds the bug, but also reports the fix",
        }
    );
    Ok(if result.is_good() { 0 } else { FAILED })
}

fn exit_code(report: &Report, fail_on: Option<FailOn>) -> u8 {
    let is_bad = |status| fail_on.is_some_and(|fail_on| fail_on.matches(status));
    let mut counted = report
        .issues
        .iter()
        .filter(|issue| issue.is_new != Some(false));
    let dropped = report
        .new_since
        .as_ref()
        .map_or(report.dropped, |new| new.dropped);
    // Nobody knows what a dropped finding was, so it counts as open.
    let was_dropped = dropped > 0 && is_bad(Status::Open);
    if report.rule_crashed {
        ERROR
    } else if was_dropped || counted.any(|issue| is_bad(issue.status)) {
        FAILED
    } else {
        0
    }
}

/// Fails if the code changed since. Then a method can be another one, and nothing in the
/// index would say so.
fn read_index(source: &Folder, path: &Path) -> Result<Index> {
    let about = || format!("cannot use the index {}", path.display());
    let (bytes, time) = files::read_any(path).with_context(about)?;
    let index = Index::read(&bytes).with_context(about)?;
    let is_code = |path: &&str| is_rust(path) || path.ends_with("Cargo.toml");
    let files = source.found.files.iter().map(String::as_str);
    let known = index.documents.iter().map(|document| &*document.path);
    let all = files.filter(is_code).chain(known);
    if let Some(changed) = files::changed_since(source.root, all, time) {
        let why = format!(
            "{changed} is newer than the index, or not in this folder. Make a new index in the \
             folder that you scan"
        );
        return Err(anyhow!(why)).with_context(about);
    }
    Ok(index)
}

fn scan_folder(
    source: &Folder,
    out: &Path,
    rules: &[Rule],
    options: &Options,
    commits: &Commits,
) -> Result<Report> {
    let root = source.root;
    let output = OutputFolder::prepare(out, repo_of(root))?;
    let report = engine::with_big_stacks(|| {
        let report = scan_since(source, rules, options, commits);
        let mut report = report.with_context(|| format!("cannot scan {}", root.display()))?;
        report.groups = groups(&report.issues);
        Ok::<_, anyhow::Error>(report)
    })?;
    output.write(&report, &git::prefix_of(root))?;
    Ok(report)
}

/// Whether the model wanted a function, and we do not know which one is meant.
fn an_index_can_help(issue: &Issue) -> bool {
    let mut helpers = issue.helpers.iter();
    issue.status == Status::Untriaged && helpers.any(|one| one.missing == Some(Missing::TooMany))
}

/// The groups to print. The manifest has more.
const MAX_GROUPS: usize = 3;

/// The rules to print, those with the most issues first.
const MAX_RULES: usize = 10;

/// Says how many issues each rule has, and on how many lines, for a list of rules with the
/// place of each issue. A rule with many issues in few places is often wrong about one
/// function.
fn by_rule<'a>(issues: impl Iterator<Item = (&'a str, (&'a str, usize))>) -> Vec<String> {
    let mut rules: BTreeMap<&str, Vec<(&str, usize)>> = BTreeMap::new();
    for (rule, place) in issues {
        rules.entry(rule).or_default().push(place);
    }
    let mut rules: Vec<_> = rules.into_iter().collect();
    rules.sort_by_key(|(_, places)| Reverse(places.len()));
    let more = rules.split_off(MAX_RULES.min(rules.len()));
    let mut lines: Vec<String> = rules
        .into_iter()
        .map(|(rule, places)| {
            let issues = count(places.len(), &format!("{rule} issue"));
            let places = places.into_iter().collect::<BTreeSet<_>>();
            format!("{issues} in {}", count(places.len(), "place"))
        })
        .collect();
    if !more.is_empty() {
        let issues = more.iter().map(|(_, places)| places.len()).sum();
        let (issues, rules) = (count(issues, "issue"), count(more.len(), "other rule"));
        lines.push(format!("{issues} from {rules}"));
    }
    lines
}

fn print_summary(
    to: &mut impl Write,
    report: &Report,
    out: &Path,
    time: Duration,
    new_since: Option<&str>,
) -> io::Result<()> {
    writeln!(
        to,
        "Scanned {} with {} in {:.1} s, wrote {} to {}",
        count(report.files_scanned, "file"),
        count(report.lines_scanned, "line"),
        time.as_secs_f64(),
        count(report.issues.len(), "issue"),
        printable(&out.display().to_string())
    )?;
    for (status, number) in report.counts() {
        if number > 0 {
            writeln!(to, "  {number} {}", status.name())?;
        }
    }
    if let (Some(new), Some(commit)) = (&report.new_since, new_since) {
        let issues = count(new.issues, "issue");
        writeln!(to, "  {issues} new since {}", one_line(commit))?;
    }
    // For one issue, it would only repeat what is above it.
    if report.issues.len() > 1 {
        let issues = report.issues.iter();
        for line in by_rule(issues.map(|i| (i.rule, (&*i.path, i.line)))) {
            writeln!(to, "{line}")?;
        }
    }
    for group in report.groups.iter().take(MAX_GROUPS) {
        let place = format!("{}:{}", group.path, group.line);
        let issues = group.issues.len();
        writeln!(
            to,
            "{issues} {} issues go through {}",
            group.rule,
            one_line(&place)
        )?;
    }
    let questions = &report.questions;
    if questions.asked + questions.saved > 0 {
        writeln!(
            to,
            "Requests to the AI model: {} sent{}, {} already answered",
            questions.asked,
            price(questions.cost.dollars),
            questions.saved
        )?;
    }
    let issues = report.issues.iter();
    let unclear = issues.filter(|issue| an_index_can_help(issue)).count();
    // With `--new-since`, only this scan would have the index, and old issues could look new.
    if unclear > 0 && report.index.is_none() && report.new_since.is_none() {
        writeln!(
            to,
            "{} untriaged because a name can mean too many functions. If you trust this \
             code, --index can help",
            match unclear {
                1 => "1 issue is".to_owned(),
                more => format!("{more} issues are"),
            }
        )?;
    }
    if let Some(what) = &questions.failure {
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

fn price(dollars: Option<f64>) -> String {
    match dollars.unwrap_or_default() {
        // The service did not say, or it was free.
        0.0 => String::new(),
        ..0.0001 => " for less than $0.0001".to_owned(),
        dollars => format!(" for ${dollars:.4}"),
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
    fn small_prices_are_not_zero() {
        assert_eq!(price(None), "");
        assert_eq!(price(Some(0.000_006)), " for less than $0.0001");
        assert_eq!(price(Some(0.01234)), " for $0.0123");
    }

    #[test]
    fn only_the_loudest_rules_are_listed() {
        let names: Vec<String> = (0..12).map(|n| format!("r{n}")).collect();
        // The first rule has 12 issues, and the last one has 1.
        let issues = names.iter().enumerate();
        let issues = issues.flat_map(|(n, rule)| vec![(&**rule, ("a.rs", n)); 12 - n]);
        let lines = by_rule(issues);
        assert_eq!(lines.len(), 11);
        assert_eq!(lines[0], "12 r0 issues in 1 place");
        assert_eq!(
            lines[9..],
            ["3 r9 issues in 1 place", "3 issues from 2 other rules"]
        );
    }

    #[test]
    fn counts_read_like_words() {
        assert_eq!(count(1, "file"), "1 file");
        assert_eq!(count(0, "file"), "0 files");
    }
}
