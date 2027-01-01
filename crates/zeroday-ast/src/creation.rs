//! Where a variable gets its first value.
//!
//! In another language, `User user = find();` is a `let` too, and `for (User user : all)` a loop.

use crate::{File, Kind, NodeId, Tree};

/// The code that creates a variable, as the `let` for the `a` in `let Some(a) = b`.
#[derive(Clone, Copy, Debug)]
pub struct Creation {
    /// What the variable gets its value from.
    pub from: CreatedFrom,
    /// How much of that it gets.
    pub takes: Takes,
    /// The whole pattern, such as `Some(a)`.
    pub pattern: NodeId,
    /// Whether it can get another value later, as after `let mut a = b`.
    pub can_change: bool,
}

/// What a [`Creation`] takes the value from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreatedFrom {
    /// The `b` in `let a = b`. In `let a;` there is none yet.
    Let(Option<NodeId>),
    /// The `b` in `if let Some(a) = b`.
    Test(NodeId),
    /// The `b` in `match b { Some(a) => .. }`.
    Case(NodeId),
    /// The `b` in `for a in b`, which gives one item after the other.
    Loop(NodeId),
    /// This input of a function or closure. Only a caller knows the value.
    Input(NodeId),
}

/// How much of a value a variable gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Takes {
    /// All of it, as in `let a = b`.
    All,
    /// One part, as in `let (a, c) = b` and `let Some(a) = b`.
    Part,
    /// One of several parts, as in `Left(a) | Right(a)`, or a part of something that has a name too,
    /// as in `c @ Some(a)`.
    Unclear,
}

impl Creation {
    /// The `b` in `let a = b`, if the variable is all of it.
    pub fn value(&self) -> Option<NodeId> {
        match self.from {
            CreatedFrom::Let(value) if self.takes == Takes::All => value,
            _ => None,
        }
    }
}

impl CreatedFrom {
    /// The `b`. `None` for an input and for `let a;`.
    pub fn code(self) -> Option<NodeId> {
        match self {
            CreatedFrom::Let(code) => code,
            CreatedFrom::Test(code) | CreatedFrom::Case(code) | CreatedFrom::Loop(code) => {
                Some(code)
            }
            CreatedFrom::Input(_) => None,
        }
    }
}

impl File {
    /// What creates the variable that some code names, one for each build. The last one comes
    /// first. Empty for everything else, such as the name of a constant.
    pub fn creations(&self, name: NodeId) -> impl Iterator<Item = Creation> + '_ {
        let variables = self.names.versions_of(name);
        variables.filter_map(|one| self.tree.creation(self.names.created_at(one)))
    }

    /// The same if there is only one. `None` if it depends on the build.
    pub fn only_creation(&self, name: NodeId) -> Option<Creation> {
        let mut all = self.names.versions_of(name);
        let only = all.next().filter(|_| all.next().is_none())?;
        self.tree.creation(self.names.created_at(only))
    }
}

impl Tree {
    /// What creates a variable, for its name there. That is the one that
    /// [`Names::created_at`](crate::Names::created_at) gives. `None` for other code.
    pub fn creation(&self, name: NodeId) -> Option<Creation> {
        let Kind::Binding { mutable, .. } = *self.kind(name) else {
            return None;
        };
        let mut pattern = name;
        let mut takes = Takes::All;
        for around in self.around(name) {
            let from = match *self.kind(around) {
                Kind::Arm { .. } => continue,
                Kind::Match { on, .. } => CreatedFrom::Case(on),
                Kind::Let { value, .. } => CreatedFrom::Let(value),
                Kind::LetCondition { value, .. } => CreatedFrom::Test(value),
                Kind::For { over, .. } => CreatedFrom::Loop(over),
                Kind::Param { .. } => CreatedFrom::Input(around),
                // A pattern ends here. Another language can have variables in other places, such as
                // the one in a `catch`.
                Kind::Block { .. }
                | Kind::Closure { .. }
                | Kind::Async { .. }
                | Kind::Function { .. } => return None,
                ref part => {
                    let is_part = matches!(part, Kind::Pattern { .. } | Kind::Named { .. });
                    takes = match is_part && takes != Takes::Unclear {
                        true => Takes::Part,
                        false => Takes::Unclear,
                    };
                    pattern = around;
                    continue;
                }
            };
            return Some(Creation {
                from,
                takes,
                pattern,
                can_change: mutable,
            });
        }
        None
    }

    /// The variable that is all of a value: for the `b` in `let a = b`, what creates the `a`.
    /// `None` if the value goes somewhere else, or if somebody takes it apart.
    pub fn created_with(&self, value: NodeId) -> Option<Creation> {
        let Kind::Let { pattern, .. } = *self.kind(self.node(value).parent?) else {
            return None;
        };
        let variable = self.creation(pattern)?;
        (variable.from == CreatedFrom::Let(Some(value))).then_some(variable)
    }
}
