//! Turns findings into issues with steady IDs.

use std::collections::HashMap;

use serde::Serialize;
use sha2::{Digest, Sha256};
use zeroday_sdk::{Finding, Plugin, Step};

/// How many hex digits of the hash end up in an ID. Enough that nobody can make
/// two different findings with the same ID on purpose.
const HASH_LENGTH: usize = 32;

/// What should happen with an issue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
#[allow(dead_code, reason = "some are only used once questions are asked")]
pub enum Status {
    /// Report it.
    Open,
    /// Nobody is sure yet, so a person or an agent should look.
    NeedsReview,
    /// A false alarm.
    Dismissed,
    /// There was a question about it, and no answer. Treated like `Open`.
    Untriaged,
}

impl Status {
    pub const ALL: [Status; 4] = [
        Status::Open,
        Status::NeedsReview,
        Status::Dismissed,
        Status::Untriaged,
    ];

    /// The name used in the output.
    pub fn name(self) -> &'static str {
        match self {
            Status::Open => "open",
            Status::NeedsReview => "needs_review",
            Status::Dismissed => "dismissed",
            Status::Untriaged => "untriaged",
        }
    }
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
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub route: Vec<RouteStep>,
}

#[derive(Serialize)]
pub struct RouteStep {
    path: String,
    line: usize,
    code: String,
}

impl From<Step> for RouteStep {
    fn from(step: Step) -> Self {
        RouteStep {
            path: step.path,
            line: step.line,
            code: step.code,
        }
    }
}

/// Turns findings into issues. Each finding comes with the number of its rule.
///
/// An ID is made from the rule, file, function and code. It leaves out the line
/// number, so an old issue does not look new when code above it changes. Copies
/// of the same code in one function are numbered, so each gets its own ID.
pub fn give_ids(rules: &[Box<dyn Plugin>], mut findings: Vec<(usize, Finding)>) -> Vec<Issue> {
    // Copies are numbered from top to bottom, whatever order a rule used.
    findings.sort_by(|(rule_a, a), (rule_b, b)| {
        let place = |f: &Finding| (f.spot.path.clone(), f.spot.line);
        (place(a), rule_a).cmp(&(place(b), rule_b))
    });
    let mut seen: HashMap<String, usize> = HashMap::new();
    findings
        .into_iter()
        .map(|(number, finding)| {
            let rule = &rules[number];
            let spot = finding.spot;
            let parts = [rule.id(), &spot.path, &spot.function, &spot.signature];
            let copy = seen.entry(hash(&parts)).or_default();
            *copy += 1;
            let hash = hash(&[&parts[..], &[&copy.to_string()]].concat());
            Issue {
                id: format!("{}-{}", rule.id(), &hash[..HASH_LENGTH]),
                rule: rule.id(),
                message: finding.message,
                why: rule.why(),
                status: match finding.questions.is_empty() {
                    true => Status::Open,
                    false => Status::Untriaged,
                },
                path: spot.path,
                line: spot.line,
                function: spot.function,
                code: spot.code,
                route: finding.route.into_iter().map(RouteStep::from).collect(),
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
    use zeroday_sdk::Spot;

    use super::*;
    use crate::{plugins, rules::Unwrap};

    fn finding(function: &str, signature: &str, line: usize) -> (usize, Finding) {
        let spot = Spot {
            path: "src/lib.rs".into(),
            line,
            code: signature.into(),
            function: function.into(),
            signature: signature.into(),
            is_test: false,
        };
        let finding = Finding {
            spot,
            message: String::new(),
            route: Vec::new(),
            questions: Vec::new(),
        };
        (0, finding)
    }

    fn ids(findings: &[(usize, Finding)]) -> Vec<String> {
        let issues = give_ids(&plugins![Unwrap], findings.to_vec());
        issues.into_iter().map(|issue| issue.id).collect()
    }

    #[test]
    fn the_line_does_not_change_the_id() {
        assert_eq!(ids(&[finding("f", "x", 1)]), ids(&[finding("f", "x", 9)]));
    }

    #[test]
    fn everything_else_changes_the_id() {
        let mut other_file = finding("f", "x", 1);
        other_file.1.spot.path = "src/main.rs".into();
        let mut all = ids(&[
            finding("f", "x", 1),
            finding("g", "x", 1),
            finding("f", "y", 1),
            other_file,
        ]);
        all.sort();
        all.dedup();
        assert_eq!(all.len(), 4);
    }

    #[test]
    fn copies_are_numbered_from_top_to_bottom() {
        let (first, second) = (finding("f", "x", 1), finding("f", "x", 2));
        let sorted = ids(&[first.clone(), second.clone()]);
        assert_ne!(sorted[0], sorted[1]);
        assert_eq!(sorted, ids(&[second, first.clone()]));
        assert_eq!(sorted[0], ids(&[first])[0]);
    }

    #[test]
    fn hash_keeps_parts_apart() {
        assert_ne!(hash(&["ab", "c"]), hash(&["a", "bc"]));
    }

    #[test]
    fn ids_are_recognised() {
        assert!(is_id(&ids(&[finding("f", "x", 1)])[0]));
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

    #[test]
    fn status_names_match_the_json() {
        for status in Status::ALL {
            let json = serde_json::to_value(status).unwrap();
            assert_eq!(json, status.name());
        }
    }
}
