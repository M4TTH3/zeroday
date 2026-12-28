use std::ops::Range;

use zeroday_ast::Kind;

use crate::{Code, Route, TextHit, secrets};

/// Collects what one rule finds.
#[derive(Debug)]
pub struct Findings {
    found: Vec<Finding>,
    limit: usize,
    with_tests: bool,
    dropped: usize,
    in_tests: usize,
    /// Where a finding goes that is not kept.
    ignored: Option<Finding>,
}

/// What is left of [`Findings`] after a rule is done.
#[doc(hidden)]
#[derive(Debug)]
pub struct Found {
    pub findings: Vec<Finding>,
    /// How many were too many.
    pub dropped: usize,
    /// How many were left out because they are in test code.
    pub in_tests: usize,
}

impl Findings {
    /// Keeps at most `limit` findings.
    #[doc(hidden)]
    pub fn new(limit: usize, with_tests: bool) -> Self {
        Findings {
            found: Vec::new(),
            limit,
            with_tests,
            dropped: 0,
            in_tests: 0,
            ignored: None,
        }
    }

    /// Reports a problem. `at` is the code or text it is about.
    ///
    /// ```ignore
    /// out.report(call, "unwrap can crash while serving a request")
    ///     .dismiss_if_yes("guarded", "Is the value always present?");
    /// ```
    ///
    /// Only the first 1,000 in a file are kept, and the first 10,000 from
    /// `check_project`. Passwords and keys in the code are hidden.
    pub fn report(&mut self, at: impl Into<Spot>, message: impl Into<String>) -> &mut Finding {
        let finding = Finding {
            spot: at.into(),
            message: message.into(),
            route: Vec::new(),
            questions: Vec::new(),
        };
        if finding.spot.is_test && !self.with_tests {
            self.in_tests += 1;
        } else if self.found.len() == self.limit {
            self.dropped += 1;
        } else {
            self.found.push(finding);
            return self.found.last_mut().expect("it was just added");
        }
        self.ignored.insert(finding)
    }

    #[doc(hidden)]
    pub fn finish(self) -> Found {
        Found {
            findings: self.found,
            dropped: self.dropped,
            in_tests: self.in_tests,
        }
    }
}

/// One reported problem.
#[derive(Clone, Debug)]
pub struct Finding {
    spot: Spot,
    message: String,
    route: Vec<Step>,
    questions: Vec<Question>,
}

impl Finding {
    /// Adds a question for the AI model. A confident yes means that this is a
    /// false alarm. `name` identifies the question within the rule.
    ///
    /// The question can say `matched` for the reported code and `function` for
    /// the function around it. For plain text, `nearby` has the lines around it.
    pub fn dismiss_if_yes(&mut self, name: &'static str, question: &'static str) -> &mut Self {
        self.ask(name, question, true)
    }

    /// Like [`Finding::dismiss_if_yes`], but a confident no means that this is a
    /// false alarm.
    pub fn dismiss_if_no(&mut self, name: &'static str, question: &'static str) -> &mut Self {
        self.ask(name, question, false)
    }

    fn ask(&mut self, name: &'static str, text: &'static str, safe_answer: bool) -> &mut Self {
        self.questions.push(Question::new(name, text, safe_answer));
        self
    }

    /// Adds the calls that lead to the problem. Some are left out if there are
    /// more than 50.
    pub fn route(&mut self, route: &Route) -> &mut Self {
        const MAX_STEPS: usize = 50;

        let calls = route.calls();
        let last = calls.len().saturating_sub(1).max(MAX_STEPS - 1);
        let shown = calls.iter().take(MAX_STEPS - 1).chain(calls.get(last));
        self.route.extend(shown.map(|&call| Step {
            path: call.file().to_owned(),
            line: call.line(),
            code: call.shown(),
        }));
        self
    }

    /// The path of the file it is in.
    pub fn path(&self) -> &str {
        &self.spot.path
    }

    /// The line, counted from 1.
    pub fn line(&self) -> usize {
        self.spot.line
    }

    /// The reported code, cut short if it is long.
    pub fn code(&self) -> &str {
        &self.spot.code
    }

    /// The function it is or is in, such as `Cache::show` for a method. Starts
    /// with the `mod` blocks around it, but not with the file.
    pub fn function(&self) -> &str {
        &self.spot.function
    }

    /// What is wrong.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// The calls that lead to it.
    pub fn steps(&self) -> &[Step] {
        &self.route
    }

    /// Questions that can show it is a false alarm.
    pub fn questions(&self) -> &[Question] {
        &self.questions
    }

    /// What stays the same when code moves or is formatted. Part of the ID.
    #[doc(hidden)]
    pub fn signature(&self) -> &str {
        &self.spot.signature
    }

    /// The bytes in the file it takes up.
    #[doc(hidden)]
    pub fn range(&self) -> Range<usize> {
        self.spot.range.clone()
    }

    #[doc(hidden)]
    pub fn set_message(&mut self, message: String) {
        self.message = message;
    }

    /// Removes every question but this one.
    #[doc(hidden)]
    pub fn keep_question(&mut self, name: &str) {
        self.questions.retain(|question| question.name == name);
    }
}

/// A yes or no question about a finding.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    name: &'static str,
    text: &'static str,
    safe_answer: bool,
}

impl Question {
    #[doc(hidden)]
    pub fn new(name: &'static str, text: &'static str, safe_answer: bool) -> Self {
        Question {
            name,
            text,
            safe_answer,
        }
    }

    /// Identifies the question within its rule.
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// The question.
    pub fn text(&self) -> &'static str {
        self.text
    }

    /// The answer that means it is a false alarm.
    pub fn safe_answer(&self) -> bool {
        self.safe_answer
    }
}

/// One call on the way to a problem.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    path: String,
    line: usize,
    code: String,
}

impl Step {
    /// The path of the file.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The line, counted from 1.
    pub fn line(&self) -> usize {
        self.line
    }

    /// The code, cut short if it is long.
    pub fn code(&self) -> &str {
        &self.code
    }
}

/// Where a finding is. Made from [`Code`] or a [`TextHit`].
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    path: String,
    line: usize,
    code: String,
    function: String,
    signature: String,
    is_test: bool,
    range: Range<usize>,
}

impl From<Code<'_>> for Spot {
    fn from(code: Code) -> Self {
        let tree = &code.source().tree;
        Spot {
            path: code.file().to_owned(),
            line: code.line(),
            code: code.shown(),
            function: place_name(code),
            signature: hide_all(code, tree.signature(code.span())),
            is_test: code.is_test(),
            range: code.range(),
        }
    }
}

impl From<TextHit> for Spot {
    fn from(hit: TextHit) -> Self {
        Spot {
            path: hit.file,
            line: hit.line,
            code: hit.shown,
            function: hit.function,
            signature: hit.signature,
            is_test: hit.is_test,
            range: hit.range,
        }
    }
}

/// Names the function some code is or is in, with the types and modules around
/// it.
pub fn place_name(code: Code) -> String {
    let around = std::iter::once(code).chain(code.around());
    let mut names: Vec<String> = around
        .filter_map(|around| match around.kind() {
            Kind::Function { .. } | Kind::Module { .. } | Kind::Interface { .. } => {
                Some(shorten(around.name()))
            }
            Kind::Impl {
                target, interface, ..
            } => {
                let own = around.at(*target).name();
                Some(match interface {
                    Some(interface) => {
                        let tree = &around.source().tree;
                        let interface = tree.signature(around.at(*interface).span());
                        shorten(&format!("<{own} as {interface}>"))
                    }
                    None => shorten(own),
                })
            }
            _ => None,
        })
        .collect();
    names.reverse();
    shorten(&names.join("::"))
}

/// Hides the secrets that are in some code in a text made from it.
fn hide_all(code: Code, text: String) -> String {
    let own = code.range();
    let is_inside = |secret: &&Range<usize>| secret.start < own.end && own.start < secret.end;
    let secrets = code.secrets().iter().filter(is_inside);
    secrets.fold(text, |text, secret| {
        let secret = &code.source().tree.source()[secret.clone()];
        text.replace(secret, &secrets::describe(secret))
    })
}

fn shorten(name: &str) -> String {
    const MAX_LENGTH: usize = 200;

    match name.char_indices().nth(MAX_LENGTH) {
        Some((end, _)) => format!("{}...", &name[..end]),
        None => name.to_owned(),
    }
}
