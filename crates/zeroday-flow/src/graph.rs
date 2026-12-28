//! A function as simple steps, with arrows for where it can go next.

use zeroday_ast::NodeId;

/// A variable, or a value that has no name in the code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Var(pub(crate) u32);

/// The number of a step in its graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StepId(pub(crate) u32);

/// Something a step reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    /// Written in the code, or only a yes or no. Says which one if it is `true`
    /// or `false`.
    Fixed(Option<bool>),
    /// Held by a variable. The code is what reads it, such as `user.name` for
    /// the variable `user`.
    In(Var, NodeId),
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
    /// `a += b` or `a.name = b`. The old value is still a part of it.
    Add(Var, Value),
    /// Runs a function, method or macro.
    Call(Call),
}

/// A call. The receiver of a method counts as its first argument.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    /// Gets the result.
    pub to: Var,
    /// What goes in. For a closure, this is what it gives back.
    pub args: Vec<Value>,
    /// Which arguments are closures, by number.
    pub closures: Vec<usize>,
    /// The variables it can change, each with the number of the argument.
    pub changes: Vec<(usize, Var)>,
}

/// What has to be true to follow an arrow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Test {
    /// What is tested, such as the `ok` in `if ok`.
    pub value: Value,
    /// Whether this is the way for `true`, `Ok` or `Some`.
    pub yes: bool,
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
    /// Where it is created. For a value without a name, the code that gives it.
    pub node: NodeId,
    /// Whether it has a name in the code.
    pub is_named: bool,
    /// The call that gives this value, if it has no name.
    pub call: Option<StepId>,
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
    pub(crate) steps: Vec<Step>,
    pub(crate) vars: Vec<Variable>,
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

    /// How many variables there are.
    pub fn var_count(&self) -> usize {
        self.vars.len()
    }

    /// Every step, in the order they were made.
    pub fn steps(&self) -> impl Iterator<Item = (StepId, &Step)> {
        (0..).map(StepId).zip(&self.steps)
    }
}
