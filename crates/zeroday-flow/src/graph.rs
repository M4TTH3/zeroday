//! A function as simple steps, with arrows for where it can go next.

use std::collections::{HashMap, HashSet};

use zeroday_ast::{Kind, NodeId};

use crate::fields::Path;

/// A variable, or a value that has no name in the code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Var(pub(crate) u32);

/// The number of a step in its graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StepId(pub(crate) u32);

/// Something a step reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    /// Nothing to follow, such as a text in the code or the result of `a == b`.
    /// Has the value if it is `true` or `false` for sure.
    Fixed(Option<bool>),
    /// Held by a variable, or a part of it. The code is what reads it, such as
    /// `user.name` for the variable `user`.
    In(Var, NodeId, Path),
}

impl Value {
    /// The same value, read by other code.
    pub fn read_at(self, node: NodeId) -> Value {
        match self {
            Value::In(var, _, path) => Value::In(var, node, path),
            fixed => fixed,
        }
    }

    /// A part of the value.
    pub fn part(self, part: Path) -> Value {
        match self {
            Value::In(var, node, path) => Value::In(var, node, path.then(part)),
            fixed => fixed,
        }
    }
}

/// One thing a function does.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    /// The code it comes from.
    pub node: NodeId,
    /// What it does.
    pub action: Action,
}

/// What a step does.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// The function gets this input. The number is its place in the list.
    Input(Var, usize),
    /// Replaces a variable with a new value that is made of others. For
    /// `a = b` that is one, and for a list or a struct it can be several.
    Set(Var, Vec<Value>),
    /// The same for a struct or tuple, where we know which part is which.
    Make(Var, Vec<(Path, Value)>),
    /// `a += b` or `a.name = b`. The old value is still a part of it.
    Add(Var, Path, Value),
    /// Runs a function, method or macro.
    Call(Call),
    /// Gets what a function gives to a closure by itself. In
    /// `each_line(|line| run(line))`, the lines come out of `each_line`.
    Given(Var, Handed),
}

/// Something that a function gives to one of its arguments.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Handed {
    /// The call of the function, such as `each_line(..)`.
    pub call: NodeId,
    /// Which argument of the call is run, by number.
    pub argument: usize,
    /// Which input of that argument gets it, by number. `None` is any of them.
    pub input: Option<usize>,
}

impl Action {
    /// Calls `visit` with every variable that it reads or changes.
    fn each_var(&self, visit: &mut impl FnMut(Var)) {
        match self {
            Action::Input(var, _)
            | Action::Given(var, _)
            | Action::Set(var, _)
            | Action::Make(var, _)
            | Action::Add(var, ..) => visit(*var),
            Action::Call(call) => {
                let changed = call.changes.iter().chain(&call.shared);
                changed.for_each(|change| visit(change.var));
                visit(call.to);
            }
        }
        for value in self.values() {
            if let Value::In(var, ..) = value {
                visit(var);
            }
        }
    }

    /// What it reads.
    pub fn values(&self) -> Vec<Value> {
        match self {
            Action::Input(..) | Action::Given(..) => Vec::new(),
            Action::Set(_, from) => from.clone(),
            Action::Make(_, parts) => parts.iter().map(|&(_, value)| value).collect(),
            Action::Add(_, _, from) => vec![*from],
            Action::Call(call) => call.args.clone(),
        }
    }
}

/// Something that a call can change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Change {
    /// The number of the argument that leads to it.
    pub argument: usize,
    /// The variable.
    pub var: Var,
    /// The part of it.
    pub part: Path,
}

/// A call. The receiver of a method counts as its first argument.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub about: About,
    /// Gets the result.
    pub to: Var,
    /// What goes in. For a closure, this is what it gives back. For `run(x)` where
    /// `run` is a variable, the last one is `run` itself.
    pub args: Vec<Value>,
    /// Which arguments are closures, by number.
    pub closures: Vec<usize>,
    /// Whether one of them can also be something that we cannot read.
    pub is_unclear: bool,
    /// The variables it can change.
    pub changes: Vec<Change>,
    /// The same for those that it can only change with something like a `Mutex`
    /// in them, as in `store.add(name)`.
    pub shared: Vec<Change>,
    /// For `run(x)` after `let run = sqlx::query`, the `sqlx::query`. Each comes
    /// with the number of the argument that it is.
    pub functions: Vec<(usize, NodeId)>,
}

/// Why there is a [`Call`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum About {
    /// The code runs something.
    Run,
    /// A rule asks for the value of the code, which is then the only argument.
    Value,
    /// The same, for code that is a source and a sink. This is the source, and comes first.
    Source,
}

/// What has to be true to follow an arrow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Test {
    /// What is tested, such as the `ok` in `if ok`.
    pub value: Value,
    /// Whether this is the way for `true`, `Ok` or `Some`, or for the opposite. `None`
    /// if we do not know.
    pub yes: Option<bool>,
    /// Whether it is one of a few values that are written in the code on this way, as
    /// in `sort == "name"`.
    pub is_fixed: bool,
    /// The constant or pattern that it is the same as.
    pub fits: Option<NodeId>,
}

impl Test {
    pub fn is(value: Value, yes: bool) -> Self {
        Self {
            value,
            yes: Some(yes),
            is_fixed: false,
            fits: None,
        }
    }
}

/// Where a function can go after a block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arrow {
    /// The number of the next block.
    pub to: usize,
    /// `None` if we do not know what decides.
    pub test: Option<Test>,
}

/// Steps that always run one after another.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Block {
    /// The steps.
    pub steps: Vec<StepId>,
    /// Where it can go next. Empty at the end.
    pub next: Vec<Arrow>,
}

/// What we know about a variable.
#[derive(Clone, Debug)]
pub struct Variable {
    /// Whether it has a name in the code.
    pub is_named: bool,
    /// The call that gives this value, if it has no name.
    pub call: Option<StepId>,
    /// Whether it is an input, and the caller can see what is written to it. That
    /// is so for `list: &mut Vec<u8>`, and for a `&Store` with a `Mutex` in it.
    pub is_seen_by_caller: bool,
    /// Whether it is an input such as `mut name: &str`. The function can give it another
    /// value, and its caller still has the old one.
    pub is_own_copy: bool,
}

/// One function.
///
/// Closures and `async` blocks are part of it. A `return` or `?` in one only
/// leaves that one.
#[derive(Clone, Debug)]
pub struct Graph {
    /// The first one is where the function starts. Blocks that never run are
    /// left out.
    pub blocks: Vec<Block>,
    /// Holds what the function gives back.
    pub result: Var,
    /// The block that every way out leads to. `None` if it never ends.
    pub end: Option<usize>,
    /// Whether something was left out, because there was too much.
    pub is_cut: bool,
    /// The calls that give something with the same fields as what goes in, as in
    /// `pair.clone()`.
    pub keeps_fields: HashSet<NodeId>,
    /// The steps that give a closure its input, if a call runs it. They say that it gets any
    /// other argument of the call, which is only right if we cannot read what is called.
    pub inputs_of_closures: HashMap<StepId, Handed>,
    /// The blocks that start when the function has decided what to give. The second one is
    /// whether that is a yes, so `true`, `Ok` or `Some`.
    pub answers: Vec<(usize, bool)>,
    pub(crate) steps: Vec<Step>,
    pub(crate) vars: Vec<Variable>,
}

/// Whether code runs something.
pub fn runs(code: &Kind) -> bool {
    matches!(
        code,
        Kind::Call { .. } | Kind::MethodCall { .. } | Kind::Macro { .. }
    )
}

impl Step {
    /// Whether it runs something, and is not only there because of a rule.
    pub fn runs(&self) -> bool {
        matches!(&self.action, Action::Call(call) if call.about == About::Run)
    }
}

impl Graph {
    /// A step by its number.
    pub fn step(&self, id: StepId) -> &Step {
        &self.steps[id.0 as usize]
    }

    /// A variable by its number.
    pub fn var(&self, var: Var) -> &Variable {
        &self.vars[var.0 as usize]
    }

    /// Values without a name that are only used in one block, by its number. Not
    /// the result, because callers look at that.
    pub fn short_lived(&self) -> HashMap<usize, Vec<Var>> {
        // The first block that uses a value, and whether that is the only one.
        let mut homes: HashMap<Var, (usize, bool)> = HashMap::new();
        for (number, block) in self.blocks.iter().enumerate() {
            let mut using = |var: Var| {
                let home = homes.entry(var).or_insert((number, true));
                home.1 &= home.0 == number;
            };
            for &step in &block.steps {
                self.step(step).action.each_var(&mut using);
            }
        }
        let mut found: HashMap<usize, Vec<Var>> = HashMap::new();
        for (var, (block, is_only)) in homes {
            if is_only && !self.var(var).is_named && var != self.result {
                found.entry(block).or_default().push(var);
            }
        }
        found
    }

    /// Every step, in the order they were made.
    pub fn steps(&self) -> impl Iterator<Item = (StepId, &Step)> {
        (0..).map(StepId).zip(&self.steps)
    }
}
