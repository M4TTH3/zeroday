//! Core steps, the small form of code that every language is turned into.
//!
//! A [`Body`] is one function, cut into simple steps. Everything that asks what runs when, or
//! where data goes, can work with these and never has to know a language.
//!
//! There are 16 kinds of steps, 12 in [`StepKind`] and four in [`EndKind`] that say what comes
//! after a block. `x?`, `match` and `for` are written with these. Whoever reads them has to say what
//! each kind means, so none of these lists is `non_exhaustive`.
//!
//! This is a function with its steps, a bit shortened:
//!
//! ```text
//! fn load(id: u32) -> Result<User, Error> {     b0: id = input 0
//!     let row = find(id)?;                          r = call find(id)
//!     Ok(User::from(row))                           branch r is ok: b1, else b2
//! }                                             b1: row = copy r.ok
//!                                                   ..
//! ```
//!
//! `zeroday inner path/to/repo --at src/main.rs:12` shows the real ones of any function.
//!
//! Some words have only one meaning here:
//!
//! - A **way** goes from one block to another one.
//! - A **spot** is a variable or a part of one, such as `user.name`.
//! - A **reference** leads to a spot, as `&user.name` does.
//! - Code is **done** when all of it has run. For each piece of code, one step says so, with
//!   [`BodyBuilder::done_by`] or [`BodyBuilder::done`]. Other steps are only **made** in between,
//!   with [`BodyBuilder::made`].
//! - A **mark** changes nothing. It only says what is known here, for those who ask for it.
//! - A **point** is no part of a step. It is what [`Order`](crate::Order) makes of each step after
//!   which some code is done, and of each answer.

mod builder;
mod check;
mod text;

pub use builder::BodyBuilder;

use crate::{ExitKind, LeavingMacros, NodeId, Place, PlainCode, Project, Span, VariableId};

/// The part of a language that knows how its code is turned into core steps.
///
/// Whoever reads a file gives it to the [`Tree`](crate::Tree), so a project can have several.
///
/// # What a language has to give
///
/// Most of it is in the steps. But rules and the engine also ask the tree about single pieces of
/// code, so whoever reads a file has to keep to this:
///
/// - **Names.** A full name has `::` between its words, also for `java.util.List`.
/// - **Calls.** All that runs a function is a [`Call`](crate::Kind::Call), a [`MethodCall`](crate::Kind::MethodCall)
///   or a [`Macro`](crate::Kind::Macro), and so is `new User(name)`. A [`New`](crate::Kind::New) only sets fields.
/// - **Classes.** One is a [`TypeDef`](crate::Kind::TypeDef) with the fields and an [`Impl`](crate::Kind::Impl)
///   next to it with the methods.
/// - **Variables.** `mutable` of a [`Binding`](crate::Kind::Binding) says that it gets another value later.
///   If nobody has to write that in a language, its reader looks for it. Without it, a check in a
///   variable does not count, because the answer could be an old one.
/// - **The value of a new variable.** The step for it is about the `Binding`, and not about all of
///   `let a = b`.
/// - **Objects.** If two variables can have the same one, a [`StepKind::Ref`] that is mutable takes
///   it from one to the other. Numbers and texts that nobody can change need a [`StepKind::Copy`].
///
/// A test should call [`Body::mistakes`] for a lot of code, which finds most of what is wrong in the
/// steps.
pub trait Language: std::fmt::Debug + Send + Sync {
    /// The steps of a function, a closure or an `async` block, or of a piece of code such as a call
    /// that runs later. `None` if there is no code, as in an interface. `reader` is who asks, see
    /// [`Difference`].
    fn body(&self, project: &Project, root: Place, reader: Reader) -> Option<Body>;

    /// The steps of a condition on its own. It ends with [`ExitKind::End`] and a `true` or a `false`
    /// where the answer is known, and any other way out is one of the function around it. For
    /// somebody who asks an earlier question again, as in `let ok = a && b; if ok { .. }`. `None` if
    /// nobody can say that. Then a check in a variable mostly does not count.
    fn question(&self, project: &Project, code: Place, reader: Reader) -> Option<Body> {
        let (_, _, _) = (project, code, reader);
        None
    }

    /// What a rule of a macro turns into, for [`Reader::Order`]. `macros` are the other macros that
    /// we already know. The body ends with [`ExitKind::End`] if the code after a use of it can run.
    /// A language without such macros does not need this.
    fn rule(&self, project: &Project, macros: &LeavingMacros, rule: &MacroRule) -> Body {
        let (_, _) = (project, macros);
        let mut body = BodyBuilder::new(rule.of.node);
        let how = Some(ExitKind::End);
        body.end(rule.of.node, EndKind::Leave { how, value: None });
        body.finish()
    }

    /// Reads the code of a [`MacroMeaning`](crate::MacroMeaning). `inputs` are the names in it that
    /// have a `$`. An error says why this is no such code.
    fn plain_code(&self, text: &str, inputs: &[&str]) -> Result<PlainCode, String> {
        let (_, _) = (text, inputs);
        Err("this language has no macros".to_owned())
    }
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
    /// For each variable, the block and the step that made it. `None` if there are several.
    makers: Vec<Option<(u32, u32)>>,
    /// Where the one who made this forgot to say what comes next.
    unfinished: Vec<NodeId>,
}

/// Steps that run one after another.
#[derive(Debug, PartialEq)]
pub struct Block {
    /// What it does.
    pub steps: Vec<Step>,
    /// What comes after it.
    pub end: End,
}

/// The number of a block in its [`Body`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BlockId(u32);

/// A variable in a [`Body`]. That is one of the code, or a value in between such as the `a + b` in
/// `f(a + b)`. One without a name is set once, or once on each of the ways that meet after an `if`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Var(u32);

/// One thing that happens.
#[derive(Debug, PartialEq)]
pub struct Step {
    /// The code that it comes from.
    pub node: NodeId,
    /// Whether all of this code has run after this step. The others are only needed in between, such
    /// as the one that takes the error out for `x?`.
    pub is_done: bool,
    /// What it does.
    pub kind: StepKind,
}

/// What a step does. It can use any variable as it is, also one with a name. Rust code always gets
/// a [`StepKind::Copy`] first, because what is in a variable can change before the step runs.
#[derive(Debug, PartialEq)]
pub enum StepKind {
    /// The function gets an input.
    Input {
        /// Where it is then.
        to: Var,
        /// Which one it is, counted from 0. After some with a `#[cfg]`, its number is not the same in
        /// every build, and this is the smallest one.
        first: u32,
        /// The largest one. Mostly the same.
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
    /// Makes a reference to something, such as `&mut user.name`. What is done with the reference is
    /// done with what it leads to. A reference to another one leads to the same.
    Ref {
        /// The reference.
        to: Var,
        /// What it leads to.
        of: Spot,
        /// Whether somebody can change the spot with it, as with `&mut`. In a language like Java,
        /// that is so for every object.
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
    /// Runs a function, a method or a macro. If that has a name, [`Tree::call`](crate::Tree::call)
    /// has to find the same call for this code. Without that, no rule could ask for it.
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
    /// Code that we cannot read, or whose value nobody knows. Everything in it counts as used.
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
    /// This code gives the result of the function, and after it the function ends like this. With
    /// `match x { A => b(), C => c() }` at the end of a function, each of the two calls has one.
    Last(ExitKind),
    /// The loop around this has no end. The second way after it is only for code that runs at the
    /// same time as the loop.
    Endless,
}

/// A variable, or a part of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    /// The variable.
    pub var: Var,
    /// What to go into to get to the part, from the outside in. Empty for all of the variable.
    pub parts: Box<[Part]>,
}

/// A part of a value.
///
/// A name is the place where it is written. So two `user.name` are not equal, and whoever wants to
/// know if they are the same part has to compare the texts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    /// The one with this name.
    Field(Span),
    /// The first one is 0, as in `pair.0` and `Circle(size)`.
    Number(u32),
    /// The same, but counted from the end. The last one is 0, as for the `b` in `(a, .., b)`.
    Last(u32),
    /// The only one without a name, as the `user` in `Json(user)`.
    Inside,
    /// The value as something with this name, such as the `Circle` in `Circle(size)`. That is a case
    /// of an enum or a type.
    Case(NodeId),
    /// What something like a `Result` gives if it went well. After a `?`, that can also be an
    /// `Option`.
    Ok,
    /// What is in something that can be empty, such as an `Option`, or the item that a `for` got.
    Some,
    /// The error of something like a `Result`.
    Error,
    /// The item of a list or a map at this place.
    At(Var),
    /// Some items of a list as a list of their own, as in `list[1..]`.
    Slice,
    /// One of them, but nobody knows which.
    Any,
    /// What a reference leads to, as in `*user`.
    Behind,
}

/// A value that is written in the code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Const {
    /// `true` or `false`.
    Bool(bool),
    /// A text.
    Text,
    /// A number.
    Number,
    /// A single letter.
    Letter,
    /// Something with this name that is no variable, such as a constant, a function or the `$x` in a
    /// rule of a macro.
    Name(NodeId),
    /// The value that says that there is none, such as `None`.
    Missing,
    /// The value of code that gives nothing, such as a `while`.
    Nothing,
}

/// An operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
pub enum Shape {
    /// `[a, b]`.
    List,
    /// `(a, b)`.
    Tuple,
    /// `a..b`. The start is the part 0 and the end is the part 1, and each of them can be missing.
    Range,
    /// A type with this name.
    Type(NodeId),
    /// Something like a `Result`, which has an [`Part::Ok`] or an [`Part::Error`].
    Result,
}

/// What a [`StepKind::Call`] runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Callee {
    /// The function with this name, as in `f(x)` and `User::new(x)`. [`Calls`](crate::Calls) knows
    /// more about it, and about the next two.
    Function(NodeId),
    /// The method with this name, as in `x.f()`.
    Method(Span),
    /// The macro with this name.
    Macro(NodeId),
    /// The function in this variable.
    Value(Var),
    /// Something that every language has in its own way.
    BuiltIn(BuiltIn),
}

/// A function that we made up, because the code does it without a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    /// Nobody gets here. The code before it always leaves, as in the `else` of a `let`, or one arm of
    /// a `match` always fits, so this is after the last one.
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
pub enum Is {
    /// True.
    True,
    /// There is a value and no error, as after `x?`, or there is a next item, as in a `for`.
    Ok,
    /// Something that this pattern fits.
    Like(NodeId),
}

/// Who reads the steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Reader {
    /// The questions about what runs when, see [`Order`](crate::Order).
    Order,
    /// Everything that follows data.
    Data,
}

/// A place where the two readers of core steps do not get the same ones yet.
///
/// Before there were core steps, each of them had its own way to read code. We keep what each one
/// did, so that a scan finds the same as before. Each case says what one reader sees and the other
/// one does not. To end one of them, take it out here, where a language asks for it, and in our
/// library files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Difference {
    /// `ready!(x)` ends the function if there is no answer yet. For the other one, it always goes
    /// on.
    Ready,
    /// `assert_eq!(a, b)` ends the function if they are not the same. For the other one, it always
    /// goes on.
    AssertEqual,
    /// `debug!(..)` and `debug_assert!(..)` may not run what is in them. For the other one, they
    /// always do.
    MaybeSkipped,
    /// After `#[cfg(unix)] a(); #[cfg(not(unix))] b();`, exactly one of them runs. For the other
    /// one, each of them can be missing, and both can run.
    OneOfSeveral,
    /// A field, an input or an item of a list can have a `#[cfg]`, and be missing. For the other
    /// one, it is always there.
    MissingPart,
    /// One of the project's own macros can leave everything around it, and goes on too. The other
    /// one reads the macro, and knows how it can leave.
    AnyExit,
    /// A `match` goes from its value to any of its arms. For the other one, each arm is only tried
    /// after those before it.
    AnyArm,
    /// `select!` waits once, and may run no branch at all. For the other one, it waits again until
    /// one of them has run.
    OneRound,
    /// `check.then(|| a())` is an `if`. For the other one, it is a call like any other.
    ThenIsIf,
    /// The code in a `stream!` is a body of its own, as in an `async` block. For the other one, it
    /// runs right there.
    StreamIsLater,
    /// The code of a macro that is defined in a function may run right there, because nobody puts it
    /// where the macro is used. The other one never gets to it.
    MacroRunsHere,
    /// A `loop` without a `break` has a way out after a [`Mark::Endless`]. For the other one, nobody
    /// gets to the code after it.
    EndlessHasEnd,
}

impl Difference {
    /// Who sees this.
    pub fn reader(self) -> Reader {
        match self {
            Difference::Ready
            | Difference::AssertEqual
            | Difference::MaybeSkipped
            | Difference::OneOfSeveral
            | Difference::MissingPart => Reader::Order,
            Difference::AnyExit
            | Difference::AnyArm
            | Difference::OneRound
            | Difference::ThenIsIf
            | Difference::StreamIsLater
            | Difference::MacroRunsHere
            | Difference::EndlessHasEnd => Reader::Data,
        }
    }
}

impl Reader {
    /// Whether this reader is the one who sees it.
    pub fn sees(self, what: Difference) -> bool {
        what.reader() == self
    }
}

impl Body {
    /// No steps at all, for code that we do not know how to turn into steps.
    pub fn empty(root: NodeId) -> Self {
        let mut body = BodyBuilder::new(root);
        let end = EndKind::Leave {
            how: None,
            value: None,
        };
        body.end(root, end);
        body.finish()
    }

    /// The variables that have the value of some code. There are none if the code gives nothing, such
    /// as a `while`, or is not in this function. In `if a && b { .. }`, the `a && b` has none either,
    /// because only its answers count. There are several if the code has steps in more than one place,
    /// as a `finally` does.
    pub fn values_of(&self, code: NodeId) -> impl Iterator<Item = Var> {
        let start = self.values.partition_point(|&(node, _)| node < code);
        let all = self.values[start..].iter();
        all.take_while(move |(node, _)| *node == code)
            .map(|&(_, var)| var)
    }

    /// The step that made a value. `None` if it can be one of several.
    pub fn made_by(&self, var: Var) -> Option<&Step> {
        let (block, step) = self.makers[var.index()]?;
        Some(&self.blocks[block as usize].steps[step as usize])
    }

    /// Whether anybody gets to each of the blocks.
    pub fn reached(&self) -> Vec<bool> {
        let mut reached = vec![false; self.blocks.len()];
        reached[0] = true;
        // A block comes after those that lead to it. Only the end of a loop comes later, and that one
        // is only reached through the start.
        for (number, block) in self.blocks.iter().enumerate() {
            if reached[number] {
                let ways = block.end.kind.ways().iter();
                ways.for_each(|to| reached[to.index()] = true);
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
