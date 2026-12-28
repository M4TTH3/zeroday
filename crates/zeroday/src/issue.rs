//! Findings, and the steady IDs that turn them into issues.

use std::collections::HashMap;

use serde::Serialize;
use sha2::{Digest, Sha256};

/// How many letters of the hash end up in an ID.
const HASH_LENGTH: usize = 12;

/// What should happen with an issue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[allow(dead_code, reason = "Stage 1 only creates open issues")]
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

/// Something a check found.
#[derive(Clone)]
pub struct Finding {
    pub rule: &'static str,
    pub message: &'static str,
    pub path: String,
    pub line: usize,
    pub function: String,
    pub code: String,
    pub tokens: String,
    pub status: Status,
}

/// A finding with an ID, as written to its own file.
#[derive(Serialize)]
pub struct Issue {
    pub id: String,
    pub rule: &'static str,
    pub message: &'static str,
    pub path: String,
    pub line: usize,
    pub function: String,
    pub code: String,
    pub status: Status,
}

/// Turns findings into issues.
///
/// An ID is made from the rule, file, function and code. It leaves out the line
/// number, so an old issue does not look new when code above it changes. If the
/// same code appears twice in a function, each copy is counted.
pub fn give_ids(findings: Vec<Finding>) -> Vec<Issue> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    findings
        .into_iter()
        .map(|finding| {
            let parts = [
                finding.rule,
                &finding.path,
                &finding.function,
                &finding.tokens,
            ];
            let copy = seen.entry(hash(&parts)).or_default();
            *copy += 1;
            let hash = hash(&[&parts[..], &[&copy.to_string()]].concat());
            Issue {
                id: format!("{}-{}", finding.rule, &hash[..HASH_LENGTH]),
                rule: finding.rule,
                message: finding.message,
                path: finding.path,
                line: finding.line,
                function: finding.function,
                code: finding.code,
                status: finding.status,
            }
        })
        .collect()
}

/// Whether text has the shape of an ID, such as `unwrap-8c1e0f5a2b47`.
pub fn is_id(text: &str) -> bool {
    let Some((rule, hash)) = text.rsplit_once('-') else {
        return false;
    };
    let is_rule = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    let is_hash = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
    !rule.is_empty()
        && rule.bytes().all(is_rule)
        && hash.len() == HASH_LENGTH
        && hash.bytes().all(is_hash)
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

    fn finding(function: &str, tokens: &str, line: usize) -> Finding {
        Finding {
            rule: "unwrap",
            message: "",
            path: "src/lib.rs".into(),
            line,
            function: function.into(),
            code: tokens.into(),
            tokens: tokens.into(),
            status: Status::Open,
        }
    }

    fn ids(findings: &[Finding]) -> Vec<String> {
        let issues = give_ids(findings.to_vec());
        issues.into_iter().map(|issue| issue.id).collect()
    }

    #[test]
    fn the_line_does_not_change_the_id() {
        assert_eq!(ids(&[finding("f", "x", 1)]), ids(&[finding("f", "x", 9)]));
    }

    #[test]
    fn the_function_and_the_code_change_the_id() {
        let all = ids(&[
            finding("f", "x", 1),
            finding("g", "x", 1),
            finding("f", "y", 1),
        ]);
        assert!(all[0] != all[1] && all[0] != all[2] && all[1] != all[2]);
    }

    #[test]
    fn copies_of_the_same_code_get_their_own_id() {
        let two = ids(&[finding("f", "x", 1), finding("f", "x", 2)]);
        assert_ne!(two[0], two[1]);
        assert_eq!(two[0], ids(&[finding("f", "x", 1)])[0]);
    }

    #[test]
    fn hash_keeps_parts_apart() {
        assert_ne!(hash(&["ab", "c"]), hash(&["a", "bc"]));
    }

    #[test]
    fn ids_are_recognised() {
        assert!(is_id(&ids(&[finding("f", "x", 1)])[0]));
        assert!(is_id("sql-injection-8c1e0f5a2b47"));
        for text in [
            "",
            "notes",
            "-8c1e0f5a2b47",
            "unwrap-8C1E0F5A2B47",
            "../x-8c1e0f5a2b47",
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
