//! Finds code that only lets harmless characters through, such as
//! `name.chars().all(|c| c.is_alphanumeric() || c == '_')`.

use std::cell::Cell;
use std::ops::Not;

use zeroday_ast::{
    CallFact, File, Kind, Literal, NodeId, Place, Project, Tree, VariableId, macro_name,
};

use crate::foreign;
use crate::library;

/// How many parts a test can have, with those in your own functions. Real ones have about ten.
const MAX_PARTS: usize = 200;

/// The characters that do no harm. Those are letters, digits and a few others.
#[derive(Clone, Copy)]
pub struct Letters<'a> {
    pub project: &'a Project,
    pub others: &'a str,
}

/// What a method with a test for characters does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Filter {
    /// The whole text is harmless if this is the answer.
    Answer(bool),
    /// Only harmless characters come out.
    Result,
}

/// For which answers of a test a character is harmless.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Harmless {
    if_yes: bool,
    if_no: bool,
}

impl Harmless {
    /// Says nothing about a character for a no.
    fn if_yes(if_yes: bool) -> Self {
        Harmless {
            if_yes,
            if_no: false,
        }
    }

    /// For `self && other`. After a no, nobody knows which of the two it was.
    fn and(self, other: Self) -> Self {
        Harmless {
            if_yes: self.if_yes || other.if_yes,
            if_no: self.if_no && other.if_no,
        }
    }
}

impl Not for Harmless {
    type Output = Harmless;

    fn not(self) -> Harmless {
        Harmless {
            if_yes: self.if_no,
            if_no: self.if_yes,
        }
    }
}

impl Letters<'_> {
    /// What a method does with the characters of a text, or with a single one.
    pub fn filter(&self, call: Place) -> Option<Filter> {
        let tree = &self.project.file(call.file).tree;
        let Kind::MethodCall {
            receiver,
            method,
            args,
            ..
        } = tree.kind(call.node)
        else {
            return None;
        };
        let method = tree.text(*method);
        let node = *receiver;
        if self.says_so(method, Place { node, ..call }) {
            return Some(Filter::Answer(true));
        }
        let (&test, others) = args.split_first()?;
        let test = || self.tested(Place { node: test, ..call }, has_numbers(tree, *receiver));
        let is_whole = || {
            self.is_whole(Place {
                node: *receiver,
                ..call
            })
        };
        match (method, others) {
            ("all", []) => (is_whole() && test().if_yes).then_some(Filter::Answer(true)),
            ("any" | "contains" | "find" | "position", []) => {
                (is_whole() && test().if_no).then_some(Filter::Answer(false))
            }
            ("filter" | "take_while", []) => test().if_yes.then_some(Filter::Result),
            ("split", []) => test().if_no.then_some(Filter::Result),
            ("replace", [new]) => {
                (self.are_harmless(tree, *new) && test().if_no).then_some(Filter::Result)
            }
            _ => None,
        }
    }

    /// Whether a text, a character, a list or a pattern only has harmless characters.
    pub fn are_harmless(&self, tree: &Tree, code: NodeId) -> bool {
        /// No real list is longer.
        const MAX: usize = 1_000;

        let mut todo = vec![code];
        for _ in 0..MAX {
            let Some(code) = todo.pop() else {
                return true;
            };
            let text = tree.text(tree.node(code).span);
            match tree.kind(code) {
                Kind::Literal(Literal::Char | Literal::Text) => {
                    let text = text.strip_prefix('b').unwrap_or(text);
                    let quotes: &[char] = &['\'', '"'];
                    let inside = text.strip_prefix(quotes);
                    let inside = inside.and_then(|text| text.strip_suffix(quotes));
                    // `'\n'` has something else in it.
                    if !inside.is_some_and(|text| text.chars().all(|c| self.has(c))) {
                        return false;
                    }
                }
                Kind::Other {
                    name: "range_pattern",
                    children,
                } => match children[..] {
                    [first, last] if is_harmless_range(tree, first, last) => {}
                    _ => return false,
                },
                Kind::AnyOf { options: items } | Kind::List { items } => todo.extend(items),
                Kind::Repeat { item, .. } => todo.push(*item),
                Kind::Binding {
                    inner: Some(inner), ..
                } => todo.push(*inner),
                Kind::Borrow { value, .. } => todo.push(*value),
                _ => return false,
            }
        }
        false
    }

    fn has(&self, letter: char) -> bool {
        letter.is_alphanumeric() || self.others.contains(letter)
    }

    /// Whether a method such as `is_numeric` tells what kind of letter a value is. Your own
    /// `column.is_numeric()` is about something else.
    fn says_so(&self, method: &str, value: Place) -> bool {
        self.project.effect_of(method).is(CallFact::IsKindOfLetter)
            && match self.project.type_of(value) {
                Some(ty) => ty.with_target().last().is_some_and(|ty| {
                    let last = ty.name.rsplit("::").next();
                    last.is_some_and(|last| last == "char" || library::is_letter(last))
                }),
                None => !self.project.calls().has_own(method),
            }
    }

    /// What a closure or function says about the character that it gets. With `has_numbers`,
    /// it gets pairs such as `(number, letter)`.
    fn tested(&self, test: Place, has_numbers: bool) -> Harmless {
        let file = self.project.file(test.file);
        let left = Cell::new(MAX_PARTS);
        match file.tree.kind(test.node) {
            Kind::Closure { params, body, .. } => {
                self.with_input(test, params, *body, has_numbers, &left)
            }
            Kind::Path { .. } if !has_numbers => self.called(file, test.node, &left),
            _ => Harmless::default(),
        }
    }

    /// The same for a function by its name, such as `char::is_alphanumeric` or your own.
    fn called(&self, file: &File, function: NodeId, left: &Cell<usize>) -> Harmless {
        let names = file.names.globals(function);
        if names.iter().any(|name| self.project.is_own(name)) {
            return self.own(names, left).unwrap_or_default();
        }
        let name = file.tree.kind(function).name();
        match name.is_some_and(|name| {
            self.project
                .effect_of(file.tree.text(name))
                .is(CallFact::IsKindOfLetter)
        }) {
            true => Harmless::if_yes(true),
            false => Harmless::default(),
        }
    }

    /// The same for one of the project's own functions.
    fn own(&self, names: &[String], left: &Cell<usize>) -> Option<Harmless> {
        let mut found = names.iter().flat_map(|name| self.project.defined(name));
        let &at = found.next().filter(|_| found.next().is_none())?;
        let Kind::Function {
            params,
            body: Some(body),
            ..
        } = self.project.file(at.file).tree.kind(at.node)
        else {
            return None;
        };
        Some(self.with_input(at, params, *body, false, left))
    }

    fn with_input(
        &self,
        at: Place,
        inputs: &[NodeId],
        body: NodeId,
        has_numbers: bool,
        left: &Cell<usize>,
    ) -> Harmless {
        let file = self.project.file(at.file);
        let [input] = inputs[..] else {
            return Harmless::default();
        };
        let body = Place { node: body, ..at };
        letter_in(file, input, has_numbers)
            .map_or_else(Harmless::default, |letter| self.says(body, letter, left))
    }

    /// What a test says about the character in a variable. Stops if no parts are `left`.
    fn says(&self, test: Place, letter: VariableId, left: &Cell<usize>) -> Harmless {
        let Some(rest) = left.get().checked_sub(1) else {
            return Harmless::default();
        };
        left.set(rest);
        let file = self.project.file(test.file);
        let tree = &file.tree;
        let says = |node| self.says(Place { node, ..test }, letter, left);
        let is_it = |node| {
            let behind = std::iter::successors(Some(node), |&node| match tree.kind(node) {
                Kind::Borrow { value, .. } | Kind::Cast { value, .. } => Some(*value),
                Kind::Unary { op, value } if tree.text(*op) == "*" => Some(*value),
                _ => None,
            });
            behind.last().and_then(|node| file.names.variable(node)) == Some(letter)
        };
        match tree.kind(test.node) {
            Kind::Block {
                body,
                value: Some(value),
                ..
            } if body.is_empty() => says(*value),
            Kind::Unary { op, value } if tree.text(*op) == "!" => !says(*value),
            Kind::Binary { op, left, right } => match tree.text(*op) {
                "&&" => says(*left).and(says(*right)),
                "||" => !(!says(*left)).and(!says(*right)),
                op @ ("==" | "!=") => {
                    let is_one = |letter, other| is_it(letter) && self.are_harmless(tree, other);
                    let same = Harmless::if_yes(is_one(*left, *right) || is_one(*right, *left));
                    if op == "==" { same } else { !same }
                }
                _ => Harmless::default(),
            },
            Kind::MethodCall {
                receiver,
                method,
                args,
                ..
            } => match (tree.text(*method), &args[..]) {
                ("contains", &[arg]) => {
                    Harmless::if_yes(is_it(arg) && self.are_harmless(tree, *receiver))
                }
                (method, _) => {
                    let node = *receiver;
                    Harmless::if_yes(is_it(node) && self.says_so(method, Place { node, ..test }))
                }
            },
            Kind::Call { callee, args } => match args[..] {
                [arg] if is_it(arg) => self.called(file, *callee, left),
                _ => Harmless::default(),
            },
            // `matches!(c, 'a'..='z')`
            Kind::Macro { path, args } => {
                let name = macro_name(self.project, file, *path);
                match args[..] {
                    [only] if name == Some("matches") => match tree.kind(only) {
                        Kind::Match { on, arms } => {
                            let fits = |&arm: &NodeId| match tree.kind(arm) {
                                Kind::Arm { pattern, .. } => self.are_harmless(tree, *pattern),
                                _ => false,
                            };
                            Harmless::if_yes(is_it(*on) && arms.iter().all(fits))
                        }
                        _ => Harmless::default(),
                    },
                    _ => Harmless::default(),
                }
            }
            _ => Harmless::default(),
        }
    }

    /// Whether all characters of a text are in what a method gets, as in `name.chars()`. After
    /// `name.chars().skip(1)` the first one can be anything.
    fn is_whole(&self, code: Place) -> bool {
        let tree = &self.project.file(code.file).tree;
        let mut around = std::iter::successors(Some(code.node), |&code| match tree.kind(code) {
            Kind::MethodCall { receiver, .. } => Some(*receiver),
            Kind::Borrow { value, .. } => Some(*value),
            _ => None,
        });
        around.all(|node| match tree.kind(node) {
            Kind::MethodCall { .. } => gives_all_letters(self.project, Place { node, ..code }),
            _ => true,
        })
    }
}

/// The variable with the character in the input of a test. In `|(number, letter)|`, that is the
/// second one. For the `(key, value)` of a map, a test of the value says nothing about the key.
fn letter_in(file: &File, input: NodeId, has_numbers: bool) -> Option<VariableId> {
    let tree = &file.tree;
    let pattern = |node| {
        let mut inside = tree.inside(node);
        inside.find_map(|id| match tree.kind(id) {
            Kind::Pattern { parts, .. } => Some(&parts[..]),
            _ => None,
        })
    };
    let letter = match (pattern(input), has_numbers) {
        (None, false) => input,
        (Some(&[_, letter]), true) if pattern(letter).is_none() => letter,
        _ => return None,
    };
    let mut names = tree.inside(letter);
    let name = names.find(|&id| matches!(tree.kind(id), Kind::Binding { .. }))?;
    file.names.variable(name)
}

/// Whether a method gets each character with its number, as after `name.char_indices()`.
fn has_numbers(tree: &Tree, code: NodeId) -> bool {
    let mut code = code;
    while let Kind::MethodCall {
        receiver, method, ..
    } = tree.kind(code)
    {
        match tree.text(*method) {
            "char_indices" | "enumerate" => return true,
            "by_ref" | "filter" | "inspect" | "peekable" | "rev" | "skip" | "skip_while"
            | "step_by" | "take" | "take_while" => code = *receiver,
            _ => return false,
        }
    }
    false
}

/// Whether a method gives all characters of a text, as `chars` does. Your own `chars` or
/// `as_str` can give something else.
pub fn gives_all_letters(project: &Project, call: Place) -> bool {
    let tree = &project.file(call.file).tree;
    let Kind::MethodCall { method, .. } = tree.kind(call.node) else {
        return false;
    };
    let method = tree.text(*method);
    let calls = project.calls();
    project.effect_of(method).is(CallFact::Letters)
        && !foreign::can_be_added(project, call)
        && calls.named_targets(project, call).is_empty()
}

/// Whether there are only letters or digits from one character to another.
fn is_harmless_range(tree: &Tree, first: NodeId, last: NodeId) -> bool {
    let letter = |id: NodeId| {
        let text = tree.text(tree.node(id).span);
        let text = text.strip_prefix('b').unwrap_or(text);
        let mut inside = text.strip_prefix('\'')?.strip_suffix('\'')?.chars();
        inside.next().filter(|_| inside.next().is_none())
    };
    match (letter(first), letter(last)) {
        (Some(first), Some(last)) => {
            let kinds = [
                char::is_ascii_digit,
                char::is_ascii_lowercase,
                char::is_ascii_uppercase,
            ];
            kinds.iter().any(|is| is(&first) && is(&last))
        }
        _ => false,
    }
}

/// Whether some code has a single character in it, as in `c == '-'`.
pub fn has_a_character(tree: &Tree, code: NodeId) -> bool {
    let mut inside = tree.inside(code);
    inside.any(|id| matches!(tree.kind(id), Kind::Literal(Literal::Char)))
}
