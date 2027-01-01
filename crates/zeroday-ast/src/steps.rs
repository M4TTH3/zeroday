//! Core steps, the small form of code that every language is turned into.
//!
//! A [`Body`] is one function, cut into simple steps. Everything that asks what runs when, or
//! where data goes, can work with these and never has to know a language.
//!
//! There are 15 kinds of steps, 12 in [`StepKind`] and three in [`EndKind`] that say what comes
//! after a block. `x?`, `match` and `for` are written with these.
//!
//! ```text
//! fn load(id: u32) -> Result<User, Error> {     b0: id = input 0
//!     let row = find(id)?;                          r = call find(id)
//!     Ok(User::from(row))                           branch r is ok: b1, else b2
//! }                                             b1: row = copy r.ok
//!                                                   ..
//! ```

mod builder;
mod check;
mod text;

pub use builder::BodyBuilder;

use crate::{ExitKind, LeavingMacros, NodeId, Place, Project, Span, VariableId};

/// The part of a language that knows how its code is turned into core steps.
///
/// Whoever reads a file gives it to the [`Tree`](crate::Tree), so a project can have several.
pub trait Language: std::fmt::Debug + Send + Sync {
    /// The steps of a function, a closure or an `async` block. `None` if the code is something
    /// else.
    fn body(&self, project: &Project, root: Place) -> Option<Body>;

    /// What a rule of a macro turns into. `macros` are the other macros that we already know. The
    /// body ends at the macro itself if the code after a use of it can run.
    fn rule(&self, project: &Project, macros: &LeavingMacros, rule: &MacroRule) -> Body;
}

/// A rule of a `macro_rules`, as in `($x:expr) => { return $x }`.
#[derive(Clone, Copy, Debug)]
pub struct MacroRule<'a> {
    /// The macro.
    pub of: Place,
    /// What it turns into.
    pub code: &'a [NodeId],
    /// The parts of it that do not have to be there, as in `$( return $x; )?`. They are in order,
    /// and none is in another one.
    pub optional: &'a [Span],
}

/// One function as core steps.
#[derive(Debug)]
pub struct Body {
    /// The function, closure or `async` block.
    pub root: NodeId,
    /// It starts with the first one. A block comes after those that lead to it, and only a loop
    /// leads back. Code that never runs is in here too.
    pub blocks: Vec<Block>,
    /// Which variable of the code each [`Var`] is. `None` for a value without a name.
    pub names: Vec<Option<VariableId>>,
    /// Sorted by code.
    values: Vec<(NodeId, Var)>,
}

/// Steps that run one after another.
#[derive(Debug, PartialEq)]
pub struct Block {
    /// What it does.
    pub steps: Vec<Step>,
    /// What comes after it.
    pub end: End,
    /// Set if not everybody sees it. For the others, no way leads here.
    pub only: Option<Difference>,
}

/// The number of a block in its [`Body`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BlockId(u32);

/// A variable in a [`Body`]. That is one of the code, or a value in between such as the `a + b` in
/// `f(a + b)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Var(u32);

/// One thing that happens.
#[derive(Debug, PartialEq)]
pub struct Step {
    /// The code that it comes from.
    pub node: NodeId,
    /// Whether this is what somebody wrote there. The code is done after this step. The others are
    /// only needed on the way, such as the `return` that is hidden in `x?`.
    pub is_written: bool,
    /// What it does.
    pub kind: StepKind,
}

/// What a step does.
#[derive(Debug, PartialEq)]
#[non_exhaustive]
pub enum StepKind {
    /// The function gets an input.
    Input {
        /// Where it is then.
        to: Var,
        /// Which one it is, counted from 0. After a `#[cfg(unix)] a: A`, it can have one of two
        /// numbers, and this is the smaller one.
        first: u32,
        /// The larger one. Mostly the same.
        last: u32,
    },
    /// A value that is written in the code.
    Const {
        /// Where it is then.
        to: Var,
        /// What it is.
        value: Const,
    },
    /// Reads a variable, or a part of one.
    Copy {
        /// Where it is then.
        to: Var,
        /// What it reads.
        from: Spot,
    },
    /// Makes a way to something, such as `&mut user.name`. What is done with the way is done with
    /// what it leads to. A way to another way leads to the same.
    Ref {
        /// The way.
        to: Var,
        /// What it leads to.
        of: Spot,
        /// Whether somebody asked for a way to write, as with `&mut`.
        is_mutable: bool,
    },
    /// An operator, such as `a + b`.
    Op {
        /// The result.
        to: Var,
        /// Which one it is.
        sign: Sign,
        /// What it works on.
        args: Box<[Var]>,
    },
    /// Builds a value out of parts.
    Make {
        /// The new value.
        to: Var,
        /// What it is.
        what: Shape,
        /// Where each part comes from.
        parts: Box<[(Part, Var)]>,
        /// Another one that has the rest, as in `User { name, ..old }`.
        base: Option<Var>,
    },
    /// Puts a new value into a part. The old one is gone.
    Replace {
        /// The part.
        at: Spot,
        /// The new value.
        from: Var,
    },
    /// Puts something into a value that keeps what it had, as `text += name` does.
    Add {
        /// Where it goes.
        at: Spot,
        /// The operator, if there is one.
        sign: Option<Sign>,
        /// What goes in.
        from: Var,
    },
    /// Runs a function, a method or a macro.
    Call {
        /// The result.
        to: Var,
        /// What runs.
        callee: Callee,
        /// What it gets. For a method, the value before the dot is the first one.
        args: Box<[Var]>,
    },
    /// A closure or an `async` block. Its code is a body of its own.
    Function {
        /// The closure as a value.
        to: Var,
        /// The variables that it uses from outside.
        uses: Box<[Var]>,
    },
    /// Code that we cannot read. Everything in it counts as used.
    Unknown {
        /// The result.
        to: Var,
        /// What is in it.
        uses: Box<[Var]>,
    },
    /// Nothing happens. Somebody can ask what ran before this.
    Mark(Mark),
}

/// What a [`StepKind::Mark`] says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// The code is done here, as for a block after its last line.
    Done,
    /// A way only gets here if the code has this answer.
    Answer {
        /// Whether it is true, fits or went well.
        is: bool,
        /// Whether this is only about an `x?` without an error. Nobody asked what it gave.
        only_no_error: bool,
    },
    /// This code gives the result of the function. After it, only blocks are closed.
    Last(ExitKind),
}

/// A variable, or a part of it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Spot {
    /// The variable.
    pub var: Var,
    /// The way to the part, from the outside in. Empty for all of it.
    pub parts: Box<[Part]>,
}

/// A part of a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Part {
    /// The one with this name.
    Field(Span),
    /// The first one is 0, as in `pair.0` and `Circle(size)`.
    Number(u32),
    /// The same, but counted from the end. The last one is 0, as for the `b` in `(a, .., b)`.
    Last(u32),
    /// The value as something with this name, such as the `Circle` in `Circle(size)`. That is a case
    /// of an enum or a type.
    Case(NodeId),
    /// What something like a `Result` or an `Option` gives if it went well.
    Ok,
    /// The error of something like a `Result`.
    Error,
    /// The item of a list or a map at this place.
    At(Var),
    /// One of them, but nobody knows which.
    Any,
}

/// A value that is written in the code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Const {
    /// `true` or `false`.
    Bool(bool),
    /// The text, the number, or the name of a constant or function that the code says.
    Written,
    /// The value of code that gives nothing, such as a `while`.
    Nothing,
}

/// An operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Sign {
    /// The one that is written there.
    Written(Span),
    /// The `a == b` in `assert_eq!(a, b)`.
    Equal,
    /// The `a != b` in `assert_ne!(a, b)`.
    NotEqual,
    /// `a as u8`.
    As,
}

/// What a [`StepKind::Make`] builds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Shape {
    /// `[a, b]`.
    List,
    /// `(a, b)`.
    Tuple,
    /// `a..b`.
    Range,
    /// A type with this name.
    Type(NodeId),
    /// Something like a `Result`, which has an [`Part::Ok`] or an [`Part::Error`].
    Result,
}

/// What a [`StepKind::Call`] runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Callee {
    /// What the code says. [`Calls`](crate::Calls) knows more about it.
    Written,
    /// The function in this variable.
    Value(Var),
    /// Something that every language has in its own way.
    BuiltIn(BuiltIn),
}

/// A function that we made up, because the code does it without a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum BuiltIn {
    /// Waits for something, as `.await` does.
    Await,
    /// Gives the next item of a loop.
    Next,
    /// Turns an error into the one that the function gives, as `x?` does.
    Into,
    /// Hands out a value and goes on later, as `yield` does.
    Yield,
}

/// The end of a block.
#[derive(Debug, PartialEq)]
pub struct End {
    /// The code that it comes from.
    pub node: NodeId,
    /// What comes next.
    pub kind: EndKind,
}

/// What comes after a block.
#[derive(Clone, Debug, PartialEq)]
pub enum EndKind {
    /// Goes on in this block.
    Goto(BlockId),
    /// Goes on in one of several.
    Branch {
        /// What decides it. It goes to the first one if this is true, and to the second one if
        /// not. Without a test, nobody knows, and there can be more than two.
        test: Option<Test>,
        /// Where it can go.
        ways: Vec<BlockId>,
    },
    /// Leaves the function.
    Leave {
        /// How. `None` if each [`Mark::Last`] before it said so already.
        how: Option<ExitKind>,
        /// What it gives back.
        value: Option<Var>,
    },
    /// Nobody gets here, because the code before it always leaves in a way that we do not see.
    Never,
}

/// What a branch asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Test {
    /// About this value.
    pub on: Var,
    /// What it has to be.
    pub is: Is,
}

/// What a value has to be for a [`Test`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Is {
    /// True.
    True,
    /// No error, as for `x?`, or there is one, as for the next item of a loop.
    Ok,
    /// Something that this pattern fits.
    Like(NodeId),
}

/// Who reads the steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reader {
    /// The questions about what runs when, see [`Order`](crate::Order).
    Order,
    /// Everything that follows data.
    Data,
}

/// A place where the two readers of core steps do not agree yet.
///
/// Before there were core steps, each of them had its own way to read code. We keep what each one
/// did, so that a scan finds the same as before. To end one of these, take it out here and where
/// it is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Difference {
    /// `ready!(x)` ends the function if there is no answer yet.
    Ready,
    /// `assert_eq!(a, b)` ends the function if they are not the same.
    AssertEqual,
    /// `debug!(..)` and `debug_assert!(..)` may not run what is in them.
    MaybeSkipped,
}

impl Difference {
    /// Who sees the code that is about it.
    pub fn reader(self) -> Reader {
        match self {
            Difference::Ready | Difference::AssertEqual | Difference::MaybeSkipped => Reader::Order,
        }
    }
}

impl Body {
    /// No steps at all, for code that we do not know how to turn into steps.
    pub fn empty(root: NodeId) -> Self {
        BodyBuilder::new(root).finish()
    }

    /// The variable that has the value of some code. `None` if the code gives nothing, such as a
    /// `while`, or is not in this function.
    pub fn value_of(&self, code: NodeId) -> Option<Var> {
        let at = self.values.binary_search_by_key(&code, |&(node, _)| node);
        Some(self.values[at.ok()?].1)
    }

    /// Where the function goes on after a block, for one of the readers.
    pub fn next(&self, block: &Block, reader: Reader) -> impl Iterator<Item = BlockId> {
        let ways = block.end.kind.ways().iter().copied();
        ways.filter(move |&to| self.blocks[to.index()].is_for(reader))
    }

    /// Whether anybody gets to each of the blocks, for one of the readers.
    pub fn reached(&self, reader: Reader) -> Vec<bool> {
        let mut reached = vec![false; self.blocks.len()];
        reached[0] = true;
        // A block comes after those that lead to it. Only the end of a loop comes later, and that one
        // is only reached through the start.
        for (number, block) in self.blocks.iter().enumerate() {
            if reached[number] {
                self.next(block, reader)
                    .for_each(|to| reached[to.index()] = true);
            }
        }
        reached
    }

    /// How many steps there are, as a measure for how much memory it takes.
    pub fn size(&self) -> usize {
        let steps = self.blocks.iter().map(|block| block.steps.len() + 1);
        steps.sum()
    }
}

impl Block {
    /// Whether this reader sees it.
    pub fn is_for(&self, reader: Reader) -> bool {
        self.only.is_none_or(|why| why.reader() == reader)
    }
}

impl BlockId {
    /// Its place in the list of blocks.
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

impl Var {
    /// Its place in [`Body::names`].
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

impl From<Var> for Spot {
    fn from(var: Var) -> Self {
        Spot {
            var,
            parts: Box::default(),
        }
    }
}

impl Spot {
    /// A part of this one.
    pub fn part(&self, part: Part) -> Self {
        let parts = self.parts.iter().copied().chain([part]);
        Spot {
            var: self.var,
            parts: parts.collect(),
        }
    }

    /// Every variable that it reads.
    fn vars(&self) -> impl Iterator<Item = Var> {
        let places = self.parts.iter().filter_map(|part| match part {
            Part::At(place) => Some(*place),
            _ => None,
        });
        std::iter::once(self.var).chain(places)
    }
}

impl StepKind {
    /// The variable that it sets. A part of one does not count.
    pub fn sets(&self) -> Option<Var> {
        match *self {
            StepKind::Input { to, .. }
            | StepKind::Const { to, .. }
            | StepKind::Copy { to, .. }
            | StepKind::Ref { to, .. }
            | StepKind::Op { to, .. }
            | StepKind::Make { to, .. }
            | StepKind::Call { to, .. }
            | StepKind::Function { to, .. }
            | StepKind::Unknown { to, .. } => Some(to),
            StepKind::Replace { .. } | StepKind::Add { .. } | StepKind::Mark(_) => None,
        }
    }

    /// Calls `visit` with every variable that it reads.
    pub fn each_read(&self, visit: &mut dyn FnMut(Var)) {
        match self {
            StepKind::Input { .. } | StepKind::Const { .. } | StepKind::Mark(_) => {}
            StepKind::Copy { from: spot, .. } | StepKind::Ref { of: spot, .. } => {
                spot.vars().for_each(visit);
            }
            StepKind::Replace { at, from } | StepKind::Add { at, from, .. } => {
                at.vars().chain([*from]).for_each(visit);
            }
            StepKind::Make { parts, base, .. } => {
                let parts = parts.iter().map(|&(_, from)| from);
                parts.chain(*base).for_each(visit);
            }
            StepKind::Call { callee, args, .. } => {
                let function = match callee {
                    Callee::Value(function) => Some(*function),
                    _ => None,
                };
                function.iter().chain(args).copied().for_each(visit);
            }
            StepKind::Op { args: all, .. }
            | StepKind::Function { uses: all, .. }
            | StepKind::Unknown { uses: all, .. } => all.iter().copied().for_each(visit),
        }
    }
}

impl EndKind {
    /// Every block that can come next.
    pub fn ways(&self) -> &[BlockId] {
        match self {
            EndKind::Goto(to) => std::slice::from_ref(to),
            EndKind::Branch { ways, .. } => ways,
            EndKind::Leave { .. } | EndKind::Never => &[],
        }
    }

    /// The variable that it reads.
    pub fn reads(&self) -> Option<Var> {
        match self {
            EndKind::Branch { test, .. } => test.map(|test| test.on),
            EndKind::Leave { value, .. } => *value,
            EndKind::Goto(_) | EndKind::Never => None,
        }
    }
}
