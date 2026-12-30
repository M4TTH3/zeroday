//! Turns findings into issues with steady IDs.

use std::collections::HashMap;

use serde::Serialize;
use zeroday_sdk::{Finding, Step};
use zeroday_triage::{Answers, EvidenceInfo, HelperInfo, Status, Verdict};

use crate::rule::{Rule, is_rule_id};
use crate::seen::{Seen, hash};

/// How many hex digits of the hash end up in an ID. Enough that nobody can make
/// two different findings with the same ID on purpose.
const HASH_LENGTH: usize = 32;

/// What we know about a finding, apart from what it says itself.
pub struct Opinion {
    pub verdict: Verdict,
    /// Why a comment in the code ignores it.
    pub comment: Option<String>,
    pub seen: Seen,
}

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
    /// Whether an earlier commit did not have it. Only there if somebody asked.
    #[serde(rename = "new", skip_serializing_if = "Option::is_none")]
    pub is_new: Option<bool>,
    /// Why a comment in the code ignores it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    /// The status it has without that comment.
    #[serde(skip)]
    pub own_status: Status,
    /// The code that the status is about.
    #[serde(skip)]
    pub seen: Seen,
    /// How sure the AI model is of a yes to each question, from 0 to 1.
    #[serde(skip_serializing_if = "Answers::is_empty")]
    pub answers: Answers,
    /// How sure it is that the data never gets to the code, from 0 to 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wrong_route: Option<f64>,
    /// What may decide whether the code is safe, with what the model could not see of it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub helpers: Vec<HelperInfo>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub route: Vec<RouteStep>,
    /// Where the same data does the same harm later. One fix is for all of them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub more_uses: Vec<RouteStep>,
    /// What the AI model gets to see. It is long, so it comes last.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence: Option<EvidenceInfo>,
}

#[derive(Serialize)]
pub struct RouteStep {
    pub path: String,
    pub line: usize,
    pub code: String,
    /// What there is to say about this step, such as a guess.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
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

/// Gives each finding an ID. Each comes with the number of its rule.
///
/// An ID is made from the rule, file, function and code. If a route goes into
/// another function, the call that leads there and the function around it count
/// too. If it is a circle, so do the names of all functions or modules in it. A new place
/// that uses the same data also makes it another issue. The line
/// number is left out, so an issue keeps its ID when code above it changes. Copies of
/// the same code in one function are numbered, so each gets its own ID.
///
/// Sorts the findings, because copies are numbered from top to bottom.
pub fn give_ids(rules: &[Rule], findings: &mut [(usize, Finding)]) -> Vec<String> {
    findings.sort_by(|(rule_a, a), (rule_b, b)| {
        let a = (a.path(), a.range().start, rule_a);
        a.cmp(&(b.path(), b.range().start, rule_b))
    });
    let mut copies: HashMap<String, usize> = HashMap::new();
    findings
        .iter()
        .map(|(number, finding)| {
            let rule = &rules[*number];
            let mut parts = vec![
                rule.id,
                finding.path(),
                finding.function(),
                finding.signature(),
            ];
            if let Some(entry) = finding.entry() {
                parts.extend([entry.path(), entry.function(), entry.signature()]);
            }
            parts.extend(finding.circle().iter().map(String::as_str));
            let uses = finding.more_uses().iter();
            parts.extend(uses.flat_map(|step| [step.path(), step.function(), step.signature()]));
            let copy = copies.entry(hash(&parts)).or_default();
            *copy += 1;
            let hash = hash(&[&parts[..], &[&copy.to_string()]].concat());
            format!("{}-{}", rule.id, &hash[..HASH_LENGTH])
        })
        .collect()
}

/// Turns findings into issues. Each has an ID and an opinion.
pub fn issues(
    rules: &[Rule],
    findings: Vec<(usize, Finding)>,
    ids: Vec<String>,
    opinions: Vec<Opinion>,
) -> Vec<Issue> {
    let all = findings.into_iter().zip(ids).zip(opinions);
    all.map(|(((number, finding), id), opinion)| {
        let Opinion {
            verdict,
            comment,
            seen,
        } = opinion;
        let rule = &rules[number];
        Issue {
            id,
            rule: rule.id,
            message: message(&finding),
            why: rule.plugin.why(),
            status: match comment {
                Some(_) => Status::Ignored,
                None => verdict.status,
            },
            is_new: None,
            comment,
            own_status: verdict.status,
            seen,
            answers: verdict.answers,
            wrong_route: verdict.wrong_route,
            helpers: verdict.helpers,
            path: finding.path().to_owned(),
            line: finding.line(),
            function: finding.function().to_owned(),
            code: finding.code().to_owned(),
            route: finding.steps().iter().map(RouteStep::from).collect(),
            more_uses: finding.more_uses().iter().map(RouteStep::from).collect(),
            evidence: verdict.evidence,
        }
    })
    .collect()
}

/// What is wrong, with the other places that the same fix is for.
fn message(finding: &Finding) -> String {
    let message = finding.message();
    let Some((first, rest)) = finding.more_uses().split_first() else {
        return message.to_owned();
    };
    let more = match rest.len() {
        0 => String::new(),
        1 => " and 1 more place".to_owned(),
        count => format!(" and {count} more places"),
    };
    let (path, line) = (first.path(), first.line());
    format!("{message}. The same data also gets to {path}:{line}{more}")
}

/// Whether text has the shape of an ID, such as `unwrap-` and 32 hex digits.
pub fn is_id(text: &str) -> bool {
    let Some((rule, hash)) = text.rsplit_once('-') else {
        return false;
    };
    let is_hash = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
    is_rule_id(rule) && hash.len() == HASH_LENGTH && hash.bytes().all(is_hash)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{check, rules::Unwrap};

    fn find(path: &str, code: &str) -> Vec<(usize, Finding)> {
        let findings = check(Unwrap).file(path, code).run().into_iter();
        findings.map(|finding| (0, finding)).collect()
    }

    fn give(mut findings: Vec<(usize, Finding)>) -> Vec<String> {
        give_ids(&[Rule::read(&Unwrap).unwrap()], &mut findings)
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
