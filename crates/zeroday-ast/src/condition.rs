//! Finds out whether some code is part of a build, such as the one for Windows.

use std::cmp::Reverse;
use std::collections::HashSet;

use crate::modules::Line;
use crate::project::{File, FileId, Place, Project};
use crate::{Kind, NodeId, Span, Tree, TreeBuilder};

/// Says whether an option such as `unix` or `feature = "web"` is on. `None` if that is not
/// known.
pub type Ask<'a> = &'a dyn Fn(&str, Option<&str>) -> Option<bool>;

/// The same with places in the file.
type AskSpan<'a> = &'a dyn Fn(Span, Option<Span>) -> Option<bool>;

/// For code that has to be in every build.
pub(crate) const NOTHING_KNOWN: Ask = &|_, _| None;

/// How many conditions and lines such as `mod name;` we look at for one piece of code. Real
/// code has a few, and somebody can ask about everything in a file.
const MAX: usize = 1_000;

/// The number of a [`BuildCondition`] in its file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConditionId(u32);

/// When some code is part of a build. In Rust, that is what is in `#[cfg(..)]`.
#[derive(Clone, Debug, PartialEq)]
pub enum BuildCondition {
    /// If an option is on, such as `unix`. With a value, as in `feature = "web"`, if it is one
    /// of those that the option has.
    Option {
        /// The `feature`.
        name: Span,
        /// The `web`, without the quotes.
        value: Option<Span>,
    },
    /// If all of them hold. So it always is if there are none.
    All(Vec<ConditionId>),
    /// If one of them holds. So it never is if there are none.
    Any(Vec<ConditionId>),
    /// If the other one does not hold.
    Not(ConditionId),
    /// Nobody can say when.
    Unknown,
}

/// Code that is only part of a build if a condition holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Choice {
    /// The code, with the attributes above it. For the whole file, [`Span::WHOLE_FILE`].
    pub code: Span,
    /// The condition. What is around the code can have others.
    pub condition: ConditionId,
}

/// All conditions in a file, and the code they are about.
#[derive(Debug, Default)]
pub(crate) struct Conditions {
    all: Vec<BuildCondition>,
    /// From top to bottom, and the outer ones first.
    choices: Vec<Choice>,
    /// For each choice, the number of the one around it.
    outer: Vec<Option<usize>>,
}

impl Conditions {
    pub fn add(&mut self, condition: BuildCondition) -> ConditionId {
        let id = ConditionId(u32::try_from(self.all.len()).expect("files are far smaller"));
        self.all.push(condition);
        id
    }

    /// Makes the choices easy to look up. They are inside of each other or apart, like the code
    /// they are about.
    pub fn finish(&mut self) {
        let order = |choice: &Choice| (choice.code.start, Reverse(choice.code.end));
        self.choices.sort_by_key(order);
        let mut open: Vec<usize> = Vec::new();
        for (number, choice) in self.choices.iter().enumerate() {
            while open
                .pop_if(|last| !self.choices[*last].code.contains(choice.code))
                .is_some()
            {}
            self.outer.push(open.last().copied());
            open.push(number);
        }
    }

    /// The number of the smallest choice around some code.
    fn choice_around(&self, code: Span) -> Option<usize> {
        let before = |choice: &Choice| choice.code.start <= code.start;
        let last = self.choices.partition_point(before).checked_sub(1);
        self.with_outer(last)
            .find(|&number| self.choices[number].code.contains(code))
    }

    /// A choice and those around it, from the inside out.
    fn with_outer(&self, choice: Option<usize>) -> impl Iterator<Item = usize> {
        std::iter::successors(choice, |&number| self.outer[number])
    }

    /// Whether a condition holds. This is not a function that calls itself, because somebody
    /// can put thousands of them into each other. `left` is how many more to look at, and
    /// without any left, nobody knows.
    fn holds(&self, condition: ConditionId, ask: AskSpan, left: &mut usize) -> Option<bool> {
        *left = left.checked_sub(1)?;
        let mut todo = vec![(condition, false)];
        let mut known: Vec<Option<bool>> = Vec::new();
        while let Some((id, has_parts)) = todo.pop() {
            let condition = &self.all[id.0 as usize];
            let parts = match condition {
                BuildCondition::All(parts) | BuildCondition::Any(parts) => parts.as_slice(),
                BuildCondition::Not(part) => std::slice::from_ref(part),
                BuildCondition::Option { .. } | BuildCondition::Unknown => &[],
            };
            if !has_parts {
                *left = left.checked_sub(parts.len())?;
                todo.push((id, true));
                todo.extend(parts.iter().map(|&part| (part, false)));
                continue;
            }
            let parts = known.split_off(known.len() - parts.len());
            known.push(match condition {
                BuildCondition::Option { name, value } => ask(*name, *value),
                BuildCondition::All(_) => all_of(parts),
                BuildCondition::Any(_) => opposite(all_of(parts.into_iter().map(opposite))),
                BuildCondition::Not(_) => opposite(all_of(parts)),
                BuildCondition::Unknown => None,
            });
        }
        known.pop().flatten()
    }
}

/// Whether all of them are true. One that is not known can be both.
fn all_of(all: impl IntoIterator<Item = Option<bool>>) -> Option<bool> {
    let mut result = Some(true);
    for one in all {
        match one {
            Some(false) => return Some(false),
            Some(true) => {}
            None => result = None,
        }
    }
    result
}

fn opposite(one: Option<bool>) -> Option<bool> {
    one.map(|one| !one)
}

impl Tree {
    /// Whether anything in it has a condition.
    pub(crate) fn has_conditions(&self) -> bool {
        !self.conditions.choices.is_empty()
    }

    /// Whether some code is part of a build that has its file. `None` if that depends on
    /// options that `ask` does not know.
    pub fn is_built(&self, node: NodeId, ask: Ask) -> Option<bool> {
        let mut left = MAX;
        self.is_built_up_to(node, ask, &mut left)
    }

    /// The same, where `left` is how many more conditions to look at.
    fn is_built_up_to(&self, node: NodeId, ask: Ask, left: &mut usize) -> Option<bool> {
        let conditions = &self.conditions;
        let known = ask;
        let ask = |name: Span, value: Option<Span>| {
            known(self.text(name), value.map(|value| self.text(value)))
        };
        let around = conditions.with_outer(self.choice_around(node));
        let around = around.map(|number| conditions.choices[number].condition);
        let all = around.map(|condition| conditions.holds(condition, &ask, left));
        // A `#[test]` is no condition, but only the tests have its function.
        let for_tests = self.is_test(node).then(|| known("test", None));
        all_of(all.chain(for_tests))
    }

    /// Whether some code has a condition of its own, as with `#[cfg(unix)]`. So it can be
    /// missing where the code around it is not.
    ///
    /// In `cfg_if!`, there is an `if` around the code that says so already.
    pub fn is_conditional(&self, id: NodeId) -> bool {
        self.is_chosen(id) && !self.is_in_if(id)
    }

    /// Whether some code is one of the blocks in `cfg_if!`.
    pub(crate) fn is_chosen_block(&self, id: NodeId) -> bool {
        self.is_chosen(id) && self.is_in_if(id)
    }

    fn is_in_if(&self, id: NodeId) -> bool {
        let parent = self.node(id).parent;
        parent.is_some_and(|parent| matches!(self.kind(parent), Kind::If { .. }))
    }

    /// Whether there is a condition for this, and not for what is around it.
    fn is_chosen(&self, id: NodeId) -> bool {
        let choice = self.choice_around(id);
        let parent = self.node(id).parent;
        choice.is_some() && choice != parent.and_then(|parent| self.choice_around(parent))
    }

    /// The number of the smallest condition around some code.
    pub(crate) fn choice_around(&self, id: NodeId) -> Option<usize> {
        // The only item in a file can be as long as the file.
        let code = match id == self.root() {
            true => Span::WHOLE_FILE,
            false => self.node(id).span,
        };
        self.conditions.choice_around(code)
    }
}

impl TreeBuilder {
    /// Adds a condition. Those that are a part of it have to be there already.
    pub fn condition(&mut self, condition: BuildCondition) -> ConditionId {
        self.conditions.add(condition)
    }

    /// Whether a condition holds. `ask` says which options are on, or `None` if that is not
    /// known.
    pub fn holds(
        &self,
        condition: ConditionId,
        ask: &dyn Fn(Span, Option<Span>) -> Option<bool>,
    ) -> Option<bool> {
        let mut left = MAX;
        self.conditions.holds(condition, ask, &mut left)
    }

    /// Notes that some code is only there if a condition holds.
    pub fn choice(&mut self, choice: Choice) {
        self.conditions.choices.push(choice);
    }
}

impl Line {
    /// Whether it is there and leads to its file in every build that has the file it is in.
    pub(crate) fn is_sure(&self, tree: &Tree) -> bool {
        let mut left = MAX;
        self.is_built(tree, NOTHING_KNOWN, &mut left) == Some(true)
    }

    /// Whether it leads to its file in a build that has the file it is in.
    fn is_built(&self, tree: &Tree, ask: Ask, left: &mut usize) -> Option<bool> {
        let own = tree.is_built_up_to(self.at.node, ask, left);
        let others = self.unless.iter();
        let others = others.map(|&path| opposite(tree.is_built_up_to(path, ask, left)));
        all_of(std::iter::once(own).chain(others))
    }
}

impl Project {
    /// Whether some code is part of a build, if `ask` says which options are on. `None` if that
    /// depends on options that `ask` does not know.
    pub fn is_built(&self, at: Place, ask: Ask) -> Option<bool> {
        let own = self.file(at.file).tree.is_built(at.node, ask);
        match own {
            Some(false) => own,
            _ => all_of([own, self.is_file_built(at.file, ask)]),
        }
    }

    /// Goes up from a file along the lines such as `mod name;`. One way to the top is enough.
    fn is_file_built(&self, file: FileId, ask: Ask) -> Option<bool> {
        let mut is_sure = true;
        let mut open = vec![file];
        // Those we only get to if a condition holds that nobody knows.
        let mut unsure = Vec::new();
        let mut seen = HashSet::new();
        let mut left = MAX;
        loop {
            let Some(next) = open.pop() else {
                if unsure.is_empty() {
                    return Some(false);
                }
                is_sure = false;
                open = std::mem::take(&mut unsure);
                continue;
            };
            if !seen.insert(next) {
                continue;
            }
            let above = &self.file(next).above;
            if above.is_start {
                return is_sure.then_some(true);
            }
            for line in &above.lines {
                left = left.checked_sub(1)?;
                let File { tree, above, .. } = self.file(line.at.file);
                match line.is_built(tree, ask, &mut left) {
                    Some(true) => {
                        open.push(line.at.file);
                        // A helper can be in hundreds of test programs, and one is enough.
                        if above.is_start {
                            break;
                        }
                    }
                    None => unsure.push(line.at.file),
                    Some(false) => {}
                }
            }
        }
    }
}
