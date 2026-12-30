use std::ops::Range;

use zeroday_ast::{Kind, Place};

use crate::{Code, Route, TextHit, secrets};

/// Collects what one rule finds.
pub struct Findings<'a> {
    found: Vec<Finding>,
    limit: usize,
    with_tests: bool,
    /// Whether the rule is about a file.
    covers: &'a dyn Fn(&str) -> bool,
    dropped: usize,
    in_tests: usize,
    /// Where a finding goes that is not kept.
    ignored: Option<Finding>,
    /// What each finding says, if somebody changed that.
    message: Option<&'static str>,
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

impl<'a> Findings<'a> {
    /// Keeps at most `limit` findings.
    #[doc(hidden)]
    pub fn new(limit: usize, with_tests: bool, covers: &'a dyn Fn(&str) -> bool) -> Self {
        Findings {
            found: Vec::new(),
            limit,
            with_tests,
            covers,
            dropped: 0,
            in_tests: 0,
            ignored: None,
            message: None,
        }
    }

    /// Lets every finding say this. If several ask for it, the first one wins, because a
    /// change around a rule comes before those in it.
    #[doc(hidden)]
    pub fn say(&mut self, message: &'static str) {
        self.message.get_or_insert(message);
    }

    /// Reports a problem. `at` is the code or text it is about.
    ///
    /// ```ignore
    /// out.report(call, "unwrap can crash while serving a request")
    ///     .dismiss_if_yes("guarded", "Is the value always present?");
    /// ```
    ///
    /// A rule can report 1,000 findings in one file and 10,000 in total. The rest
    /// are dropped, and the manifest says so. Passwords and keys in the code are
    /// hidden.
    pub fn report(&mut self, at: impl Into<Spot>, message: impl Into<String>) -> &mut Finding {
        let finding = Finding {
            spot: at.into(),
            message: self.message.map_or_else(|| message.into(), str::to_owned),
            route: Vec::new(),
            entry: None,
            circle: Vec::new(),
            follows_data: false,
            is_cut: false,
            is_long: false,
            has_others: false,
            is_extra: false,
            routes: 0,
            more_uses: Vec::new(),
            questions: Vec::new(),
        };
        let is_covered = self.covers(finding.path());
        if is_covered && finding.spot.is_test && !self.with_tests {
            self.in_tests += 1;
        } else if is_covered && self.found.len() == self.limit {
            self.dropped += 1;
        } else if is_covered {
            self.found.push(finding);
            return self.found.last_mut().expect("it was just added");
        }
        self.ignored.insert(finding)
    }

    /// Reports the end of a route, such as one from [`ProjectCx::taint`](crate::ProjectCx::taint)
    /// or [`ProjectCx::walk`](crate::ProjectCx::walk), with the way there.
    ///
    /// A route that goes through a test is left out like a finding in a test, unless the rule has
    /// [`include_tests`](crate::Plugin::include_tests).
    pub fn report_route(&mut self, route: &Route, message: impl Into<String>) -> &mut Finding {
        let mut spot = Spot::from(route.sink());
        spot.is_test |= route.steps().iter().any(|step| step.is_test());
        self.report(spot, message).route(route)
    }

    /// Whether findings in this file are kept, and not left out by a setting such as
    /// `except_in`.
    pub fn covers(&self, path: &str) -> bool {
        (self.covers)(path)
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
    entry: Option<Step>,
    circle: Vec<String>,
    /// Whether data takes the route.
    follows_data: bool,
    /// Whether some steps of the route are left out.
    is_cut: bool,
    is_long: bool,
    /// Whether there are ways to it that the route does not show.
    has_others: bool,
    is_extra: bool,
    routes: usize,
    /// Where the same data does the same harm later.
    more_uses: Vec<Step>,
    questions: Vec<Question>,
}

impl Finding {
    /// Adds a question for the AI model. A confident yes means that this is a
    /// false alarm. `name` identifies the question within the rule.
    ///
    /// The question can say `matched` for the reported code and `function` for the function
    /// around it. Code is sent without comments. A [`TextHit`] has `nearby` in place of
    /// `function`, with the 20 lines above and below.
    ///
    /// For a finding with a [route](Finding::route), `steps` has every step. `function` then
    /// has the last functions on a route of data, or all of them on a route of calls, if they
    /// fit. If the route goes into another function, `entry` is the call that leads there.
    ///
    /// With several questions, all of them have to say that it is a false alarm.
    ///
    /// # Panics
    ///
    /// If another question of this finding has the same name, or if the name starts with
    /// `reads_` or `route_`. zeroday uses such names itself.
    pub fn dismiss_if_yes(&mut self, name: &'static str, question: &'static str) -> &mut Self {
        self.ask(name, question, true)
    }

    /// Like [`Finding::dismiss_if_yes`], but a confident no means that this is a
    /// false alarm.
    pub fn dismiss_if_no(&mut self, name: &'static str, question: &'static str) -> &mut Self {
        self.ask(name, question, false)
    }

    fn ask(&mut self, name: &'static str, text: &'static str, safe_answer: bool) -> &mut Self {
        let is_new = self.questions.iter().all(|known| known.name() != name);
        assert!(is_new, "two questions are called {name}");
        let is_free = !name.starts_with("reads_") && !name.starts_with("route_");
        assert!(
            is_free,
            "pick a name that does not start with reads_ or route_: {name}"
        );
        self.questions.push(Question::new(name, text, safe_answer));
        self
    }

    /// Adds the way to the problem.
    ///
    /// If data takes the route and the finding has a question, the AI model also says if the
    /// data really gets to the end. If not, or if the route is too long, the finding is
    /// `unlikely`.
    pub fn route(&mut self, route: &Route) -> &mut Self {
        self.routes += 1;
        self.follows_data |= route.is_data();
        self.is_cut |= route.is_cut();
        // With several routes, one short one is enough to look at it.
        self.is_long = route.is_long() && (self.is_long || self.route.is_empty());
        self.has_others |= route.has_others();
        self.is_extra |= route.is_extra();
        let steps = route.steps().iter().enumerate();
        self.route
            .extend(steps.map(|(number, &step)| Step::new(step, route.note(number))));
        self.entry = route.entry().map(|call| Step::new(call, None));
        self.circle = route.circle().to_vec();
        self
    }

    #[doc(hidden)]
    pub fn has_one_route(&self) -> bool {
        self.routes == 1
    }

    /// Whether another finding with the same data is safe if this one is.
    #[doc(hidden)]
    pub fn settles(&self, other: &Finding) -> bool {
        self.message == other.message
            && self.questions == other.questions
            && (self.has_others || !other.has_others)
            && (!self.is_extra || other.is_extra)
    }

    /// Adds the place of a finding that this one [settles](Finding::settles).
    #[doc(hidden)]
    pub fn add_use(&mut self, other: &Finding) {
        self.more_uses.extend(other.route.last().cloned());
    }

    /// Where the same data does the same harm later.
    #[doc(hidden)]
    pub fn more_uses(&self) -> &[Step] {
        &self.more_uses
    }

    /// If its route goes into another function, the call that leads there. For
    /// `save(&form.name)` that is `save(..)`.
    #[doc(hidden)]
    pub fn entry(&self) -> Option<&Step> {
        self.entry.as_ref()
    }

    /// If its route is a circle, the functions or modules in it.
    #[doc(hidden)]
    pub fn circle(&self) -> &[String] {
        &self.circle
    }

    /// Whether data takes its route. Then a step can be wrong.
    #[doc(hidden)]
    pub fn follows_data(&self) -> bool {
        self.follows_data
    }

    /// Whether some steps of its route are left out.
    #[doc(hidden)]
    pub fn is_cut(&self) -> bool {
        self.is_cut
    }

    /// Whether every route has more steps than the rule allows. Then some are left out.
    #[doc(hidden)]
    pub fn is_long(&self) -> bool {
        self.is_long
    }

    /// Whether data can also get to it through functions that its route does not
    /// show. The model never saw those, so it cannot dismiss this.
    #[doc(hidden)]
    pub fn has_others(&self) -> bool {
        self.has_others
    }

    /// Whether thousands of routes lead to it and to others, and its own is not one of
    /// the shortest.
    #[doc(hidden)]
    pub fn is_extra(&self) -> bool {
        self.is_extra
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

    /// The way to it.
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

    /// The code it is about. `None` for a [`TextHit`].
    #[doc(hidden)]
    pub fn place(&self) -> Option<Place> {
        self.spot.place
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

/// One step on the way to a problem.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    place: Place,
    path: String,
    line: usize,
    code: String,
    function: String,
    signature: String,
    note: Option<String>,
}

impl Step {
    fn new(code: Code, note: Option<String>) -> Self {
        Step {
            place: code.place,
            path: code.file().to_owned(),
            line: code.line(),
            code: code.shown(),
            function: place_name(code),
            signature: hide_all(code, code.source().tree.signature(code.span())),
            note,
        }
    }

    #[doc(hidden)]
    pub fn place(&self) -> Place {
        self.place
    }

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

    /// The function it is in, named like [`Finding::function`].
    pub fn function(&self) -> &str {
        &self.function
    }

    /// See [`Finding::signature`].
    #[doc(hidden)]
    pub fn signature(&self) -> &str {
        &self.signature
    }

    /// What there is to say about this step, such as a guess.
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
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
    /// `None` for a piece of text.
    place: Option<Place>,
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
            place: Some(code.place),
            range: code.range(),
        }
    }
}

impl From<TextHit<'_>> for Spot {
    fn from(hit: TextHit) -> Self {
        let around = hit.code();
        Spot {
            path: hit.file().to_owned(),
            line: hit.line(),
            code: hit.shown(),
            function: around.map_or(String::new(), place_name),
            signature: hit.signature(),
            is_test: around.is_some_and(Code::is_test),
            place: None,
            range: hit.range(),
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

pub(crate) fn shorten(name: &str) -> String {
    const MAX_LENGTH: usize = 200;

    match name.char_indices().nth(MAX_LENGTH) {
        Some((end, _)) => format!("{}...", &name[..end]),
        None => name.to_owned(),
    }
}
