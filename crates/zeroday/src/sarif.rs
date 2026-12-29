//! The issues in SARIF, a format that GitHub and many editors can show.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use zeroday_triage::Status;

use crate::issue::{Issue, RouteStep};
use crate::scan::Report;

/// GitHub refuses a file with more.
const MAX_ISSUES: usize = 25_000;

/// Turns the issues that somebody has to look at into SARIF. `prefix` is where the
/// scanned folder is in the git repo, such as `backend/`.
///
/// This has all that GitHub asks for in
/// <https://docs.github.com/en/code-security/reference/code-scanning/sarif-files/sarif-support-for-code-scanning>.
pub fn sarif(report: &Report, prefix: &str) -> Value {
    let issues = report.issues.iter();
    let mut issues: Vec<&Issue> = issues.filter(|issue| !issue.status.is_settled()).collect();
    issues.sort_by_key(|issue| issue.status != Status::Open);
    issues.truncate(MAX_ISSUES);
    let mut rules: BTreeMap<&str, Vec<&Issue>> = BTreeMap::new();
    for issue in &issues {
        rules.entry(issue.rule).or_default().push(issue);
    }
    let rules = rules.into_iter().map(|(id, issues)| rule(id, &issues));
    let results = issues.iter().map(|issue| result(issue, prefix));
    json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": { "driver": {
                "name": "zeroday",
                "informationUri": "https://github.com/M4TTH3/zeroday",
                "rules": rules.collect::<Vec<_>>(),
            }},
            "results": results.collect::<Vec<_>>(),
        }],
    })
}

/// Describes a rule by what it found.
fn rule(id: &str, issues: &[&Issue]) -> Value {
    // GitHub uses this as the title of each issue. Most rules only have one message.
    let mut messages = issues.iter().map(|issue| &*issue.message);
    let first = messages.next().filter(|message| is_title(message));
    let title = first.filter(|first| messages.all(|message| message == *first));
    let why = issues.iter().find_map(|issue| issue.why);
    let help = "The message of the issue says what is wrong.";
    json!({
        "id": id,
        "shortDescription": { "text": without_links(title.unwrap_or(id)) },
        "fullDescription": { "text": format!("Found by the rule {id}.") },
        "help": { "text": why.map_or(help.to_owned(), |why| format!("{help} More about it: {why}")) },
    })
}

/// Whether GitHub takes it as a title.
fn is_title(message: &str) -> bool {
    const MAX_LENGTH: usize = 1024;
    !message.trim().is_empty() && message.len() <= MAX_LENGTH
}

fn result(issue: &Issue, prefix: &str) -> Value {
    let message = match issue.message.trim() {
        "" => issue.rule,
        message => message,
    };
    let mut message = without_links(message);
    let mut unseen = issue.helpers.iter().filter(|one| one.missing.is_some());
    if let Some(helper) = unseen.next() {
        let more = match unseen.count() {
            0 => String::new(),
            more => format!(" and {more} more"),
        };
        let name = without_links(&helper.name);
        message += &format!(". The AI model did not see {name}{more}, which may matter here.");
    }
    let mut result = json!({
        "ruleId": issue.rule,
        "level": if issue.status == Status::Open { "error" } else { "warning" },
        "message": { "text": message },
        "locations": [{ "physicalLocation": place(prefix, &issue.path, issue.line) }],
        // So that GitHub knows it again when the code above it changes.
        "partialFingerprints": { "primaryLocationLineHash": issue.id },
    });
    if !issue.route.is_empty() {
        let steps = issue.route.iter().map(|step| step_of_route(step, prefix));
        let steps: Vec<Value> = steps.collect();
        result["codeFlows"] = json!([{ "threadFlows": [{ "locations": steps }] }]);
    }
    result
}

fn step_of_route(step: &RouteStep, prefix: &str) -> Value {
    let text = step.note.as_ref().unwrap_or(&step.code);
    json!({ "location": {
        "physicalLocation": place(prefix, &step.path, step.line),
        "message": { "text": without_links(text) },
    }})
}

/// A line of code. Without columns, the whole line counts.
fn place(prefix: &str, path: &str, line: usize) -> Value {
    json!({
        "artifactLocation": { "uri": as_link(&format!("{prefix}{path}")) },
        "region": { "startLine": line, "endLine": line },
    })
}

/// Text from the scanned code could have a link in it, such as `[Fix it](https://..)`.
fn without_links(text: &str) -> String {
    text.replace("](", "] (")
}

/// A path as a relative link.
fn as_link(path: &str) -> String {
    let mut link = String::new();
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            link.push(char::from(byte));
        } else {
            link.push_str(&format!("%{byte:02X}"));
        }
    }
    link
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_become_links() {
        assert_eq!(as_link("src/a-b_c.rs"), "src/a-b_c.rs");
        assert_eq!(
            as_link("c:/a b/%2F/ä?#.rs"),
            "c%3A/a%20b/%252F/%C3%A4%3F%23.rs"
        );
    }

    #[test]
    fn code_cannot_have_links() {
        assert_eq!(without_links("[Fix](https://a.b)"), "[Fix] (https://a.b)");
    }

    #[test]
    fn a_title_has_to_fit() {
        assert!(is_title("unwrap can crash"));
        assert!(!is_title(" "));
        assert!(!is_title(&"a".repeat(1025)));
    }
}
