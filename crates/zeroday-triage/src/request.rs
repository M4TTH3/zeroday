use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::evidence::Evidence;

/// The answer to each question, by name. 0 means no and 1 means yes.
pub type Answers = BTreeMap<String, f64>;

/// Says what the marks and the hidden secrets in the evidence mean.
///
/// This goes before the question. After it, safe code was cleared less often.
/// Without the part on secrets, a real password looked like a placeholder.
fn explain(evidence: &Evidence) -> String {
    let state = &evidence.state;
    let mut text = String::new();
    if state.contains_key("steps") {
        text += "`steps` has every step on the way to `matched`, and the function it is in. ";
    }
    let functions = match evidence.is_shortened {
        true => "the last functions",
        false if evidence.has_others => "the functions",
        false => "every function",
    };
    if evidence.has_others {
        text += &format!(
            "`function` has {functions} on one way to `matched`, in order. There are other ways \
             that it does not show. "
        );
    } else if evidence.route > 1 || evidence.is_shortened {
        text += &format!("`function` has {functions} on the way to `matched`, in order. ");
    }
    if state.contains_key("entry") {
        text += "The call in `entry` leads to `matched`. ";
    }
    if let Some(name) = evidence.around() {
        text += &format!("In `{name}`, the code in `matched` is between >>> and <<<. ");
        if state.contains_key("called") {
            text += &format!(
                "`called` has the code of functions, macros and types that `{name}` uses, and \
                 of those that they use. "
            );
        }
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
    questions: BTreeMap<String, Value>,
}

impl Request {
    /// Asks questions about the evidence. Each has a name and a text.
    pub(crate) fn new(
        model: &str,
        evidence: Evidence,
        questions: impl IntoIterator<Item = (String, String)>,
    ) -> Self {
        let start = explain(&evidence);
        let question = |(name, text): (String, String)| {
            // `noul` is Jev's name for a yes or no question.
            let question = json!({ "type": "noul", "instructions": format!("{start}{text}") });
            (name, question)
        };
        Request {
            model: model.to_owned(),
            state: evidence.state,
            questions: questions.into_iter().map(question).collect(),
        }
    }

    /// The model that should answer.
    pub fn model(&self) -> &str {
        &self.model
    }

    /// What Jev gets to see, by name.
    #[cfg(test)]
    pub(crate) fn state(&self) -> &BTreeMap<&'static str, String> {
        &self.state
    }

    /// The name of every question.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.questions.keys().map(String::as_str)
    }

    /// The request as JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("text can always be written as JSON")
    }

    /// A short code that is only the same for exactly the same request.
    pub fn fingerprint(&self) -> String {
        hash(&self.to_json())
    }

    /// Whether these are answers to exactly these questions.
    pub(crate) fn accepts(&self, answers: &Answers) -> bool {
        self.names().eq(answers.keys())
            && answers.values().all(|answer| (0.0..=1.0).contains(answer))
    }
}

/// A short code for a text, with 64 letters and digits.
pub(crate) fn hash(text: &str) -> String {
    let hash = Sha256::digest(text);
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_there_is_explained() {
        let explain = |name, code: &str| explain(&Evidence::of([(name, code.to_owned())]));
        assert_eq!(explain("matched", "a"), "");
        assert!(explain("nearby", "a").starts_with("In `nearby`, "));
        assert!(!explain("nearby", "a").contains("secret"));
        assert!(explain("matched", "<hidden, 3 digits>").contains("secret"));
    }
}
