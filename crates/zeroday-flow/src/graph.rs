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
    /// `a += b` or `a[0] = b`. The old value is still a part of it.
    Add(Var, Path, Value),
    /// `a.name = b`. The old name is gone, and the rest of `a` is still there. The code is
    /// `a.name`.
    Replace(Var, NodeId, Path, Value),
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
    /// What it reads.
    pub fn values(&self) -> Vec<Value> {
        match self {
            Action::Input(..) | Action::Given(..) => Vec::new(),
            Action::Set(_, from) => from.clone(),
            Action::Make(_, parts) => parts.iter().map(|&(_, value)| value).collect(),
            Action::Add(_, _, from) | Action::Replace(_, _, _, from) => vec![*from],
            Action::Call(call) => {
                let itself = call.itself.iter().map(|&(_, closure)| closure);
                call.args.iter().copied().chain(itself).collect()
            }
        }
    }
}

/// Something that a call can change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Change {
    /// The number of the argument that leads to it.
    pub argument: usize,
    /// The part of the argument that does. Only what goes into that gets there.
    pub at: Path,
    /// The variable.
    pub var: Var,
    /// The part of it.
    pub part: Path,
    /// Whether that is surely everything in it, and not only one item of a list.
    pub is_everything: bool,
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
    /// Those of them that a rule asks for. `args` only has what they give back.
    pub itself: Vec<(usize, Value)>,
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
    /// The code returns with an error, and this turns it into the one that the function gives, as
    /// a `?` does with an `impl From`. Only if a rule follows errors.
    NewError,
    /// A rule asks for everything that a function returns, and this is such an error.
    Error,
    /// A rule says that both arguments are fine if they are the same, as for the
    /// `file.owner == user.id` that it found. The answer is a yes if they are.
    Compared,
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

/// A part of an input that is still in the result of a function, such as `self.store` after
/// `fn store(&self) -> &Store { &self.store }`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Given {
    /// The part of the result.
    pub at: Path,
    /// The number of the input, and the part of that.
    pub input: usize,
    pub part: Path,
    /// Whether it is only one of several there, such as `self.stores[0]`.
    pub is_an_item: bool,
    pub access: Access,
}

/// What a function can do with an input.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Access {
    /// It is a `&App`, or something like an `Arc<App>` is on the way. So only what is in a
    /// `Mutex` or a `DashMap` can change.
    Read,
    /// It is a `&mut App`, or the function has opened the `Mutex`.
    Write,
    /// It is `app: App` or `out: W`, so it depends on what the caller gives.
    AsGiven,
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

/// For each block, the variables with a value that somebody can still read when it starts.
#[derive(Debug, Default)]
pub struct Needed {
    /// The place of each variable in the sets. Most are only read by the block that sets them,
    /// so nobody needs them at the start of a block, and they have none.
    places: Vec<Option<usize>>,
    blocks: NeededIn,
}

/// What each block needs, by the place of a variable.
#[derive(Debug, Default)]
enum NeededIn {
    /// There is too much. Then each variable with a place counts as needed.
    #[default]
    Unknown,
    Sets(Vec<VarSet>),
    /// Sorted. For many blocks where each only needs a few, as in a function with thousands of
    /// closures.
    Lists(Vec<Vec<u32>>),
}

impl Needed {
    pub fn has(&self, block: usize, var: Var) -> bool {
        let place = self.places[var.0 as usize];
        place.is_some_and(|place| match &self.blocks {
            NeededIn::Unknown => true,
            NeededIn::Sets(sets) => sets.get(block).is_none_or(|set| set.has(place)),
            NeededIn::Lists(lists) => lists
                .get(block)
                .is_none_or(|list| list.binary_search(&(place as u32)).is_ok()),
        })
    }
}

/// A set of places, see [`Needed`].
#[derive(Clone, Debug, Default)]
struct VarSet(Vec<u64>);

impl VarSet {
    /// An empty one, with room for so many variables.
    fn new(vars: usize) -> Self {
        VarSet(vec![0; vars.div_ceil(64)])
    }

    fn add(&mut self, place: usize) {
        self.0[place / 64] |= 1 << (place % 64);
    }

    fn has(&self, place: usize) -> bool {
        self.0[place / 64] & 1 << (place % 64) != 0
    }

    /// Adds the others that are not in `except`, and says whether one is new.
    fn add_all(&mut self, others: &Self, except: &Self) -> bool {
        let mut is_new = false;
        for ((own, other), except) in self.0.iter_mut().zip(&others.0).zip(&except.0) {
            let more = other & !except & !*own;
            is_new |= more != 0;
            *own |= more;
        }
        is_new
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

    /// See [`Needed`].
    pub fn needed(&self) -> Needed {
        /// How large all sets together can be, in numbers of 64 bits. A few lines with closures
        /// in closures can have 100,000 blocks and as many variables.
        const MAX_SIZE: usize = 2_000_000;

        let calls = self.steps().filter(|(_, step)| step.runs());
        let calls: HashMap<NodeId, Vec<Value>> = calls
            .map(|(_, step)| (step.node, step.action.values()))
            .collect();
        // What each block reads before it gives it a new value.
        let mut read: Vec<(usize, Var)> = Vec::new();
        // The variables that a block gives a new value.
        let mut replaced: Vec<(usize, Var)> = Vec::new();
        // The last block that did that.
        let mut replaced_in: Vec<Option<usize>> = vec![None; self.vars.len()];
        for (number, block) in self.blocks.iter().enumerate() {
            for &id in &block.steps {
                let action = &self.step(id).action;
                // A closure can get another argument of the call that runs it.
                let handed = self.inputs_of_closures.get(&id);
                let handed = handed.and_then(|handed| calls.get(&handed.call));
                let values = action.values();
                for value in values.iter().chain(handed.into_iter().flatten()) {
                    if let Value::In(var, ..) = *value
                        && replaced_in[var.0 as usize] != Some(number)
                    {
                        read.push((number, var));
                    }
                }
                let new = match action {
                    Action::Set(var, _) | Action::Make(var, _) | Action::Given(var, _) => *var,
                    Action::Call(call) => call.to,
                    _ => continue,
                };
                if replaced_in[new.0 as usize].replace(number) != Some(number) {
                    replaced.push((number, new));
                }
            }
            for test in block.next.iter().filter_map(|arrow| arrow.test) {
                if let Value::In(var, ..) = test.value
                    && replaced_in[var.0 as usize] != Some(number)
                {
                    read.push((number, var));
                }
            }
        }
        // Callers look at these.
        if let Some(end) = self.end {
            read.push((end, self.result));
            for (_, step) in self.steps() {
                if let Action::Input(var, _) = step.action {
                    read.push((end, var));
                }
            }
        }
        let mut places = vec![None; self.vars.len()];
        let mut count: usize = 0;
        for &(_, var) in &read {
            places[var.0 as usize].get_or_insert_with(|| {
                count += 1;
                count - 1
            });
        }
        // Each block, with the place of the variable.
        let with_places = |all: Vec<(usize, Var)>| -> Vec<(usize, usize)> {
            let all = all.into_iter();
            all.filter_map(|(block, var)| Some((block, places[var.0 as usize]?)))
                .collect()
        };
        let (read, replaced) = (with_places(read), with_places(replaced));
        let blocks = match self.blocks.len() * count.div_ceil(64) > MAX_SIZE {
            true => self.needed_lists(count, &read, &replaced),
            false => NeededIn::Sets(self.needed_sets(count, &read, &replaced)),
        };
        Needed { places, blocks }
    }

    /// Goes back from each block that reads a variable to those that give it a value.
    fn needed_lists(
        &self,
        count: usize,
        read: &[(usize, usize)],
        replaced: &[(usize, usize)],
    ) -> NeededIn {
        /// How long all lists together can be.
        const MAX_LENGTH: usize = 4_000_000;

        let by_place = |all: &[(usize, usize)]| {
            let mut blocks = vec![Vec::new(); count];
            all.iter()
                .for_each(|&(block, place)| blocks[place].push(block));
            blocks
        };
        let mut before = vec![Vec::new(); self.blocks.len()];
        for (number, block) in self.blocks.iter().enumerate() {
            for arrow in &block.next {
                before[arrow.to].push(number);
            }
        }
        let mut lists = vec![Vec::new(); self.blocks.len()];
        let mut length = 0;
        // The last variable that got a value in each block.
        let mut replaced_in = vec![None; self.blocks.len()];
        let all = by_place(read).into_iter().zip(by_place(replaced));
        for (place, (mut todo, replaced)) in all.enumerate() {
            for block in replaced {
                replaced_in[block] = Some(place);
            }
            while let Some(block) = todo.pop() {
                let list: &mut Vec<u32> = &mut lists[block];
                if list.last() == Some(&(place as u32)) {
                    continue;
                }
                list.push(place as u32);
                length += 1;
                if length > MAX_LENGTH {
                    return NeededIn::Unknown;
                }
                let before = before[block].iter().copied();
                todo.extend(before.filter(|&block| replaced_in[block] != Some(place)));
            }
        }
        NeededIn::Lists(lists)
    }

    /// The same with a set for each block, which stays small if all of them need a lot.
    fn needed_sets(
        &self,
        count: usize,
        read: &[(usize, usize)],
        replaced: &[(usize, usize)],
    ) -> Vec<VarSet> {
        let sets = |all: &[(usize, usize)]| {
            let mut sets = vec![VarSet::new(count); self.blocks.len()];
            for &(block, place) in all {
                sets[block].add(place);
            }
            sets
        };
        let (mut blocks, replaced) = (sets(read), sets(replaced));
        let mut is_done = false;
        while !is_done {
            is_done = true;
            // Most arrows lead down, so this order finishes in two or three rounds.
            for (number, block) in self.blocks.iter().enumerate().rev() {
                for arrow in &block.next {
                    if arrow.to != number {
                        let after = std::mem::take(&mut blocks[arrow.to]);
                        is_done &= !blocks[number].add_all(&after, &replaced[number]);
                        blocks[arrow.to] = after;
                    }
                }
            }
        }
        blocks
    }

    /// Every step, in the order they were made.
    pub fn steps(&self) -> impl Iterator<Item = (StepId, &Step)> {
        (0..).map(StepId).zip(&self.steps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each block sets two variables. It reads the first one, and the last block reads the
    /// second ones of all.
    fn graph(count: usize) -> Graph {
        let node = zeroday_rust::read(String::new()).root();
        let var = |number: usize| Value::In(Var(number as u32), node, Path::WHOLE);
        let set = |number: usize, from| Step {
            node,
            action: Action::Set(Var(number as u32), from),
        };
        let mut steps = Vec::new();
        for number in 0..count {
            steps.push(set(2 * number, Vec::new()));
            steps.push(set(2 * number + 1, vec![var(2 * number)]));
        }
        let all = (0..count).map(|number| var(2 * number + 1)).collect();
        steps.push(set(2 * count, all));
        let ids = |from: usize, to: usize| (from as u32..to as u32).map(StepId).collect();
        let mut blocks: Vec<Block> = (0..count)
            .map(|number| Block {
                steps: ids(2 * number, 2 * number + 2),
                next: vec![Arrow {
                    to: number + 1,
                    test: None,
                }],
            })
            .collect();
        blocks.push(Block {
            steps: ids(2 * count, 2 * count + 1),
            next: Vec::new(),
        });
        let variable = Variable {
            is_named: false,
            call: None,
            is_seen_by_caller: false,
            is_own_copy: false,
        };
        Graph {
            blocks,
            result: Var(2 * count as u32),
            end: Some(count),
            is_cut: false,
            keeps_fields: Default::default(),
            inputs_of_closures: Default::default(),
            answers: Default::default(),
            steps,
            vars: vec![variable; 2 * count + 1],
        }
    }

    fn needed(count: usize) -> Needed {
        graph(count).needed()
    }

    #[test]
    fn a_variable_is_needed_until_the_last_one_reads_it() {
        let needed = needed(3);
        // The second one of the first block.
        let blocks = (0..4).map(|block| needed.has(block, Var(1)));
        assert_eq!(blocks.collect::<Vec<_>>(), [false, true, true, true]);
        assert!((0..4).all(|block| !needed.has(block, Var(0))));
    }

    /// Thousands of closures in one function make as many blocks and variables.
    #[test]
    fn many_blocks_that_need_little() {
        let count = 20_000;
        let mut graph = graph(count);
        // Nobody reads the second one of each block any more, except for the first.
        let node = graph.steps[2 * count].node;
        let first = vec![Value::In(Var(1), node, Path::WHOLE)];
        graph.steps[2 * count].action = Action::Set(Var(2 * count as u32), first);
        // Each block reads the one that the block before it has set.
        for number in 1..count {
            let before = Value::In(Var(2 * number as u32 - 1), node, Path::WHOLE);
            graph.steps[2 * number].action = Action::Set(Var(2 * number as u32), vec![before]);
        }
        let needed = graph.needed();
        assert!(matches!(needed.blocks, NeededIn::Lists(_)));
        for (block, var, is_needed) in [
            (0, 1, false),
            (1, 1, true),
            (count, 1, true),
            (7, 13, true),
            (8, 13, false),
            (7, 14, false),
        ] {
            assert_eq!(needed.has(block, Var(var)), is_needed, "{block} {var}");
        }
    }

    #[test]
    fn lists_and_sets_say_the_same() {
        let mut graph = graph(6);
        // A loop, and a way around some of the blocks.
        for (from, to) in [(4, 1), (0, 5), (2, 2)] {
            graph.blocks[from].next.push(Arrow { to, test: None });
        }
        // By block and place. The third one is read before it gets a new value.
        let read = [(6, 0), (3, 1), (2, 2), (5, 3), (1, 3)];
        let replaced = [(0, 0), (3, 0), (1, 1), (2, 2), (4, 3)];
        let sets = NeededIn::Sets(graph.needed_sets(4, &read, &replaced));
        let lists = graph.needed_lists(4, &read, &replaced);
        assert!(matches!(lists, NeededIn::Lists(_)));
        let places: Vec<Option<usize>> = (0..4).map(Some).collect();
        let [sets, lists] = [sets, lists].map(|blocks| Needed {
            places: places.clone(),
            blocks,
        });
        for block in 0..7 {
            for var in (0..4).map(Var) {
                let is_same = sets.has(block, var) == lists.has(block, var);
                assert!(is_same, "{block} {var:?}");
            }
        }
    }

    /// With all variables of all blocks, this took gigabytes.
    #[test]
    fn very_many_variables_need_little_memory() {
        for count in [5_000, 40_000] {
            let needed = needed(count);
            let size: usize = match &needed.blocks {
                NeededIn::Unknown => 0,
                NeededIn::Sets(sets) => sets.iter().map(|set| set.0.len()).sum(),
                NeededIn::Lists(lists) => lists.iter().map(Vec::len).sum(),
            };
            assert!(size <= 2_000_000, "{size}");
            assert!(needed.has(count, Var(1)));
            assert!(!needed.has(count, Var(0)));
        }
    }
}
