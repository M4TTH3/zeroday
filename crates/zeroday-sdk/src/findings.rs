use zeroday_ast::Kind;

use crate::{Code, Route, TextHit};

/// Longer code is cut off before it is shown to a person.
const MAX_CODE_LENGTH: usize = 200;

/// Collects what one rule finds.
#[derive(Debug)]
pub struct Findings {
    found: Vec<Finding>,
    limit: usize,
    dropped: usize,
}

impl Findings {
    /// Keeps at most `limit` findings. Only the scanner needs this.
    pub fn with_limit(limit: usize) -> Self {
        Findings {
            found: Vec::new(),
            limit: limit.max(1),
            dropped: 0,
        }
    }

    /// Reports a problem. `at` is the code or text it is about.
    ///
    /// ```ignore
    /// out.report(call, "unwrap can crash while serving a request")
    ///     .dismiss_if_yes("guarded", "Is the value always present?");
    /// ```
    pub fn report(&mut self, at: impl Into<Spot>, message: impl Into<String>) -> &mut Finding {
        if self.found.len() == self.limit {
            self.dropped += 1;
            self.found.pop();
        }
        self.found.push(Finding {
            spot: at.into(),
            message: message.into(),
            route: Vec::new(),
            questions: Vec::new(),
        });
        self.found.last_mut().expect("it was just added")
    }

    /// Everything that was kept, and how many were dropped.
    pub fn finish(self) -> (Vec<Finding>, usize) {
        (self.found, self.dropped)
    }
}

/// One reported problem.
#[derive(Clone, Debug)]
pub struct Finding {
    /// Where it is.
    pub spot: Spot,
    /// What is wrong.
    pub message: String,
    /// How the problem comes to be, step by step.
    pub route: Vec<Step>,
    /// Questions that can show it is a false alarm.
    pub questions: Vec<Question>,
}

impl Finding {
    /// Adds a question for the AI model. A confident yes means that this is a
    /// false alarm. `name` identifies the question within the rule.
    ///
    /// The question can say `matched` for the reported code and `function` for
    /// the function around it.
    pub fn dismiss_if_yes(&mut self, name: &'static str, question: &'static str) -> &mut Self {
        self.ask(name, question, true)
    }

    /// Like [`Finding::dismiss_if_yes`], but a confident no means that this is a
    /// false alarm.
    pub fn dismiss_if_no(&mut self, name: &'static str, question: &'static str) -> &mut Self {
        self.ask(name, question, false)
    }

    fn ask(&mut self, name: &'static str, text: &'static str, safe_answer: bool) -> &mut Self {
        self.questions.push(Question {
            name,
            text,
            safe_answer,
        });
        self
    }

    /// Adds the calls that lead to the problem.
    pub fn route(&mut self, route: &Route) -> &mut Self {
        self.route.extend(route.calls().iter().map(|&call| Step {
            path: call.file().to_owned(),
            line: call.line(),
            code: shorten(call.text()),
        }));
        self
    }
}

/// A yes or no question about a finding.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    /// Identifies the question within its rule.
    pub name: &'static str,
    /// The question.
    pub text: &'static str,
    /// The answer that means it is a false alarm.
    pub safe_answer: bool,
}

/// One step of a route.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    /// The path of the file.
    pub path: String,
    /// The line, counted from 1.
    pub line: usize,
    /// The code on it.
    pub code: String,
}

/// Where a finding is.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    /// The path of the file.
    pub path: String,
    /// The line, counted from 1.
    pub line: usize,
    /// The code, cut short if it is long.
    pub code: String,
    /// The function, type and module around it, such as `Cache::show`.
    pub function: String,
    /// What stays the same when code moves or is formatted. Part of the ID.
    pub signature: String,
    /// Whether it is only compiled for tests.
    pub is_test: bool,
}

impl From<Code<'_>> for Spot {
    fn from(code: Code) -> Self {
        let tree = &code.source().tree;
        Spot {
            path: code.file().to_owned(),
            line: code.line(),
            code: shorten(code.text()),
            function: place_name(code),
            signature: tree.signature(code.span()),
            is_test: code.is_test(),
        }
    }
}

impl From<TextHit> for Spot {
    fn from(hit: TextHit) -> Self {
        // The whole line, so a new match elsewhere does not change this one.
        let words: Vec<&str> = hit.whole_line.split_whitespace().collect();
        Spot {
            path: hit.file,
            line: hit.line,
            code: shorten(&hit.matched),
            function: String::new(),
            signature: words.join(" "),
            is_test: hit.is_test,
        }
    }
}

/// Names everything around some code, from the outside in.
fn place_name(code: Code) -> String {
    let mut names: Vec<String> = code
        .around()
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
                        let tree = &code.source().tree;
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

fn shorten(code: &str) -> String {
    match code.char_indices().nth(MAX_CODE_LENGTH) {
        Some((end, _)) => format!("{}...", &code[..end]),
        None => code.to_owned(),
    }
}
