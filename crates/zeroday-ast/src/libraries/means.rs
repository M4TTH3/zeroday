//! What a macro of a library stands for, as plain code.

use std::sync::OnceLock;

use crate::name::problem_of;
use crate::steps::{Language, Part};
use crate::{ExitKind, NodeId, Tree};

/// What somebody wrote about one macro, see [`Library::macro_means`](super::Library::macro_means).
#[derive(Debug)]
pub struct MacroMeaning {
    /// Its full name, such as `billing::check!`.
    pub name: &'static str,
    /// The same with its inputs, such as `billing::check!($ok, $message..)`.
    pub call: &'static str,
    /// The names of the inputs, without the `$`.
    inputs: Vec<&'static str>,
    /// Whether the last one is for all that are left, as with `$message..`.
    takes_rest: bool,
    /// The code as it is written.
    pub text: &'static str,
    /// The same after somebody has read it, or why nobody can.
    code: OnceLock<Result<PlainCode, String>>,
}

/// The code that a macro stands for. This is so little that every language can turn it into steps.
#[derive(Clone, Debug, PartialEq)]
pub enum PlainCode {
    /// An input of the macro, by its number.
    Input(usize),
    /// What a pattern gave this name to.
    Name(String),
    /// A value that holds no data, such as `Poll::Pending`, `()` or a text.
    Plain,
    /// `None`
    Missing,
    /// `Ok(x)`, `Some(x)` or `Err(x)`, which is the [`Part`] that the `x` is.
    Make(Part, Box<PlainCode>),
    /// `{ a; b }`
    Block {
        /// What runs, one after another.
        body: Vec<PlainCode>,
        /// The last line, if that is the value of the block.
        value: Option<Box<PlainCode>>,
    },
    /// `if a { b } else { c }`
    If {
        /// What it asks.
        question: PlainQuestion,
        /// What runs if that is true.
        then: Box<PlainCode>,
        /// What runs if it is not.
        otherwise: Option<Box<PlainCode>>,
    },
    /// `match a { Ok(b) => c, _ => d }`. Each pattern is only tried after those before it, and the
    /// last one always fits.
    Match {
        /// What the patterns are for.
        on: Box<PlainCode>,
        /// The patterns, and what runs if one fits.
        arms: Vec<(PlainPattern, PlainCode)>,
    },
    /// `return a`
    Return(Option<Box<PlainCode>>),
    /// `panic!(a)`
    Panic(Vec<PlainCode>),
}

/// What an `if` in a [`PlainCode`] asks.
#[derive(Clone, Debug, PartialEq)]
pub enum PlainQuestion {
    /// Whether an input of the macro is true, by its number.
    Input(usize),
    /// `!a`
    Not(Box<PlainQuestion>),
    /// `a == b`
    Equal(Box<[PlainCode; 2]>),
    /// `a != b`
    NotEqual(Box<[PlainCode; 2]>),
    /// `cfg!(a)`, which is not the same in every build.
    Build,
}

/// A pattern in a [`PlainCode`].
#[derive(Clone, Debug, PartialEq)]
pub struct PlainPattern {
    /// What it fits.
    pub fits: Fits,
    /// The name for what is in that, or for all of it with [`Fits::All`].
    pub name: Option<String>,
}

/// What a [`PlainPattern`] fits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fits {
    /// Everything, as `x` and `_` do.
    All,
    /// `Ok(x)`, `Some(x)` or `Err(x)`.
    Part(Part),
    /// `None`
    Missing,
    /// Something like `Poll::Ready(x)`. Nobody knows if it fits.
    Other,
}

impl MacroMeaning {
    /// The same as [`MacroMeaning::new`], and the name has to say which library it is from.
    pub(super) fn with_full_name(call: &'static str, text: &'static str) -> Result<Self, String> {
        let meaning = Self::new(call, text)?;
        match meaning.name.contains("::") {
            true => Ok(meaning),
            false => Err(super::can_be_of_any(meaning.name)),
        }
    }

    /// Reads how the macro is used. An error says what is wrong with that.
    pub(super) fn new(call: &'static str, text: &'static str) -> Result<Self, String> {
        let wrong = |what: String| {
            format!("{call:?} {what}. Write it like \"billing::check!($ok, $message..)\"")
        };
        let parts = call.split_once('!');
        let parts = parts.and_then(|(path, inputs)| {
            let inputs = inputs.trim().strip_prefix('(')?.strip_suffix(')')?;
            Some((path, inputs))
        });
        let Some((path, inputs)) = parts else {
            return Err(wrong("is no macro with its inputs".to_owned()));
        };
        let name = &call[..=path.len()];
        if let Some(problem) = problem_of(path) {
            return Err(problem);
        }
        let mut inputs: Vec<&str> = inputs.split(',').map(str::trim).collect();
        // There can be a comma after the last one, or nothing at all.
        inputs.pop_if(|last| last.is_empty());
        let rest = inputs.last().and_then(|last| last.strip_suffix(".."));
        if let (Some(rest), Some(last)) = (rest, inputs.last_mut()) {
            *last = rest;
        }
        let mut names = Vec::with_capacity(inputs.len());
        for input in inputs {
            let is_allowed = |letter: char| letter.is_alphanumeric() || letter == '_';
            let name = input.strip_prefix('$');
            let name = name.filter(|name| !name.is_empty() && name.chars().all(is_allowed));
            let Some(name) = name else {
                return Err(wrong(format!("has the input {input:?}, which is no $name")));
            };
            if name != "_" && names.contains(&name) {
                return Err(wrong(format!("has two inputs called ${name}")));
            }
            names.push(name);
        }
        Ok(MacroMeaning {
            name,
            call,
            inputs: names,
            takes_rest: rest.is_some(),
            text,
            code: OnceLock::new(),
        })
    }

    /// The code that the macro stands for. An error says why nobody can read it.
    pub fn code(&self, language: &dyn Language) -> Result<&PlainCode, String> {
        let read = || {
            let code = language.plain_code(self.text, &self.inputs)?;
            self.check(&code)?;
            Ok(code)
        };
        let code = self.code.get_or_init(read).as_ref();
        code.map_err(|why| format!("`{}` cannot mean `{}`, because {why}", self.call, self.text))
    }

    /// Looks for inputs that the code uses in a wrong way, or not at all.
    fn check(&self, code: &PlainCode) -> Result<(), String> {
        let mut is_used = vec![false; self.inputs.len()];
        for part in code.all() {
            let number = match part {
                PlainCode::Input(number) => *number,
                PlainCode::If { question, .. } => match question.inner() {
                    PlainQuestion::Input(number) if self.is_rest(*number) => {
                        let name = self.inputs[*number];
                        return Err(format!(
                            "`${name}..` can be several, and an `if` asks only one"
                        ));
                    }
                    PlainQuestion::Input(number) => *number,
                    _ => continue,
                },
                _ => continue,
            };
            is_used[number] = true;
        }
        let mut names = self.inputs.iter().zip(is_used);
        match names.find(|(name, is_used)| !is_used && **name != "_") {
            Some((name, _)) => Err(format!(
                "nothing uses `${name}`. Write `$_` if that is right"
            )),
            None => Ok(()),
        }
    }

    /// Whether this input is for all that are left.
    pub fn is_rest(&self, number: usize) -> bool {
        self.takes_rest && number + 1 == self.inputs.len()
    }

    /// The numbers of the inputs that run, and that no code names.
    pub fn without_a_name(&self) -> impl Iterator<Item = usize> {
        let inputs = self.inputs.iter().enumerate();
        inputs
            .filter(|(_, name)| **name == "_")
            .map(|(number, _)| number)
    }

    /// The code for each input of a call, such as `check!(ok, "no")`. For the last one, it can be
    /// several or nothing. `None` if the call has other inputs than this macro.
    pub fn inputs_of(&self, tree: &Tree, args: &[NodeId]) -> Option<Vec<Vec<NodeId>>> {
        let mut inputs = written(tree, args);
        let own = self.inputs.len();
        if self.takes_rest && inputs.len() + 1 >= own {
            let rest = inputs.split_off(own - 1).concat();
            inputs.push(rest);
        }
        (inputs.len() == own).then_some(inputs)
    }
}

/// The inputs as somebody wrote them. The `name` in `"no {name}"` is a part of that text.
fn written(tree: &Tree, args: &[NodeId]) -> Vec<Vec<NodeId>> {
    let mut all: Vec<Vec<NodeId>> = Vec::new();
    for &arg in args {
        let start = tree.node(arg).span.start;
        let is_around = |inputs: &&mut Vec<NodeId>| {
            let span = tree.node(inputs[0]).span;
            span.start <= start && start < span.end
        };
        match all.iter_mut().find(is_around) {
            Some(around) => around.push(arg),
            None => all.push(vec![arg]),
        }
    }
    all
}

impl PlainCode {
    /// This code and everything in it, in the order it is written. What an `if` asks is no code of
    /// its own, but both sides of `a == b` are.
    fn all(&self) -> Vec<&PlainCode> {
        let mut found = Vec::new();
        let mut todo = vec![self];
        while let Some(code) = todo.pop() {
            found.push(code);
            let first = todo.len();
            match code {
                PlainCode::Input(_)
                | PlainCode::Name(_)
                | PlainCode::Plain
                | PlainCode::Missing => {}
                PlainCode::Make(_, inside) => todo.push(inside),
                PlainCode::Block { body, value } => {
                    todo.extend(body.iter().chain(value.as_deref()));
                }
                PlainCode::If {
                    question,
                    then,
                    otherwise,
                } => {
                    todo.extend(question.sides());
                    todo.push(then);
                    todo.extend(otherwise.as_deref());
                }
                PlainCode::Match { on, arms } => {
                    todo.push(on);
                    todo.extend(arms.iter().map(|(_, code)| code));
                }
                PlainCode::Return(value) => todo.extend(value.as_deref()),
                PlainCode::Panic(inputs) => todo.extend(inputs),
            }
            todo[first..].reverse();
        }
        found
    }

    /// The only comparison such as `a == b`. An answer about the macro is about that one. `None` if
    /// there are several, or none.
    pub fn comparison(&self) -> Option<&PlainQuestion> {
        let all = self.all().into_iter();
        let mut questions = all.filter_map(|code| match code {
            PlainCode::If { question, .. } => Some(question.inner()),
            _ => None,
        });
        let first = questions.find(|question| !question.sides().is_empty())?;
        let is_only = questions.all(|question| question.sides().is_empty());
        is_only.then_some(first)
    }

    /// The questions that have a known answer after this, because the function ends if they have the
    /// other one. None of them starts with a `!`.
    pub fn checks(&self) -> Vec<(&PlainQuestion, bool)> {
        let mut found = Vec::new();
        let mut todo = vec![self];
        while let Some(code) = todo.pop() {
            match code {
                PlainCode::Block { body, value } => {
                    todo.extend(body.iter().chain(value.as_deref()))
                }
                PlainCode::If {
                    question,
                    then,
                    otherwise,
                } => {
                    let goes_on = |code: &PlainCode| !code.always_leaves();
                    let if_yes = goes_on(then);
                    if if_yes != otherwise.as_deref().is_none_or(goes_on) {
                        found.push((question.inner(), if_yes == question.is_plain()));
                    }
                }
                _ => {}
            }
        }
        found.retain(|(question, _)| !matches!(question, PlainQuestion::Build));
        found
    }

    /// Whether not every build runs the same code.
    pub fn depends_on_build(&self) -> bool {
        let is_build = |code: &PlainCode| match code {
            PlainCode::If { question, .. } => matches!(question.inner(), PlainQuestion::Build),
            _ => false,
        };
        self.all().into_iter().any(is_build)
    }

    /// Whether the code after it never runs.
    pub fn always_leaves(&self) -> bool {
        // All of these have to leave.
        let mut todo = vec![self];
        while let Some(code) = todo.pop() {
            let is_exit =
                |code: &PlainCode| matches!(code, PlainCode::Return(_) | PlainCode::Panic(_));
            match code {
                code if is_exit(code) => {}
                PlainCode::Block { body, .. } if body.iter().any(is_exit) => {}
                PlainCode::Block { body, value } => match value.as_deref().or(body.last()) {
                    Some(last) => todo.push(last),
                    None => return false,
                },
                PlainCode::If {
                    then,
                    otherwise: Some(otherwise),
                    ..
                } => todo.extend([&**then, &**otherwise]),
                PlainCode::Match { arms, .. } => todo.extend(arms.iter().map(|(_, code)| code)),
                _ => return false,
            }
        }
        true
    }

    /// How the function can end here with an error or a panic, and whether it always does. See
    /// [`ends`](crate::ends).
    pub fn ends(&self) -> Option<(ExitKind, bool)> {
        let how = self.all().into_iter().find_map(|code| match code {
            PlainCode::Panic(_) => Some(ExitKind::Panic),
            PlainCode::Return(Some(value)) => match **value {
                PlainCode::Make(Part::Error, _) => Some(ExitKind::Error),
                _ => None,
            },
            _ => None,
        });
        Some((how?, self.always_leaves()))
    }
}

impl PlainQuestion {
    /// The question without each `!`.
    fn inner(&self) -> &PlainQuestion {
        let mut inner = self;
        while let PlainQuestion::Not(inside) = inner {
            inner = inside;
        }
        inner
    }

    /// Whether a yes here is a yes for the question inside, so there is no `!`, or two of them.
    fn is_plain(&self) -> bool {
        let (mut inner, mut is_plain) = (self, true);
        while let PlainQuestion::Not(inside) = inner {
            (inner, is_plain) = (inside, !is_plain);
        }
        is_plain
    }

    /// Both sides of a comparison, or nothing.
    fn sides(&self) -> &[PlainCode] {
        match self.inner() {
            PlainQuestion::Equal(sides) | PlainQuestion::NotEqual(sides) => &**sides,
            _ => &[],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Libraries, Library};

    #[test]
    fn a_wrong_macro_says_what_to_do() {
        let hint = "Write it like \"billing::check!($ok, $message..)\"";
        for (call, error) in [
            ("billing::check", "is no macro with its inputs"),
            ("billing::check!", "is no macro with its inputs"),
            (
                "billing::check!(ok)",
                "has the input \"ok\", which is no $name",
            ),
            (
                "billing::check!($a.., $b)",
                "has the input \"$a..\", which is no $name",
            ),
            ("billing::check!($a, $a)", "has two inputs called $a"),
        ] {
            let file = Library::rust("billing").macro_means(call, "return");
            let found = Libraries::none().with_yours(vec![file]).unwrap_err();
            let expected = format!("in the library file billing, {call:?} {error}. {hint}");
            assert_eq!(found, expected);
        }
        let file = Library::rust("billing").macro_means("check!($ok)", "return");
        let found = Libraries::none().with_yours(vec![file]).unwrap_err();
        let expected = "in the library file billing, \"check!\" can be of any library. Write its \
                        full name, such as billing::check!";
        assert_eq!(found, expected);
    }
}
