//! Writes down the steps of a function.

use std::fmt::Write;

use super::{
    Block, Body, BuiltIn, Callee, Const, EndKind, Is, Mark, Part, Shape, Sign, Spot, Step,
    StepKind, Var,
};
use crate::{ExitKind, File, NodeId, Tree};

impl Body {
    /// Every step on a line of its own, as in `b0: id = input 0`. `file` is where the code is.
    pub fn text(&self, file: &File) -> String {
        let text = Text {
            body: self,
            file,
            tree: &file.tree,
        };
        let blocks = (0..).zip(&self.blocks);
        blocks
            .map(|(number, block)| text.block(number, block))
            .collect()
    }

    /// A variable of the code has its name, and a number if there are several. The others are `_1`,
    /// `_2` and so on.
    pub(super) fn name_of(&self, var: Var, file: &File) -> String {
        let text = |var: usize| {
            let node = file.names.created_at(self.names[var]?);
            Some(file.tree.text(file.tree.kind(node).name()?))
        };
        let Some(name) = text(var.index()) else {
            return format!("_{}", var.index());
        };
        let same = (0..var.index()).filter(|&other| text(other) == Some(name));
        match same.count() {
            0 => name.to_owned(),
            count => format!("{name}#{}", count + 1),
        }
    }
}

struct Text<'a> {
    body: &'a Body,
    file: &'a File,
    tree: &'a Tree,
}

impl Text<'_> {
    fn block(&self, number: usize, block: &Block) -> String {
        let mut all = String::new();
        let steps = block.steps.iter().map(|step| self.step(step));
        let lines = steps.chain([self.end(block)]);
        for (at, line) in lines.enumerate() {
            let start = match at {
                0 => format!("b{number}:"),
                _ => String::new(),
            };
            // Writing to a `String` never fails.
            let _ = writeln!(all, "{start:<5}{line}");
        }
        all
    }

    fn step(&self, step: &Step) -> String {
        let code = || self.code(step.node);
        let what = match &step.kind {
            StepKind::Input { first, last, .. } if first == last => format!("input {first}"),
            StepKind::Input { first, last, .. } if first + 1 == *last => {
                format!("input {first} or {last}")
            }
            StepKind::Input { first, last, .. } => format!("input {first} to {last}"),
            StepKind::Const { value, .. } => match value {
                Const::Bool(value) => format!("const {value}"),
                Const::Text | Const::Number | Const::Letter | Const::Missing => {
                    format!("const {}", code())
                }
                Const::Name(name) => format!("name {}", self.code(*name)),
                Const::Nothing => "const ()".to_owned(),
            },
            StepKind::Copy { from, .. } => format!("copy {}", self.spot(from)),
            StepKind::Ref { of, is_mutable, .. } => {
                let mutable = if *is_mutable { "mut " } else { "" };
                format!("ref {mutable}{}", self.spot(of))
            }
            StepKind::Op { sign, args, .. } => {
                let args: Vec<String> = args.iter().map(|&arg| self.var(arg)).collect();
                match &args[..] {
                    [left, right] => format!("op {left} {} {right}", self.sign(*sign)),
                    args => format!("op {} {}", self.sign(*sign), args.join(" ")),
                }
            }
            StepKind::Make {
                what, parts, base, ..
            } => self.made(*what, parts, *base),
            StepKind::Replace { at, from } => {
                return format!("replace {} = {}", self.spot(at), self.var(*from));
            }
            StepKind::Add { at, sign, from } => {
                let sign = sign.map_or("<-".into(), |sign| self.sign(sign));
                return format!("add {} {sign} {}", self.spot(at), self.var(*from));
            }
            StepKind::Call { callee, args, .. } => {
                format!("call {}({})", self.callee(*callee), self.vars(args))
            }
            StepKind::Function { uses, .. } => format!("function [{}]", self.vars(uses)),
            StepKind::Unknown { uses, .. } => format!("unknown [{}]", self.vars(uses)),
            StepKind::Mark(Mark::Done) => return format!("done {}", code()),
            StepKind::Mark(Mark::Last(how)) => {
                return format!("mark last {} {}", how_text(*how), code());
            }
            StepKind::Mark(Mark::Answer { is, only_no_error }) => {
                return match only_no_error {
                    true => format!("mark {} went well", code()),
                    false => format!("mark {} is {is}", code()),
                };
            }
            StepKind::Mark(Mark::Endless) => return "mark endless".to_owned(),
        };
        let to = step.kind.sets().map(|to| self.var(to));
        format!("{} = {what}", to.unwrap_or_default())
    }

    fn made(&self, what: Shape, parts: &[(Part, Var)], base: Option<Var>) -> String {
        let named = || {
            let parts = parts.iter().map(|&(part, from)| {
                let name = self.part(part);
                format!("{}: {}", name.trim_start_matches('.'), self.var(from))
            });
            let base = base.map(|base| format!("..{}", self.var(base)));
            parts.chain(base).collect::<Vec<_>>().join(", ")
        };
        let plain = || {
            let parts = parts.iter().map(|&(_, from)| self.var(from));
            parts.collect::<Vec<_>>().join(", ")
        };
        match what {
            Shape::List => format!("make [{}]", plain()),
            Shape::Tuple => format!("make ({})", plain()),
            Shape::Range => format!("make range {{{}}}", named()),
            Shape::Type(name) => format!("make {} {{{}}}", self.code(name), named()),
            Shape::Result => format!("make {{{}}}", named()),
        }
    }

    fn end(&self, block: &Block) -> String {
        match &block.end.kind {
            EndKind::Goto(to) => format!("goto b{}", to.index()),
            EndKind::Branch { test: None, ways } => {
                let ways: Vec<String> = ways.iter().map(|to| format!("b{}", to.index())).collect();
                format!("branch {}", ways.join(" or "))
            }
            EndKind::Branch {
                test: Some(test),
                ways,
            } => {
                let is = match test.is {
                    Is::True => "is true".to_owned(),
                    Is::Ok => "is ok".to_owned(),
                    Is::Like(pattern) => format!("is like {}", self.code(pattern)),
                };
                let ways: Vec<String> = ways.iter().map(|to| format!("b{}", to.index())).collect();
                format!(
                    "branch {} {is}: {}",
                    self.var(test.on),
                    ways.join(", else ")
                )
            }
            EndKind::Leave { how, value } => {
                let how = how.map(|how| format!(" {}", how_text(how)));
                let value = value.map(|value| format!(" {}", self.var(value)));
                format!(
                    "end{}{}",
                    how.unwrap_or_default(),
                    value.unwrap_or_default()
                )
            }
            EndKind::Never => "end never".to_owned(),
        }
    }

    fn var(&self, var: Var) -> String {
        self.body.name_of(var, self.file)
    }

    fn vars(&self, vars: &[Var]) -> String {
        let vars: Vec<String> = vars.iter().map(|&var| self.var(var)).collect();
        vars.join(", ")
    }

    fn spot(&self, spot: &Spot) -> String {
        let parts = spot.parts.iter().map(|&part| self.part(part));
        self.var(spot.var) + &parts.collect::<String>()
    }

    fn part(&self, part: Part) -> String {
        match part {
            Part::Field(name) => match self.tree.text(name) {
                // `.0` is a number.
                text if text.starts_with(|first: char| first.is_ascii_digit()) => {
                    format!(".{text:?}")
                }
                text => format!(".{text}"),
            },
            Part::Number(number) => format!(".{number}"),
            Part::Case(name) => format!(".{}", self.code(name)),
            Part::Last(number) => format!(".last-{number}"),
            Part::Inside => ".inside".to_owned(),
            Part::Ok => ".ok".to_owned(),
            Part::Some => ".some".to_owned(),
            Part::Error => ".error".to_owned(),
            Part::At(place) => format!("[{}]", self.var(place)),
            Part::Slice => "[..]".to_owned(),
            Part::Any => "[?]".to_owned(),
            Part::Behind => ".*".to_owned(),
        }
    }

    fn sign(&self, sign: Sign) -> String {
        match sign {
            Sign::Written(sign) => self.tree.text(sign),
            Sign::Equal => "==",
            Sign::NotEqual => "!=",
            Sign::As => "as",
        }
        .to_owned()
    }

    fn callee(&self, callee: Callee) -> String {
        match callee {
            Callee::Function(name) => self.code(name),
            Callee::Method(name) => format!(".{}", self.tree.text(name)),
            Callee::Macro(name) => format!("{}!", self.code(name)),
            Callee::Value(function) => format!("value {}", self.var(function)),
            Callee::BuiltIn(BuiltIn::Await) => "await".to_owned(),
            Callee::BuiltIn(BuiltIn::Next) => "next".to_owned(),
            Callee::BuiltIn(BuiltIn::Into) => "into".to_owned(),
            Callee::BuiltIn(BuiltIn::Yield) => "yield".to_owned(),
        }
    }

    /// Some code on one line, and only its start if it is long.
    fn code(&self, node: NodeId) -> String {
        const LENGTH: usize = 30;

        let text = self.tree.text(self.tree.node(node).span);
        let words: Vec<&str> = text.split_whitespace().collect();
        let text = words.join(" ");
        match text.char_indices().nth(LENGTH) {
            Some((end, _)) => format!("{}..", &text[..end]),
            None => text,
        }
    }
}

fn how_text(how: ExitKind) -> &'static str {
    match how {
        ExitKind::End => "value",
        ExitKind::Return => "return",
        ExitKind::Error => "error",
        ExitKind::Panic => "crash",
        ExitKind::Break => "break",
        ExitKind::Continue => "continue",
    }
}
