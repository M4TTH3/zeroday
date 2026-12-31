//! Numbers that have a name, such as `count` or `header.count`.

use zeroday_ast::{Gives, Kind, gives};

use super::values::gives_another;
use crate::Code;

/// So that strange code does not take forever. A value with more parts has no name.
const MAX_PARTS: usize = 50;

/// What comes after a variable. For `rows[0].count`, that is `[0]` and `count`. A method has its dot
/// and its brackets, as in `.len()`.
pub(crate) type Field<'a> = Vec<&'a str>;

/// A variable, or a part of one such as `header.count`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Owner<'a> {
    pub variable: &'a str,
    /// Two variables can have the same name.
    pub created_by: Option<Code<'a>>,
    pub field: Field<'a>,
}

impl<'a> Owner<'a> {
    /// What changes with this value. For `rows[0].count`, that is the `count` of any row, since
    /// `0` and `i` can be the same. For `rows.iter_mut().max()`, it is something in `rows`, and
    /// then this also says `true`. `None` if it is no part of a variable.
    pub fn of_change(code: Code<'a>) -> Option<(Self, bool)> {
        let parts = Parts::of(code)?;
        let last = parts.owner.field.len();
        Some((parts.owner.first(last), parts.is_cut))
    }

    /// Whether this is a variable or something in it, by the code that creates the variable.
    pub fn is_a_part_of(&self, variable: Code<'a>) -> bool {
        let name = match *variable.kind() {
            Kind::Binding { name, .. } => variable.text_of(name),
            _ => variable.text(),
        };
        self.variable == name && self.created_by == variable.creator()
    }

    /// For `a.b` also `a`, and which of them is all of it.
    fn with_owners(&self) -> impl Iterator<Item = (Self, bool)> {
        let last = self.field.len();
        (0..=last).map(move |count| (self.first(count), count == last))
    }

    /// The same with any index, and only with this many parts of the field.
    fn first(&self, count: usize) -> Self {
        let any_index = |part: &&'a str| if part.starts_with('[') { "[]" } else { *part };
        Owner {
            field: self.field[..count].iter().map(any_index).collect(),
            ..*self
        }
    }
}

/// What is always the same number, as long as nothing changes it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Name<'a> {
    pub own: Option<Owner<'a>>,
    /// What decides which one it is, such as `i` for `rows[i].count`.
    pub others: Vec<Owner<'a>>,
    /// The code itself, if it can be another number each time. Then nothing else has this name.
    /// That is so for `r.read()?.count`.
    pub only_here: Option<Code<'a>>,
}

impl<'a> Name<'a> {
    pub fn of(code: Code<'a>) -> Self {
        let parts = Parts::of(code).filter(|parts| !parts.is_cut);
        let known = parts.and_then(|parts| Some((parts.owner, owners_in(&parts.inputs)?)));
        let only_here = known.is_none().then_some(code);
        let (own, others) = known.unzip();
        Name {
            own,
            others: others.unwrap_or_default(),
            only_here,
        }
    }

    /// The name of a field, such as `header.count` for `count`.
    pub fn with_field(mut self, field: &[&'a str]) -> Self {
        if let Some(own) = &mut self.own {
            own.field.extend(field);
        }
        self
    }

    /// The text or list, if this is the name of its length. `parts` is how many parts at the end
    /// have to go for that.
    pub fn without_length(&self, parts: usize) -> Option<Self> {
        let mut list = self.clone();
        let own = list.own.as_mut().filter(|_| parts > 0)?;
        let left = own.field.len().checked_sub(parts)?;
        own.field.truncate(left);
        Some(list)
    }

    /// For the length of a text or list, how many parts the name of that has after its variable.
    pub fn list_of_length(&self) -> Option<usize> {
        let field = &self.own.as_ref()?.field;
        match field[..] {
            [.., ".len()"] => Some(field.len() - 1),
            [.., ".bytes()" | ".chars()" | ".iter()", ".count()"] => Some(field.len() - 2),
            _ => None,
        }
    }

    /// Whether both are the same variable, or a part of it.
    pub fn is_same_variable(&self, other: &Self) -> bool {
        let own = |name: &Self| name.own.as_ref().map(|own| (own.variable, own.created_by));
        own(self).is_some() && own(self) == own(other)
    }

    /// Everything that changes this number if it changes, and whether that is all of it. For
    /// `a.b`, these are `a` and `a.b`.
    pub fn owners(&self) -> impl Iterator<Item = (Owner<'a>, bool)> {
        self.own.iter().flat_map(Owner::with_owners)
    }

    /// The same for what decides which number it is. For `rows[i].count`, that is `i`.
    pub fn owners_of_others(&self) -> impl Iterator<Item = (Owner<'a>, bool)> {
        self.others.iter().flat_map(Owner::with_owners)
    }

    /// Where its variable comes from, and what is after that, such as `count`. `None` if
    /// something else decides too which number it is.
    pub fn parts(&self) -> Option<(Code<'a>, &Field<'a>)> {
        let own = self.own.as_ref().filter(|_| self.others.is_empty())?;
        Some((own.created_by?, &own.field))
    }
}

/// What some code is made of.
struct Parts<'a> {
    owner: Owner<'a>,
    /// Everything in `[..]`, and what methods get.
    inputs: Vec<Code<'a>>,
    /// Whether there is a call after the owner that gives one of its parts, but nobody knows
    /// which one.
    is_cut: bool,
}

impl<'a> Parts<'a> {
    /// `None` if it does not start with a variable or a constant.
    fn of(code: Code<'a>) -> Option<Self> {
        let mut field = Vec::new();
        let mut inputs = Vec::new();
        let mut is_cut = false;
        let mut at = code;
        for _ in 0..MAX_PARTS {
            if let Kind::Path { .. } = at.kind() {
                field.reverse();
                let owner = Owner {
                    variable: at.text(),
                    created_by: at.created_by(),
                    field,
                };
                return Some(Parts {
                    owner,
                    inputs,
                    is_cut,
                });
            }
            let next = at.towards_start()?;
            let is_part = match *at.kind() {
                Kind::MethodCall { .. } if gives_the_same(at) => false,
                Kind::MethodCall { .. } if at.name().ends_with("_mut") || gives_another(at) => {
                    field.clear();
                    inputs.clear();
                    is_cut = true;
                    false
                }
                Kind::Index { index, .. } => {
                    inputs.push(at.at(index));
                    true
                }
                Kind::Field { .. } | Kind::MethodCall { .. } => {
                    inputs.extend(at.args());
                    true
                }
                _ => false,
            };
            if let Kind::Field { name, .. } = *at.kind() {
                // There can be a line break or a comment around the dot.
                field.push(at.text_of(name));
            } else if is_part {
                let start = next.range().end.saturating_sub(at.range().start);
                let after = at.text().get(start..).unwrap_or(at.text());
                let is_around = |one: char| one == ')' || one.is_whitespace();
                field.push(after.trim_start_matches(is_around));
            }
            at = next;
        }
        None
    }
}

/// Whether a method gives all of what it is called on, as `header.as_ref()` does.
fn gives_the_same(call: Code) -> bool {
    gives(call.name()).is_some_and(|gives| gives != Gives::InsideOr)
}

/// The variables in some code and their parts. `None` if it can be something else each time.
fn owners_in<'a>(inputs: &[Code<'a>]) -> Option<Vec<Owner<'a>>> {
    let mut found = Vec::new();
    let parts = inputs.iter().flat_map(|input| input.inside());
    for (count, part) in parts.enumerate() {
        match part.kind() {
            _ if count == MAX_PARTS => return None,
            Kind::Path { .. }
            | Kind::Field { .. }
            | Kind::Index { .. }
            | Kind::MethodCall { .. } => {
                let parts = Parts::of(part).filter(|parts| !parts.is_cut)?;
                found.push(parts.owner);
            }
            Kind::Literal(_)
            | Kind::Binary { .. }
            | Kind::Borrow { .. }
            | Kind::Cast { .. }
            | Kind::NamedType { .. }
            | Kind::OrReturn { .. }
            | Kind::Unary { .. } => {}
            Kind::Call { .. } if matches!(part.name(), "from" | "try_from") => {}
            _ => return None,
        }
    }
    Some(found)
}

/// The variable at the start of some code, such as the `header` in `header.names[0]`. If there is
/// none, this is what else it starts with.
pub(crate) fn start(code: Code) -> Code {
    let all = std::iter::successors(Some(code), |code| code.towards_start());
    all.last().unwrap_or(code)
}
