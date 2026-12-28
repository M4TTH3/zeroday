use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use zeroday_sdk::Question;

use crate::Evidence;

/// The answer to each question, by name. 0 means no and 1 means yes.
pub type Answers = BTreeMap<String, f64>;

/// Says what the marks and the hidden secrets in the evidence mean.
///
/// This goes before the question. After it, safe code was cleared less often.
/// Without the part on secrets, a real password looked like a placeholder.
fn explain(state: &BTreeMap<&'static str, String>) -> String {
    let mut text = String::new();
    if let Some(name) = state.keys().find(|name| **name != "matched") {
        text += &format!("In `{name}`, the code in `matched` is between >>> and <<<. ");
    }
    if state.values().any(|code| code.contains("<hidden, ")) {
        text += "A value that looked like a real secret was replaced with <hidden, ...>. ";
    }
    text
}

/// Exactly what is sent to Jev. The same finding always gives the same text.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Request {
    model: String,
    state: BTreeMap<&'static str, String>,
    questions: BTreeMap<&'static str, Value>,
}

impl Request {
    /// Asks questions about the evidence.
    pub fn new(model: &str, evidence: Evidence, questions: &[Question]) -> Self {
        let start = explain(&evidence.0);
        let question = |q: &Question| {
            let text = format!("{start}{}", q.text());
            // `noul` is Jev's name for a yes or no question.
            (q.name(), json!({ "type": "noul", "instructions": text }))
        };
        Request {
            model: model.to_owned(),
            state: evidence.0,
            questions: questions.iter().map(question).collect(),
        }
    }

    /// The model that should answer.
    pub fn model(&self) -> &str {
        &self.model
    }

    /// What Jev gets to see.
    pub fn state(&self) -> &BTreeMap<&'static str, String> {
        &self.state
    }

    /// The name of every question.
    pub fn names(&self) -> impl Iterator<Item = &'static str> {
        self.questions.keys().copied()
    }

    /// The request as JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("text can always be written as JSON")
    }

    /// A short code that is only the same for exactly the same request.
    pub fn fingerprint(&self) -> String {
        let hash = Sha256::digest(self.to_json());
        hash.iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_there_is_explained() {
        let explain = |name, code: &str| explain(&BTreeMap::from([(name, code.to_owned())]));
        assert_eq!(explain("matched", "a"), "");
        assert!(explain("nearby", "a").starts_with("In `nearby`, "));
        assert!(!explain("nearby", "a").contains("secret"));
        assert!(explain("matched", "<hidden, 3 digits>").contains("secret"));
    }
}
