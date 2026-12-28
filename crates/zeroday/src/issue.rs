//! Turns findings into issues with steady IDs.

use std::collections::HashMap;

use serde::Serialize;
use sha2::{Digest, Sha256};
use zeroday_sdk::{Finding, Step};
use zeroday_triage::{Answers, Status, Verdict};

use crate::rule::Rule;

/// How many hex digits of the hash end up in an ID. Enough that nobody can make
/// two different findings with the same ID on purpose.
const HASH_LENGTH: usize = 32;

/// A finding with an ID, as written to its own file.
#[derive(Serialize)]
pub struct Issue {
    pub id: String,
    pub rule: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<&'static str>,
    pub path: String,
    pub line: usize,
    pub function: String,
    pub code: String,
    pub status: Status,
    /// How sure the AI model is of a yes to each question, from 0 to 1.
    #[serde(skip_serializing_if = "Answers::is_empty")]
    pub answers: Answers,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub route: Vec<RouteStep>,
}

#[derive(Serialize)]
pub struct RouteStep {
    path: String,
    line: usize,
    code: String,
    /// What we had to guess.
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
}

impl From<&Step> for RouteStep {
    fn from(step: &Step) -> Self {
        RouteStep {
            path: step.path().to_owned(),
            line: step.line(),
            code: step.code().to_owned(),
            note: step.note().map(str::to_owned),
        }
    }
}

/// Turns findings into issues. Each finding comes with the number of its rule,
/// and `verdicts` has what we think of each.
///
/// An ID is made from the rule, file, function and code, and from the function
/// where its route starts if that is another one. It leaves out the line number, so an old issue does not look new when code above it changes. Copies
/// of the same code in one function are numbered, so each gets its own ID.
pub fn give_ids(
    rules: &[Rule],
    findings: Vec<(usize, Finding)>,
    verdicts: Vec<Verdict>,
) -> Vec<Issue> {
    let mut findings: Vec<_> = findings.into_iter().zip(verdicts).collect();
    // Copies are numbered from top to bottom, whatever order a rule used.
    findings.sort_by(|((rule_a, a), _), ((rule_b, b), _)| {
        let a = (a.path(), a.range().start, rule_a);
        a.cmp(&(b.path(), b.range().start, rule_b))
    });
    let mut seen: HashMap<String, usize> = HashMap::new();
    findings
        .into_iter()
        .map(|((number, finding), verdict)| {
            let rule = &rules[number];
            let mut parts = vec![
                rule.id,
                finding.path(),
                finding.function(),
                finding.signature(),
            ];
            let start = finding.steps().first();
            let start = start.map(|step| [step.path(), step.function()]);
            let own = [finding.path(), finding.function()];
            parts.extend(start.filter(|start| *start != own).into_iter().flatten());
            let copy = seen.entry(hash(&parts)).or_default();
            *copy += 1;
            let hash = hash(&[&parts[..], &[&copy.to_string()]].concat());
            Issue {
                id: format!("{}-{}", rule.id, &hash[..HASH_LENGTH]),
                rule: rule.id,
                message: finding.message().to_owned(),
                why: rule.plugin.why(),
                status: verdict.status,
                answers: verdict.answers,
                path: finding.path().to_owned(),
                line: finding.line(),
                function: finding.function().to_owned(),
                code: finding.code().to_owned(),
                route: finding.steps().iter().map(RouteStep::from).collect(),
            }
        })
        .collect()
}

/// Whether text has the shape of an ID, such as `unwrap-` and 32 hex digits.
pub fn is_id(text: &str) -> bool {
    let Some((rule, hash)) = text.rsplit_once('-') else {
        return false;
    };
    let is_hash = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
    is_rule_id(rule) && hash.len() == HASH_LENGTH && hash.bytes().all(is_hash)
}

/// Whether text can be the ID of a rule. It becomes part of a file name.
pub fn is_rule_id(text: &str) -> bool {
    let is_letter = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    (1..=100).contains(&text.len()) && !text.starts_with('-') && text.bytes().all(is_letter)
}

/// Hashes several texts. Each length is included, so ("ab", "c") and ("a", "bc")
/// give different results.
fn hash(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    let bytes = hasher.finalize();
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{check, rules::Unwrap};

    fn find(path: &str, code: &str) -> Vec<(usize, Finding)> {
        let findings = check(Unwrap).file(path, code).run().into_iter();
        findings.map(|finding| (0, finding)).collect()
    }

    fn give(findings: Vec<(usize, Finding)>) -> Vec<String> {
        let verdicts = vec![Verdict::without_answers(Status::Open); findings.len()];
        let issues = give_ids(&[Rule::read(&Unwrap).unwrap()], findings, verdicts).into_iter();
        issues.map(|issue| issue.id).collect()
    }

    fn ids(code: &str) -> Vec<String> {
        give(find("src/lib.rs", code))
    }

    #[test]
    fn the_line_does_not_change_the_id() {
        let moved = "// New.\n\nfn f() {\n    x\n        .unwrap()\n}";
        assert_eq!(ids("fn f() { x.unwrap() }"), ids(moved));
    }

    #[test]
    fn everything_else_changes_the_id() {
        let mut all = give(find("src/main.rs", "fn f() { x.unwrap() }"));
        for code in [
            "fn f() { x.unwrap() }",
            "fn g() { x.unwrap() }",
            "fn f() { y.unwrap() }",
        ] {
            all.extend(ids(code));
        }
        all.sort();
        all.dedup();
        assert_eq!(all.len(), 4);
    }

    #[test]
    fn copies_are_numbered_from_top_to_bottom() {
        let mut findings = find("src/lib.rs", "fn f() { x.unwrap(); x.unwrap(); }");
        let sorted = give(findings.clone());
        assert_ne!(sorted[0], sorted[1]);
        assert_eq!(sorted[0], ids("fn f() { x.unwrap(); }")[0]);
        findings.reverse();
        assert_eq!(sorted, give(findings));
    }

    #[test]
    fn hash_keeps_parts_apart() {
        assert_ne!(hash(&["ab", "c"]), hash(&["a", "bc"]));
    }

    #[test]
    fn ids_are_recognised() {
        assert!(is_id(&ids("fn f() { x.unwrap() }")[0]));
        let hash = "8c1e0f5a2b478c1e0f5a2b478c1e0f5a";
        assert!(is_id(&format!("sql-injection-{hash}")));
        for text in [
            "",
            "notes",
            "backup-202612271530",
            &format!("-{hash}"),
            &format!("../x-{hash}"),
            &format!("unwrap-{}", hash.to_uppercase()),
        ] {
            assert!(!is_id(text), "{text}");
        }
    }
}
