//! The project's own macros that can leave the function that uses them, as in
//! `macro_rules! fail { ($x:expr) => { return Err($x) } }`.

use std::collections::HashMap;

use crate::rule_for::{Fits, Given, is_close, is_open};
use crate::steps::{Body, Const, EndKind, MacroRule, Mark, Part, StepKind};
use crate::{ExitKind, FileId, Kind, NodeId, Place, Project, Span, Tree, Why};

/// How a macro can leave the code around it.
#[derive(Clone, Debug, PartialEq)]
pub struct Leaving {
    /// How the function can end in it, each kind once.
    pub exits: Vec<ExitKind>,
    /// Those of them that give back something of its inputs, as `return $x` does.
    pub gives: Vec<ExitKind>,
    /// Whether the code after it can run.
    pub goes_on: bool,
    /// Whether it has a `break` for a loop around it.
    pub has_break: bool,
    /// Whether it has a `continue` for one.
    pub has_continue: bool,
}

/// A macro that never does it, or that we know nothing about.
const NOT: Leaving = Leaving {
    exits: Vec::new(),
    gives: Vec::new(),
    goes_on: true,
    has_break: false,
    has_continue: false,
};

impl Leaving {
    /// How a rule of a macro can leave the code that uses it.
    fn of(project: &Project, macros: &LeavingMacros, of: Place, rule: &Rule) -> Self {
        let Some(language) = project.file(of.file).tree.language() else {
            return NOT;
        };
        let rule = MacroRule {
            of,
            code: &rule.code,
            optional: &rule.optional,
        };
        let body = language.rule(project, macros, &rule);
        let mut leaving = Leaving {
            goes_on: false,
            ..NOT
        };
        let from_inputs = from_inputs(&project.file(of.file).tree, &body);
        for (block, is_reached) in body.blocks.iter().zip(body.reached()) {
            let marks = block.steps.iter().filter_map(|step| match step.kind {
                StepKind::Mark(Mark::Last(how)) => Some(how),
                _ => None,
            });
            leaving.exits.extend(marks);
            let EndKind::Leave { how, value } = block.end.kind else {
                continue;
            };
            if value.is_some_and(|value| from_inputs[value.index()]) {
                leaving.gives.push(how.unwrap_or(ExitKind::Return));
            }
            let Some(how) = how else {
                continue;
            };
            match how {
                ExitKind::End => leaving.goes_on |= is_reached,
                ExitKind::Break => leaving.has_break = true,
                ExitKind::Continue => leaving.has_continue = true,
                how => leaving.exits.push(how),
            }
        }
        leaving.sort();
        leaving
    }

    fn sort(&mut self) {
        for kinds in [&mut self.exits, &mut self.gives] {
            kinds.sort_unstable();
            kinds.dedup();
        }
    }

    /// If it can be this macro or another one.
    fn or(mut self, other: &Leaving) -> Self {
        self.exits.extend(&other.exits);
        self.gives.extend(&other.gives);
        self.sort();
        self.goes_on |= other.goes_on;
        self.has_break |= other.has_break;
        self.has_continue |= other.has_continue;
        self
    }

    /// If we could not read all of the code. `surely` is how it leaves in any case.
    fn is_not_all(&mut self, surely: Option<ExitKind>) {
        self.goes_on = surely.is_none();
        let is_known = |kind: &ExitKind| matches!(kind, ExitKind::Return | ExitKind::Error);
        if let Some(kind) = surely
            && !self.exits.iter().any(is_known)
        {
            self.exits.push(kind);
            self.exits.sort_unstable();
        }
    }
}

/// Which variables in a rule of a macro have something of its inputs, such as `$x`.
fn from_inputs(tree: &Tree, rule: &Body) -> Vec<bool> {
    /// A loop can hand one on to an earlier step.
    const MAX_ROUNDS: usize = 3;

    let is_input = |name: &str| {
        let name = name.strip_prefix('$').map(|name| name.split("::").next());
        name.is_some_and(|name| name != Some("crate"))
    };
    let mut has = vec![false; rule.names.len()];
    for _ in 0..MAX_ROUNDS {
        for step in rule.blocks.iter().flat_map(|block| &block.steps) {
            let mut is_one = false;
            step.kind.each_read(&mut |var| is_one |= has[var.index()]);
            let to = match &step.kind {
                StepKind::Const {
                    value: Const::Name(name),
                    ..
                } => {
                    is_one = is_input(tree.text(tree.node(*name).span));
                    step.kind.sets()
                }
                // An error that an input has is not what somebody wrote there.
                StepKind::Copy { from, .. } if from.parts.contains(&Part::Error) => None,
                StepKind::Replace { at, .. } | StepKind::Add { at, .. } => Some(at.var),
                kind => kind.sets(),
            };
            if let Some(to) = to {
                has[to.index()] |= is_one;
            }
        }
    }
    has
}

/// A rule of a `macro_rules`, as in `($x:expr) => { return $x }`.
struct Rule<'t> {
    /// What is in its first brackets.
    input: Span,
    /// All of it.
    span: Span,
    /// What is in its second brackets.
    text: &'t [Span],
    /// The same as code. A rule such as `() => {}` has none.
    code: Vec<NodeId>,
    /// The parts of it that can be missing, see [`optional`].
    optional: Vec<Span>,
}

/// How a macro leaves.
#[derive(Debug, PartialEq)]
struct Known {
    /// With any of its rules.
    any: Leaving,
    /// With each of them, and what the rule wants as input. Empty if that makes no difference.
    rules: Vec<(Span, Leaving)>,
}

/// Every `macro_rules` that can leave the code around it.
#[derive(Debug, Default)]
pub struct LeavingMacros {
    known: HashMap<Place, Known>,
    unread: Unread,
}

impl LeavingMacros {
    pub(crate) fn of(project: &Project) -> Self {
        /// One can use another one. With each round, we know one more level.
        const MAX_ROUNDS: usize = 5;

        let places = project.all_macros().flat_map(|(_, places)| places);
        let all = places.map(|&at| (at, rules(&project.file(at.file).tree, at.node)));
        let all: Vec<(Place, Vec<Rule>)> = all.collect();
        let mut known = LeavingMacros {
            known: HashMap::new(),
            unread: Unread::of(project),
        };
        for _ in 0..MAX_ROUNDS {
            let found = all.iter().filter_map(|(at, rules)| {
                let tree = &project.file(at.file).tree;
                let leaving = rules.iter().map(|rule| {
                    let mut leaving = Leaving::of(project, &known, *at, rule);
                    if known.unread.has(at.file, rule.span) {
                        leaving.is_not_all(surely_leaves(tree, rule.text));
                    }
                    (rule.input, leaving)
                });
                Some((*at, Known::new(leaving.collect())?))
            });
            let found: HashMap<Place, Known> = found.collect();
            let is_done = found == known.known;
            known.known = found;
            if is_done {
                break;
            }
        }
        known
    }

    /// How a call of a macro can leave the code around it. `None` for one of a library, and for
    /// those that never do it.
    pub fn at(&self, project: &Project, call: Place) -> Option<Leaving> {
        if self.known.is_empty() {
            return None;
        }
        let tree = &project.file(call.file).tree;
        let Kind::Macro { path, .. } = *tree.kind(call.node) else {
            return None;
        };
        let all = project.macro_definitions(Place { node: path, ..call });
        let all = all.iter().map(|at| match self.known.get(at) {
            Some(known) => known.with(&project.file(at.file).tree, tree, call.node),
            None => NOT,
        });
        any_of(all).filter(|leaving| *leaving != NOT)
    }

    /// Whether some code is in a rule of a macro that we could not fully read.
    pub fn is_in_unread(&self, project: &Project, code: Place) -> bool {
        let span = project.file(code.file).tree.node(code.node).span;
        self.unread.is_around(code.file, span)
    }
}

impl Known {
    /// `None` if it never leaves.
    fn new(mut rules: Vec<(Span, Leaving)>) -> Option<Self> {
        /// To look at each of them for each call would take too long.
        const MAX_RULES: usize = 50;

        let any = any_of(rules.iter().map(|(_, leaving)| leaving.clone()))?;
        let is_same = rules.iter().all(|(_, leaving)| *leaving == any);
        if is_same || rules.len() > MAX_RULES {
            rules.clear();
        }
        (any != NOT).then_some(Known { any, rules })
    }

    /// With the rule that a call uses. If it can be several, that is all of them together.
    fn with(&self, tree: &Tree, other: &Tree, call: NodeId) -> Leaving {
        let given = match self.rules.is_empty() {
            true => None,
            false => Given::new(other, call),
        };
        let Some(given) = given else {
            return self.any.clone();
        };
        let mut found = Vec::new();
        for (input, leaving) in &self.rules {
            let fits = given.fits(tree, tree.tokens(*input));
            if fits != Fits::No {
                found.push(leaving.clone());
            }
            // Rust takes the first one that fits.
            if fits == Fits::Yes {
                break;
            }
        }
        // If none does, we are wrong about one of them.
        any_of(found).unwrap_or_else(|| self.any.clone())
    }
}

fn any_of(all: impl IntoIterator<Item = Leaving>) -> Option<Leaving> {
    all.into_iter().reduce(|all, one| all.or(&one))
}

/// The parts of macros that nobody could read. For each file, they are in order, with where the
/// last one up to there ends.
#[derive(Debug, Default)]
struct Unread(HashMap<FileId, Vec<Span>>);

impl Unread {
    fn of(project: &Project) -> Self {
        let files = project.files().map(|(id, file)| {
            let unread = file.tree.unread().iter();
            let macros = unread.filter(|unread| matches!(unread.why, Why::Macro(_)));
            let mut spans: Vec<Span> = macros.map(|unread| unread.span).collect();
            spans.sort_unstable_by_key(|span| span.start);
            let mut last = 0;
            for span in &mut spans {
                last = last.max(span.end);
                span.end = last;
            }
            (id, spans)
        });
        Unread(files.collect())
    }

    /// Whether this part of a file is in one.
    fn is_around(&self, file: FileId, part: Span) -> bool {
        let spans = self.0.get(&file).map_or(&[][..], Vec::as_slice);
        let count = spans.partition_point(|span| span.start <= part.start);
        spans[..count]
            .last()
            .is_some_and(|span| part.end <= span.end)
    }

    /// Whether there is one in this part of a file, or around it.
    fn has(&self, file: FileId, part: Span) -> bool {
        let spans = self.0.get(&file).map_or(&[][..], Vec::as_slice);
        let count = spans.partition_point(|span| span.start < part.end);
        spans[..count]
            .last()
            .is_some_and(|span| part.start < span.end)
    }
}

/// The rules of a `macro_rules`.
fn rules(tree: &Tree, definition: NodeId) -> Vec<Rule<'_>> {
    let Kind::Other { children, .. } = tree.kind(definition) else {
        return Vec::new();
    };
    let mut children = children.iter().copied().peekable();
    let tokens = tree.tokens(tree.node(definition).span);
    let mut rules = Vec::new();
    let mut depth = 0;
    // Where the last brackets inside of the outer ones start, and those before a `=>`.
    let mut open = 0;
    let mut input: Option<Span> = None;
    for (number, &token) in tokens.iter().enumerate() {
        let text = tree.text(token);
        depth += i32::from(is_open(text)) - i32::from(is_close(text));
        if depth == 2 && is_open(text) {
            open = number;
        }
        if depth != 1 || !is_close(text) {
            continue;
        }
        let brackets = Span {
            start: tokens[open].start,
            end: token.end,
        };
        let Some(input) = input.take() else {
            input = Some(brackets);
            continue;
        };
        let is_inside = |&id: &NodeId| tree.node(id).span.start < token.start;
        rules.push(Rule {
            input: Span {
                start: input.start + 1,
                end: input.end - 1,
            },
            span: Span {
                start: input.start,
                end: token.end,
            },
            text: &tokens[open + 1..number],
            code: std::iter::from_fn(|| children.next_if(is_inside)).collect(),
            optional: optional(tree, &tokens[open + 1..number]),
        });
    }
    rules
}

/// The parts of a rule that somebody can leave out, as `$( return $x; )?` and `$( log($x); )*`.
/// They are in order, and a part in another one is not there again.
fn optional(tree: &Tree, code: &[Span]) -> Vec<Span> {
    let text = |number: usize| code.get(number).map_or("", |&token| tree.text(token));
    // Where each pair of brackets starts, and whether it has arms for a `match` in it. One of
    // those has to fit.
    let mut opened: Vec<(usize, bool)> = Vec::new();
    let mut found: Vec<Span> = Vec::new();
    for number in 0..code.len() {
        match text(number) {
            "=>" => {
                if let Some((_, has_arms)) = opened.last_mut() {
                    *has_arms = true;
                }
            }
            word if is_open(word) => opened.push((number, false)),
            word if is_close(word) => {
                let Some((open, has_arms)) = opened.pop() else {
                    continue;
                };
                let is_repeated = open > 0 && text(open - 1) == "$" && !has_arms;
                // Between two of them can be a sign, as in `$( $x ),*`.
                let how_often = match text(number + 1) {
                    sign @ ("?" | "*" | "+") => sign,
                    _ => text(number + 2),
                };
                if is_repeated && matches!(how_often, "?" | "*") {
                    let part = Span {
                        start: code[open].start,
                        end: code[number].end,
                    };
                    while found.pop_if(|inner| inner.start > part.start).is_some() {}
                    found.push(part);
                }
            }
            _ => {}
        }
    }
    found
}

/// How some code surely leaves the function, if we only look at its words. This is for code that
/// makes no sense before somebody uses the macro. It has to have a `return` at the start of a
/// line, and in no brackets but those around all of it.
fn surely_leaves(tree: &Tree, code: &[Span]) -> Option<ExitKind> {
    let step = |text: &str| i32::from(is_open(text)) - i32::from(is_close(text));
    let texts: Vec<&str> = code.iter().map(|&token| tree.text(token)).collect();
    // In `{{ a(); return }}`, the `return` is as deep as the code between its brackets can be.
    let opened = texts.iter().take_while(|&&text| text == "{").count();
    let closed = texts.iter().rev().take_while(|&&text| text == "}").count();
    let inside = texts.get(opened..texts.len() - closed)?;
    let depths = inside.iter().scan(0, |depth, text| {
        *depth += step(text);
        Some(*depth)
    });
    let lowest = depths.min().unwrap_or(0).min(0);
    let mut depth = 0;
    let mut before = ";";
    for (number, &text) in inside.iter().enumerate() {
        if depth == lowest && text == "return" && matches!(before, ";" | "}") {
            return Some(match inside.get(number + 1) {
                Some(&"Err") => ExitKind::Error,
                _ => ExitKind::Return,
            });
        }
        depth += step(text);
        before = text;
    }
    None
}
