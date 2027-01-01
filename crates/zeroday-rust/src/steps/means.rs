//! Macros that stand for plain code, because a library file says so.
//!
//! Every step has the macro in the user's code as its place, because nobody can see the code that it
//! stands for. Only the inputs have their own.

use zeroday_ast::steps::{
    BlockId, Const, EndKind, Is, Part, Shape, Sign, Spot, StepKind, Test, Var,
};
use zeroday_ast::{
    ExitKind, Fits, MacroMeaning, NodeId, PlainCode, PlainPattern, PlainQuestion, Tree,
};

use super::choices::BranchEnd;
use super::{Cutter, Rust};

/// One use of such a macro.
pub(super) struct Use<'m> {
    node: NodeId,
    meaning: &'m MacroMeaning,
    /// What it stands for.
    code: &'m PlainCode,
    /// The code for each input. For the last one, it can be several or nothing.
    inputs: Vec<Vec<NodeId>>,
    known: Known<'m>,
}

/// The values that are there on every way to the current block.
#[derive(Clone, Default)]
struct Known<'m> {
    /// An input runs once, where the code first names it. `None` for a question such as `a && b`,
    /// which only has an answer.
    inputs: Vec<(usize, Option<Var>)>,
    names: Vec<(&'m str, Var)>,
}

/// The function ended, so there is no block to go on in.
struct Left;

/// The value of some code, if it has any.
type Value = Result<Option<Var>, Left>;

impl<'m> Use<'m> {
    /// `None` if the macro has other inputs here than the library file says.
    pub(super) fn of(
        tree: &Tree,
        node: NodeId,
        args: &[NodeId],
        meaning: &'m MacroMeaning,
    ) -> Option<Self> {
        // `zeroday` already told the user about code that nobody can read.
        let code = meaning.code(&Rust).ok()?;
        let all = written(tree, args);
        let inputs = meaning.split(all.len())?.into_iter();
        Some(Use {
            node,
            meaning,
            code,
            inputs: inputs.map(|numbers| all[numbers].concat()).collect(),
            known: Known::default(),
        })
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

impl Cutter<'_> {
    /// The steps of a macro that stands for some code. Gives its value.
    pub(super) fn meaning(&mut self, mut used: Use) -> Option<Var> {
        for number in used.meaning.without_a_name() {
            self.macro_inputs(&used.inputs[number]);
        }
        let code = used.code;
        let Ok(value) = self.plain(&mut used, code) else {
            self.start_dead_code();
            return None;
        };
        self.done(used.node);
        value
    }

    fn plain<'m>(&mut self, used: &mut Use<'m>, code: &'m PlainCode) -> Value {
        let node = used.node;
        Ok(match code {
            PlainCode::Input(number) => Some(self.plain_input(used, *number)),
            PlainCode::Name(name) => {
                let mut names = used.known.names.iter().rev();
                names.find(|(known, _)| known == name).map(|(_, var)| *var)
            }
            PlainCode::Plain => None,
            PlainCode::Missing => {
                let value = Const::Missing;
                Some(self.made(node, |to| StepKind::Const { to, value }))
            }
            PlainCode::Make(part, inside) => {
                let parts = Box::new([(*part, self.plain_something(used, inside)?)]);
                let (what, base) = (Shape::Result, None);
                Some(self.made(node, |to| StepKind::Make {
                    to,
                    what,
                    parts,
                    base,
                }))
            }
            PlainCode::Block { body, value } => {
                for line in body {
                    self.plain(used, line)?;
                }
                match value {
                    Some(value) => self.plain(used, value)?,
                    None => None,
                }
            }
            PlainCode::If {
                question,
                then,
                otherwise,
            } => return self.plain_if(used, question, [Some(then), otherwise.as_deref()]),
            PlainCode::Match { on, arms } => {
                let on = self.plain_something(used, on)?;
                return self.plain_match(used, on, arms);
            }
            PlainCode::Return(value) => {
                let how = match value.as_deref() {
                    Some(PlainCode::Make(Part::Error, _)) => ExitKind::Error,
                    Some(PlainCode::Input(number))
                        if let [only] = used.inputs[*number][..]
                            && self.is_error(only) =>
                    {
                        ExitKind::Error
                    }
                    _ => ExitKind::Return,
                };
                let value = match value {
                    Some(value) => self.plain(used, value)?,
                    None => None,
                };
                return self.plain_exit(used, how, value);
            }
            PlainCode::Panic(inputs) => {
                for input in inputs {
                    match input {
                        // Nobody gets the text that is made of them.
                        PlainCode::Input(number) => {
                            self.macro_inputs(&used.inputs[*number]);
                        }
                        _ => {
                            self.plain(used, input)?;
                        }
                    }
                }
                return self.plain_exit(used, ExitKind::Panic, None);
            }
        })
    }

    /// Ends the function. After this, all of the macro has run.
    fn plain_exit(&mut self, used: &Use, how: ExitKind, value: Option<Var>) -> Value {
        self.done(used.node);
        let how = Some(how);
        self.out.end(used.node, EndKind::Leave { how, value });
        Err(Left)
    }

    fn plain_something<'m>(
        &mut self,
        used: &mut Use<'m>,
        code: &'m PlainCode,
    ) -> Result<Var, Left> {
        let value = self.plain(used, code)?;
        Ok(value.unwrap_or_else(|| self.no_data(used)))
    }

    fn no_data(&mut self, used: &Use) -> Var {
        let value = Const::Nothing;
        self.made(used.node, |to| StepKind::Const { to, value })
    }

    fn plain_input(&mut self, used: &mut Use, number: usize) -> Var {
        if let Some(value) = used.known.input(number) {
            return value.unwrap_or_else(|| self.no_data(used));
        }
        let uses = self.macro_inputs(&used.inputs[number]);
        let value = match uses[..] {
            [only] if !used.meaning.is_rest(number) => only,
            // Something is made of them, and nobody knows what.
            _ => self.made(used.node, |to| StepKind::Unknown { to, uses }),
        };
        used.known.inputs.push((number, Some(value)));
        value
    }

    // Branches

    /// `branches` are what runs for a yes, and for a no.
    fn plain_if<'m>(
        &mut self,
        used: &mut Use<'m>,
        question: &'m PlainQuestion,
        mut branches: [Option<&'m PlainCode>; 2],
    ) -> Value {
        let mut question = question;
        while let PlainQuestion::Not(inside) = question {
            question = inside;
            branches.reverse();
        }
        let no = self.out.block();
        self.plain_test(used, question, no)?;
        let is_compared = matches!(
            question,
            PlainQuestion::Equal(_) | PlainQuestion::NotEqual(_)
        );
        // So somebody can ask whether an `assert_eq!(a, b)` was true.
        let yes = match is_compared && used.code.comparisons() == 1 {
            true => self.answers(used.node, false, no),
            false => {
                let yes = self.out.current();
                self.out.start(no);
                yes
            }
        };
        let mut ends = Vec::new();
        for (block, code) in [yes, no].into_iter().zip(branches) {
            self.out.resume(block);
            self.plain_branch(used, code, &mut ends);
        }
        self.plain_meet(used, ends)
    }

    /// Goes on if the answer is yes, and to `no` if not.
    fn plain_test<'m>(
        &mut self,
        used: &mut Use<'m>,
        question: &'m PlainQuestion,
        no: BlockId,
    ) -> Result<(), Left> {
        let node = used.node;
        let (sign, sides) = match question {
            PlainQuestion::Equal(sides) => (Sign::Equal, sides),
            PlainQuestion::NotEqual(sides) => (Sign::NotEqual, sides),
            PlainQuestion::Input(number) => {
                let number = *number;
                match (used.known.input(number), &used.inputs[number][..]) {
                    (None, &[only]) => {
                        let value = self.test(only, no);
                        used.known.inputs.push((number, value));
                    }
                    _ => {
                        let on = self.plain_input(used, number);
                        self.plain_split(node, on, no);
                    }
                }
                return Ok(());
            }
            // `plain_if` takes each `!` away.
            PlainQuestion::Build | PlainQuestion::Not(_) => {
                let yes = self.out.block();
                self.out.any_of(node, vec![no, yes]);
                self.out.start(yes);
                return Ok(());
            }
        };
        let [left, right] = &**sides;
        let left = self.plain_something(used, left)?;
        let args = Box::new([left, self.plain_something(used, right)?]);
        let on = self.made(node, |to| StepKind::Op { to, sign, args });
        self.plain_split(node, on, no);
        Ok(())
    }

    fn plain_split(&mut self, node: NodeId, on: Var, no: BlockId) {
        let yes = self.out.block();
        self.split_to(node, Test { on, is: Is::True }, yes, no);
    }

    fn plain_match<'m>(
        &mut self,
        used: &mut Use<'m>,
        on: Var,
        arms: &'m [(PlainPattern, PlainCode)],
    ) -> Value {
        let node = used.node;
        let mut ends = Vec::new();
        for (number, (pattern, code)) in arms.iter().enumerate() {
            let next = self.out.block();
            let is_last = number + 1 == arms.len() || pattern.fits == Fits::All;
            if !is_last {
                let fits = self.out.block();
                let is_good = matches!(pattern.fits, Fits::Part(Part::Ok | Part::Some));
                let test = (pattern.fits != Fits::Other).then_some(Test { on, is: Is::Ok });
                let ways = match is_good || test.is_none() {
                    true => vec![fits, next],
                    false => vec![next, fits],
                };
                self.out.end(node, EndKind::Branch { test, ways });
                self.out.start(fits);
            }
            let known = used.known.clone();
            if let Some(name) = &pattern.name {
                let part = match pattern.fits {
                    Fits::Part(part) => Some(part),
                    Fits::Other => Some(Part::Inside),
                    Fits::All | Fits::Missing => None,
                };
                let value = match part {
                    Some(part) => {
                        let from = Spot::from(on).part(part);
                        self.made(node, |to| StepKind::Copy { to, from })
                    }
                    None => on,
                };
                used.known.names.push((name, value));
            }
            self.plain_branch(used, Some(code), &mut ends);
            used.known = known;
            if is_last {
                break;
            }
            self.out.start(next);
        }
        self.plain_meet(used, ends)
    }

    /// The code of one branch, in the current block.
    fn plain_branch<'m>(
        &mut self,
        used: &mut Use<'m>,
        code: Option<&'m PlainCode>,
        ends: &mut Vec<BranchEnd>,
    ) {
        let known = used.known.clone();
        let value = match code {
            Some(code) => self.plain(used, code),
            None => Ok(None),
        };
        if let Ok(value) = value {
            ends.push(self.branch_end(used.node, value));
        }
        // The next one does not have what only this one has.
        used.known = known;
    }

    fn plain_meet(&mut self, used: &Use, ends: Vec<BranchEnd>) -> Value {
        if ends.is_empty() {
            return Err(Left);
        }
        let after = self.out.block();
        Ok(self.meet(used.node, after, None, ends))
    }
}

impl Known<'_> {
    fn input(&self, number: usize) -> Option<Option<Var>> {
        let mut inputs = self.inputs.iter();
        let known = inputs.find(|(known, _)| *known == number)?;
        Some(known.1)
    }
}
