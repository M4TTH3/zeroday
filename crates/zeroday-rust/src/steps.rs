//! Turns Rust code into the core steps of `zeroday-ast`.
//!
//! The parts of some code come in the order they run, and after them the step for the code itself.
//! `steps_of` and `statement` say what each [`Kind`] of code turns into. One that is missing in both
//! counts as something that is only defined here, such as a `struct`. Then what is in it has no steps,
//! and there is no error.
//!
//! The rest is in `steps/`:
//!
//! - `choices`: `if`, `match`, conditions such as `a && b`, and how branches meet again.
//! - `jumps`: loops, and everything that leaves one or the function, such as `break` and `x?`.
//! - `patterns`: what gets a value, as in `let`, `x = y` and the inputs of a function.
//! - `macros`: calls of macros such as `assert!` and `select!`, whose inputs are no usual code.
//! - `means` and `plain_code`: macros for which a library file says what code they stand for.
//! - `conditional`: code with a `#[cfg]`, and other code that may not run.

mod choices;
mod conditional;
mod jumps;
mod macros;
mod means;
mod patterns;
mod plain_code;

use std::collections::{HashMap, HashSet};

use zeroday_ast::steps::{
    BlockId, Body, BodyBuilder, BuiltIn, Callee, Const, Difference, EndKind, Language, MacroRule,
    Mark, Part, Reader, Shape, Sign, Spot, StepKind, Var,
};
use zeroday_ast::{
    ExitKind, File, Kind, LeavingMacros, Literal, NodeId, Place, PlainCode, Project, Span, Tree,
    VariableId,
};

use jumps::Frame;

/// Knows how Rust code is turned into core steps.
#[derive(Debug)]
pub(crate) struct Rust;

impl Language for Rust {
    fn body(&self, project: &Project, root: Place, reader: Reader) -> Option<Body> {
        let mut cutter = Cutter::new(project, project.leaving_macros(), root, reader);
        let tree = cutter.tree;
        let (params, code) = match tree.kind(root.node) {
            Kind::Function { params, body, .. } => (&params[..], Some((*body)?)),
            Kind::Closure { params, body, .. } => (&params[..], Some(*body)),
            Kind::Async { body } => (&[][..], Some(*body)),
            Kind::Global { value, .. } => (&[][..], Some((*value)?)),
            Kind::Macro { args, .. } if cutter.is_stream(root.node) => {
                let all = cutter.all(args);
                let kind = EndKind::Leave {
                    how: Some(ExitKind::End),
                    value: all.last().copied(),
                };
                let last = args.last().copied();
                cutter.out.end(last.unwrap_or(root.node), kind);
                return Some(cutter.out.finish());
            }
            _ => (&[][..], Some(root.node)),
        };
        cutter.inputs(params);
        let last = code.map(|code| cutter.last_values(code));
        cutter.last.extend(last.into_iter().flatten());
        let value = code.and_then(|code| cutter.value(code));
        let kind = EndKind::Leave { how: None, value };
        cutter.out.end(code.unwrap_or(root.node), kind);
        Some(cutter.out.finish())
    }

    fn question(&self, project: &Project, code: Place, reader: Reader) -> Option<Body> {
        let mut cutter = Cutter::new(project, project.leaving_macros(), code, reader);
        let no = cutter.out.block();
        cutter.test(code.node, no);
        let yes = cutter.out.current();
        cutter.out.start(no);
        for (block, is) in [(no, false), (yes, true)] {
            cutter.out.resume(block);
            let value = Const::Bool(is);
            let value = cutter.made(code.node, |to| StepKind::Const { to, value });
            let kind = EndKind::Leave {
                how: Some(ExitKind::End),
                value: Some(value),
            };
            cutter.out.end(code.node, kind);
        }
        Some(cutter.out.finish())
    }

    fn rule(&self, project: &Project, macros: &LeavingMacros, rule: &MacroRule) -> Body {
        let mut cutter = Cutter::new(project, macros, rule.of, Reader::Order);
        cutter.optional = rule.optional;
        for &code in rule.code {
            cutter.value(code);
        }
        let kind = EndKind::Leave {
            how: Some(ExitKind::End),
            value: None,
        };
        cutter.out.end(rule.of.node, kind);
        cutter.out.finish()
    }

    fn plain_code(&self, text: &str, inputs: &[&str]) -> Result<PlainCode, String> {
        plain_code::read(text, inputs)
    }
}

/// Cuts a function into steps.
struct Cutter<'a> {
    project: &'a Project,
    macros: &'a LeavingMacros,
    file: &'a File,
    tree: &'a Tree,
    root: Place,
    /// Who wants the steps.
    reader: Reader,
    out: BodyBuilder,
    /// What a `break` can leave, from the outside in.
    frames: Vec<Frame<'a>>,
    /// The code that gives the result.
    last: HashSet<NodeId>,
    /// The same for a `return` with several branches, as in `return match x { .. }`.
    returned: HashSet<NodeId>,
    /// Lines that can all be the value of a block, and the variable for it, see
    /// [`Cutter::one_of_the_last`].
    last_lines: HashMap<NodeId, Var>,
    /// See [`MacroRule::optional`].
    optional: &'a [Span],
    /// Where the branches of a `select!` start, until we know what this one waits for. Only for
    /// [`Difference::OneRound`].
    waits: Option<BlockId>,
    /// How often each macro that stands for some code was cut into steps.
    cut_macros: HashMap<NodeId, usize>,
}

impl<'a> Cutter<'a> {
    fn new(project: &'a Project, macros: &'a LeavingMacros, root: Place, reader: Reader) -> Self {
        let file = project.file(root.file);
        Cutter {
            project,
            macros,
            file,
            tree: &file.tree,
            root,
            reader,
            out: BodyBuilder::new(root.node),
            frames: Vec::new(),
            last: HashSet::new(),
            returned: HashSet::new(),
            last_lines: HashMap::new(),
            optional: &[],
            waits: None,
            cut_macros: HashMap::new(),
        }
    }

    // Helpers

    /// Whether the steps are for somebody who sees this.
    fn sees(&self, what: Difference) -> bool {
        self.reader.sees(what)
    }

    fn text(&self, span: Span) -> &'a str {
        self.tree.text(span)
    }

    fn text_of(&self, node: NodeId) -> &'a str {
        self.text(self.tree.node(node).span)
    }

    fn at(&self, node: NodeId) -> Place {
        Place { node, ..self.root }
    }

    fn last_values(&self, node: NodeId) -> Vec<NodeId> {
        match self.sees(Difference::OneRound) {
            // A `select!` gives something too if no branch runs.
            true => self.tree.branch_values(node),
            false => self.project.last_values(self.at(node)),
        }
    }

    /// A variable of the code. With `let a = 1; #[cfg(unix)] let a = 2;`, both are the same one.
    fn named(&mut self, variable: VariableId) -> Var {
        self.out.named(self.file.names.first_version(variable))
    }

    fn variable(&mut self, node: NodeId) -> Option<Var> {
        let variable = self.file.names.variable(node)?;
        Some(self.named(variable))
    }

    /// Adds the step for some code, which sets a new variable.
    fn gives(&mut self, node: NodeId, kind: impl FnOnce(Var) -> StepKind) -> Var {
        let to = self.out.var();
        self.out.done_by(node, kind(to));
        to
    }

    /// The same for a step that nobody wrote.
    fn made(&mut self, node: NodeId, kind: impl FnOnce(Var) -> StepKind) -> Var {
        let to = self.out.var();
        self.out.made(node, kind(to));
        to
    }

    /// Everything in some code has run.
    fn done(&mut self, node: NodeId) {
        self.out.done(node);
    }

    /// If some code gives the result of the function, says so right after it.
    fn say_if_last(&mut self, node: NodeId) {
        let is_last = self.last.contains(&node);
        if !is_last && !self.returned.contains(&node) || !self.out.is_reached() {
            return;
        }
        let how = match self.is_error(node) {
            true => ExitKind::Error,
            false if is_last => ExitKind::End,
            false => ExitKind::Return,
        };
        self.out.made(node, StepKind::Mark(Mark::Last(how)));
    }

    fn set_nothing(&mut self, node: NodeId, to: Var) {
        let value = Const::Nothing;
        self.out.made(node, StepKind::Const { to, value });
    }

    /// Nobody gets to the code after this, but it has steps too.
    fn start_dead_code(&mut self) {
        let dead = self.out.block();
        self.out.start(dead);
    }

    // Values
    //
    // `value` adds the steps of some code, and is for code that does not have to give anything.
    // `something` always gives a variable, for an input or an operator. `reference` is for code whose
    // value can change, as in `&x`, `x.change()` and `x.y`.

    /// The value of some code, also if it gives nothing.
    fn something(&mut self, node: NodeId) -> Var {
        self.value(node).unwrap_or_else(|| self.nothing(node))
    }

    fn nothing(&mut self, node: NodeId) -> Var {
        let value = Const::Nothing;
        let nothing = self.made(node, |to| StepKind::Const { to, value });
        self.out.has_value(node, nothing);
        nothing
    }

    fn all(&mut self, nodes: &[NodeId]) -> Box<[Var]> {
        nodes.iter().map(|&node| self.something(node)).collect()
    }

    /// Adds the steps of some code. Gives `None` if it has no value, such as a `while`.
    fn value(&mut self, node: NodeId) -> Option<Var> {
        match self.can_be_missing(node) {
            true => self.conditional(node, |cutter| cutter.value_always(node)),
            false => self.value_always(node),
        }
    }

    /// The same for code that is there for sure, also with a `#[cfg]`.
    fn value_always(&mut self, node: NodeId) -> Option<Var> {
        let value = self.steps_of(node);
        if let Some(value) = value {
            self.out.has_value(node, value);
            if let Some(&to) = self.last_lines.get(&node) {
                let from = value.into();
                self.out.made(node, StepKind::Copy { to, from });
            }
        }
        self.say_if_last(node);
        value
    }

    /// A reference to some code, as `&x` and `x.change()` need it. Code such as `f(x)` is no variable
    /// and no part of one, so this is its value.
    fn reference(&mut self, node: NodeId) -> Var {
        let tree = self.tree;
        let reference = match tree.kind(node) {
            _ if self.can_be_missing(node) => return self.something(node),
            Kind::Path { .. } => match self.variable(node) {
                Some(var) => self.reference_to(node, var.into()),
                None => return self.something(node),
            },
            Kind::Field { of, name } => {
                let of = self.reference(*of);
                self.reference_to(node, Spot::from(of).part(self.field(*name)))
            }
            Kind::Index { of, index } => {
                let of = self.reference(*of);
                let item = self.item(of, *index);
                self.reference_to(node, item)
            }
            Kind::Unary { op, value } if self.text(*op) == "*" => {
                let value = self.reference(*value);
                self.reference_to(node, Spot::from(value).part(Part::Behind))
            }
            _ => return self.something(node),
        };
        self.out.has_value(node, reference);
        reference
    }

    fn reference_to(&mut self, node: NodeId, of: Spot) -> Var {
        self.gives(node, |to| StepKind::Ref {
            to,
            of,
            is_mutable: false,
        })
    }

    fn copy(&mut self, node: NodeId, from: impl Into<Spot>) -> Var {
        let from = from.into();
        self.gives(node, |to| StepKind::Copy { to, from })
    }

    /// The `name` or `0` after a dot.
    fn field(&self, name: Span) -> Part {
        match self.text(name).parse() {
            Ok(number) => Part::Number(number),
            Err(_) => Part::Field(name),
        }
    }

    /// What `list[index]` is.
    fn item(&mut self, list: Var, index: NodeId) -> Spot {
        let at = self.something(index);
        match self.tree.kind(index) {
            Kind::Other { name, .. } if *name == "range" => match self.text_of(index) {
                ".." => list.into(),
                _ => Spot::from(list).part(Part::Slice),
            },
            _ => Spot::from(list).part(Part::At(at)),
        }
    }

    fn steps_of(&mut self, node: NodeId) -> Option<Var> {
        let tree = self.tree;
        Some(match tree.kind(node) {
            Kind::Path { .. } => match self.variable(node) {
                Some(var) => self.copy(node, var),
                None if self.is_of_std(node, &["None"]) => self.constant(node, Const::Missing),
                None => self.constant(node, Const::Name(node)),
            },
            Kind::Literal(literal) => {
                let value = match literal {
                    Literal::Bool => Const::Bool(self.text_of(node) == "true"),
                    Literal::Text => Const::Text,
                    Literal::Number => Const::Number,
                    Literal::Char => Const::Letter,
                };
                self.constant(node, value)
            }
            Kind::Field { of, name } => {
                let of = self.reference(*of);
                self.copy(node, Spot::from(of).part(self.field(*name)))
            }
            Kind::Index { of, index } => {
                let of = self.reference(*of);
                let item = self.item(of, *index);
                self.copy(node, item)
            }
            Kind::Borrow { mutable, value } => {
                let (is_mutable, of) = (*mutable, self.reference(*value).into());
                self.gives(node, |to| StepKind::Ref { to, of, is_mutable })
            }
            Kind::Unary { op, value } if self.text(*op) == "*" => {
                let value = self.reference(*value);
                self.copy(node, Spot::from(value).part(Part::Behind))
            }
            Kind::Unary { op, value } if self.text(*op) != "!" => {
                let args = Box::new([self.something(*value)]);
                self.operator(node, Sign::Written(*op), args)
            }
            Kind::Binary { op, left, right } if !matches!(self.text(*op), "&&" | "||") => {
                let args = self.all(&[*left, *right]);
                self.operator(node, Sign::Written(*op), args)
            }
            Kind::Cast { value, .. } => {
                let args = Box::new([self.something(*value)]);
                self.operator(node, Sign::As, args)
            }
            Kind::Await { value } => {
                let args = Box::new([self.something(*value)]);
                self.call(node, Callee::BuiltIn(BuiltIn::Await), args)
            }
            Kind::Named { value, .. } => {
                let value = self.something(*value);
                self.done(node);
                value
            }
            Kind::List { .. } | Kind::Repeat { .. } | Kind::New { .. } => self.made_of_parts(node),
            Kind::Call { callee, args } => self.function_call(node, *callee, args),
            Kind::MethodCall { receiver, args, .. }
                if let [value] = args[..]
                    && self.sees(Difference::ThenIsIf)
                    && self.is_like_if(node, *receiver, value) =>
            {
                return self.if_then(node, *receiver, value);
            }
            Kind::MethodCall {
                receiver,
                method,
                args,
                ..
            } => {
                let receiver = self.reference(*receiver);
                let args = args.iter().map(|&arg| self.something(arg));
                let args: Vec<Var> = args.collect();
                let args = std::iter::once(receiver).chain(args).collect();
                let result = self.call(node, Callee::Method(*method), args);
                self.stop_after(node, result);
                result
            }
            Kind::Macro { path, args } => return self.macro_call(node, *path, args),
            Kind::Closure { .. } | Kind::Async { .. } => self.function(node),
            _ => return self.statement(node),
        })
    }

    /// The rest of [`Cutter::steps_of`], for code that decides what runs next, or that changes a
    /// variable.
    fn statement(&mut self, node: NodeId) -> Option<Var> {
        let tree = self.tree;
        match tree.kind(node) {
            Kind::Block { label, body, value } => return self.block(node, *label, body, *value),
            Kind::If {
                condition,
                then,
                otherwise,
            } => return self.if_else(node, *condition, *then, *otherwise),
            Kind::Match { on, arms } if !self.is_a_test(node) => {
                let value = self.reference(*on);
                let given = match self.sees(Difference::AnyArm) {
                    true => self.any_arm(node, value, arms),
                    false => self.choice(node, value, arms),
                };
                self.done(node);
                return given;
            }
            Kind::Match { .. }
            | Kind::LetCondition { .. }
            | Kind::Unary { .. }
            | Kind::Binary { .. } => return Some(self.answer(node)),
            Kind::Loop { label, body } => return self.endless(node, *label, *body),
            Kind::While {
                label,
                condition,
                body,
            } => self.while_loop(node, *label, *condition, *body),
            Kind::For {
                label,
                pattern,
                over,
                body,
            } => self.for_loop(node, *label, [*pattern, *over, *body]),
            Kind::OrReturn { value } => return Some(self.or_return(node, *value)),
            Kind::Return { value } => self.give_back(node, *value),
            Kind::Break { label, value } => self.leave_loop(node, *label, *value),
            Kind::Continue { label } => self.go_on(node, *label),
            Kind::Let {
                pattern,
                value,
                otherwise,
                ..
            } => self.create(node, *pattern, *value, *otherwise),
            Kind::Assign { target, op, value } => self.assign(node, *target, *op, *value),
            Kind::Other { name, children } if *name != "macro_rules" => {
                return self.other(node, name, children);
            }
            Kind::Binding { .. } | Kind::Pattern { .. } | Kind::AnyOf { .. } => {
                self.read_always(node);
            }
            Kind::Other { children, .. } if self.sees(Difference::MacroRunsHere) => {
                for &rule in children {
                    self.maybe(rule, |cutter| {
                        cutter.value(rule);
                        Box::default()
                    });
                }
                self.done(node);
            }
            // Something that is only defined here does not run.
            _ => self.done(node),
        }
        None
    }

    fn constant(&mut self, node: NodeId, value: Const) -> Var {
        self.gives(node, |to| StepKind::Const { to, value })
    }

    fn operator(&mut self, node: NodeId, sign: Sign, args: Box<[Var]>) -> Var {
        self.gives(node, |to| StepKind::Op { to, sign, args })
    }

    /// Code that runs later, which has a body of its own.
    fn function(&mut self, node: NodeId) -> Var {
        let uses = self.uses(node);
        self.gives(node, |to| StepKind::Function { to, uses })
    }

    fn call(&mut self, node: NodeId, callee: Callee, args: Box<[Var]>) -> Var {
        self.gives(node, |to| StepKind::Call { to, callee, args })
    }

    /// A call such as `f(x)`, also of a closure.
    fn function_call(&mut self, node: NodeId, callee: NodeId, args: &[NodeId]) -> Var {
        let function = match self.tree.kind(callee) {
            // Nothing runs at the name of a function.
            Kind::Path { .. } => self.variable(callee),
            _ => Some(self.something(callee)),
        };
        let all = self.all(args);
        let part = match args {
            [_] if self.is_of_std(callee, &["Ok"]) => Some(Part::Ok),
            [_] if self.is_of_std(callee, &["Some"]) => Some(Part::Some),
            [_] if self.is_of_std(callee, &["Err"]) => Some(Part::Error),
            _ => None,
        };
        let result = match part {
            Some(part) => {
                let parts = all.iter().map(|&value| (part, value)).collect();
                self.make(node, Shape::Result, parts, None)
            }
            None => {
                let callee = function.map_or(Callee::Function(callee), Callee::Value);
                self.call(node, callee, all)
            }
        };
        self.stop_after(node, result);
        result
    }

    /// Whether a name is one of these, and not one that the project made.
    fn is_of_std(&self, name: NodeId, all: &[&str]) -> bool {
        let last = self.tree.kind(name).name().map(|name| self.text(name));
        let Some(last) = last.filter(|last| all.contains(last)) else {
            return false;
        };
        let names = self.file.names.globals(name);
        names.iter().all(|full| {
            let owner = full.strip_suffix(last).unwrap_or(full);
            // `Result::Err` is the same, also with the `Result` of another library.
            let ty = owner.trim_end_matches("::").rsplit("::").next();
            let is_known = matches!(ty, Some("Result" | "Option"));
            owner.is_empty() || is_known && !self.project.is_own(full)
        })
    }

    /// Whether this is `Err(x)`.
    fn is_error(&self, node: NodeId) -> bool {
        match self.tree.kind(node) {
            Kind::Call { callee, .. } => self.is_of_std(*callee, &["Err"]),
            _ => false,
        }
    }

    fn make(
        &mut self,
        node: NodeId,
        what: Shape,
        parts: Box<[(Part, Var)]>,
        base: Option<Var>,
    ) -> Var {
        self.gives(node, |to| StepKind::Make {
            to,
            what,
            parts,
            base,
        })
    }

    /// A list, a tuple or a struct.
    fn made_of_parts(&mut self, node: NodeId) -> Var {
        let tree = self.tree;
        match tree.kind(node) {
            Kind::New { ty, fields, base } => {
                let all = self.all(fields);
                let names = fields.iter().map(|&field| match tree.kind(field).name() {
                    Some(name) => self.field(name),
                    None => Part::Any,
                });
                let parts = names.zip(all).collect();
                let base = base.map(|base| self.something(base));
                self.make(node, Shape::Type(*ty), parts, base)
            }
            Kind::Repeat { item, count } => {
                let item = self.something(*item);
                // It only says how many there are.
                self.value(*count);
                self.make(node, Shape::List, Box::new([(Part::Any, item)]), None)
            }
            kind => {
                let items = match kind {
                    Kind::List { items } => &items[..],
                    _ => &[],
                };
                let all = self.all(items);
                let is_tuple = self.text_of(node).starts_with('(');
                let parts = (0..).zip(all).map(|(number, item)| match is_tuple {
                    true => (Part::Number(number), item),
                    false => (Part::Any, item),
                });
                let what = if is_tuple { Shape::Tuple } else { Shape::List };
                self.make(node, what, parts.collect(), None)
            }
        }
    }

    /// The variables that a closure uses from outside.
    fn uses(&mut self, closure: NodeId) -> Box<[Var]> {
        let all = self.file.names.used_from_outside(self.tree, closure);
        let all: Vec<Var> = all.iter().map(|&one| self.named(one)).collect();
        // Two versions of a variable are the same one.
        let mut seen = HashSet::new();
        all.into_iter().filter(|&var| seen.insert(var)).collect()
    }

    fn block(
        &mut self,
        node: NodeId,
        label: Option<Span>,
        body: &[NodeId],
        value: Option<NodeId>,
    ) -> Option<Var> {
        let all: Vec<NodeId> = body.iter().copied().chain(value).collect();
        let after = label.map(|label| {
            let after = self.out.block();
            self.frames.push(Frame {
                label: Some(self.text(label)),
                leave: after,
                again: None,
                result: Some(self.out.var()),
            });
            after
        });
        let one_of_the_last = self.one_of_the_last(node, body, value);
        let mut values = self.one_after_another(&all, Self::value);
        let last = values.pop().flatten().filter(|_| value.is_some());
        let mut given = one_of_the_last.or(last);
        if let Some(after) = after {
            let result = self.frames.pop().and_then(|frame| frame.result);
            let end = self.branch_end(node, given);
            given = self.meet(node, after, result, vec![end]);
        }
        self.done(node);
        given
    }

    /// Code that means something only in Rust, such as `unsafe { .. }`, and what the parser does not
    /// know.
    fn other(&mut self, node: NodeId, name: &str, children: &[NodeId]) -> Option<Var> {
        if let ("yield_expression", args) = (name, children) {
            let args = self.all(args);
            return Some(self.call(node, Callee::BuiltIn(BuiltIn::Yield), args));
        }
        match *children {
            // Only whoever uses a macro knows what its `$x` is.
            _ if name == "metavariable" => Some(self.constant(node, Const::Name(node))),
            _ if name == "range" => {
                let all = self.all(children);
                // In `..b`, the only one is the end.
                let is_end = all.len() == 1 && self.text_of(node).starts_with("..");
                let numbers = u32::from(is_end)..;
                let parts = numbers.zip(all);
                let parts = parts.map(|(number, end)| (Part::Number(number), end));
                Some(self.make(node, Shape::Range, parts.collect(), None))
            }
            [] => {
                self.done(node);
                None
            }
            [only] => {
                let value = self.value(only);
                self.done(node);
                value
            }
            // `1..=9` in a pattern, and `use a::{b, c}`.
            _ if matches!(name, "range_pattern" | "use_declaration") => {
                self.all(children);
                self.done(node);
                None
            }
            _ => {
                let uses = self.all(children);
                Some(self.gives(node, |to| StepKind::Unknown { to, uses }))
            }
        }
    }
}
