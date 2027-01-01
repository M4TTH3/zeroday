//! Turns the core steps of a function into its graph.
//!
//! Core steps say what the code does, and a [`Graph`] what that means for data. A call says there
//! which variables it can change, a closure is where somebody runs it, and every value knows which
//! part of which variable it is.
//!
//! - `reading` has the steps of a function or a closure, and what is known about them so far.
//! - `body` goes through these steps, one after another, and `next` through the ends of blocks.
//! - `parts` knows which part of a variable a value is, and `questions` what a test says about it.
//! - `calls` puts a call together, and `closures` runs the code that it gets.
//! - `links` knows what else changes with a variable, as after `let r = &mut name`.
//! - `forms` has questions about a piece of code, such as whether it is a list.
//! - `answers` finds where a function says yes or no, and `errors` follows what is in an `Err`.
//! - `given` tells which parts of its inputs a function still gives back.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use zeroday_ast::{File, FileId, Guess, Kind, NodeId, Place, Project, Span, Tree, VariableId};

use crate::fields::{Fields, Path};
use crate::graph::{
    About, Action, Arrow, Block, Call, Graph, Handed, Step, StepId, Test, Value, Var, Variable,
};
use crate::shared::SharedTypes;

mod answers;
mod body;
mod calls;
mod closures;
mod errors;
mod forms;
mod given;
mod links;
mod next;
mod parts;
mod questions;
mod reading;

use answers::Answers;
use closures::Late;
use links::{Link, Note};
use reading::{After, Code};

pub use given::{Given, given_back};

/// How many steps, and how many blocks, a function can have. The longest ones in
/// real code have about 20,000 steps, and are written by programs.
const MAX_STEPS: usize = 100_000;

/// The code of a closure is put wherever the closure is called, until there are
/// this many steps. Closures in closures can make very long functions.
const MAX_WITH_COPIES: usize = 50_000;

/// The same for the values in all those steps, such as the items of a list.
const MAX_VALUES_WITH_COPIES: usize = 200_000;

/// How many variables one can point to.
const MAX_TARGETS: usize = 20;

/// What a graph depends on, which is the same for all functions.
#[derive(Clone, Copy)]
pub struct Setting<'a> {
    pub project: &'a Project,
    pub fields: &'a Fields,
    pub shared_types: &'a SharedTypes,
    /// See [`Matcher::picked`](crate::site::Matcher::picked).
    pub picked: &'a HashMap<Place, bool>,
    /// See [`Matcher::compared`](crate::site::Matcher::compared).
    pub compared: &'a HashSet<Place>,
    /// Whether data can start at a call.
    pub may_be_source: &'a dyn Fn(Place) -> bool,
    /// See [`Matcher::errors`](crate::site::Matcher::errors). `None` if the rule does not follow
    /// errors.
    pub errors: Option<&'a HashSet<Place>>,
    /// See [`Taint::through_fields`](crate::Taint::through_fields).
    pub through_fields: bool,
    /// What the functions give back that we already know.
    pub given: &'a HashMap<Place, Vec<Given>>,
}

impl Graph {
    /// Makes the graph of a function or constant. Gives `None` if it is far too long. The uses
    /// of constants in `constants` are like calls, and the others are only fixed values.
    pub fn of(about: Setting, constants: &HashSet<NodeId>, function: Place) -> Option<Graph> {
        let (builder, result) = Builder::read(about, constants, function, false)?;
        Some(builder.finish(result))
    }
}

impl<'a> Builder<'a> {
    /// Knows the calls of a function, and nothing about its code yet.
    fn new(
        about: Setting<'a>,
        constants: &'a HashSet<NodeId>,
        function: Place,
        finds_given: bool,
    ) -> Self {
        let Setting {
            project,
            shared_types,
            ..
        } = about;
        let file_id = function.file;
        let file = project.file(file_id);
        let function = function.node;
        let gives_new = |place: &Place| shared_types.gives_a_new_one(project, *place);
        let calls = project.calls().targets_of(
            Place {
                file: file_id,
                node: function,
            },
            |_| Guess::Nothing,
        );
        let mut sure: Vec<_> = calls.filter(|call| call.is_sure()).collect();
        sure.retain(|call| !call.functions.is_empty());
        let given = sure.iter().filter_map(|call| {
            let all = call
                .functions
                .iter()
                .map(|function| about.given.get(function));
            let all: Option<Vec<_>> = all.collect();
            Some((call.node, all?.into_iter().flatten().copied().collect()))
        });
        let new = sure
            .iter()
            .filter(|call| call.functions.iter().all(gives_new));
        let to_answer = Answers::of(&file.tree, function);
        Builder {
            finds_given,
            given: given.collect(),
            gives_new: new.map(|call| call.node).collect(),
            about,
            project,
            constants,
            file_id,
            file,
            tree: &file.tree,
            function,
            steps: Vec::new(),
            vars: Vec::new(),
            notes: Vec::new(),
            known: HashMap::new(),
            blocks: vec![Block::default(), Block::default()],
            current: 0,
            exits: Vec::new(),
            closures: HashMap::new(),
            functions: HashMap::new(),
            unclear: HashSet::new(),
            lent: HashSet::new(),
            items: HashSet::new(),
            late: Some(Vec::new()),
            values: 0,
            is_cut: false,
            on_the_way: HashSet::new(),
            same_fields: HashSet::new(),
            inputs_of_closures: HashMap::new(),
            has_answers: !(to_answer.code.is_empty() && to_answer.around.is_empty()),
            to_answer,
            codes: HashMap::new(),
            last_error: None,
            answers: Vec::new(),
            earlier_tests: 0,
            changed_inside: None,
        }
    }

    /// Reads a function, and gives the variable with its result too. `finds_given` is for
    /// [`given_back`]. Gives `None` if the function is far too long.
    fn read(
        about: Setting<'a>,
        constants: &'a HashSet<NodeId>,
        function: Place,
        finds_given: bool,
    ) -> Option<(Self, Var)> {
        Builder::new(about, constants, function, finds_given).run()
    }

    fn run(mut self) -> Option<(Self, Var)> {
        let (result, last) = (self.new_value(), self.new_block());
        self.exits.push(Exit {
            leave: last,
            result,
        });
        self.read_code(self.function, After::Leaves, None);
        self.current = last;
        if let Kind::Function { .. } = self.tree.kind(self.function) {
            self.run_late(0);
        }
        self.go(END, None);
        (!self.is_full()).then_some((self, result))
    }
}

/// The number of the block where the function ends, until they are sorted.
const END: usize = 1;

/// Where a `return` or a `?` goes.
#[derive(Clone, Copy)]
struct Exit {
    /// The block after the function, closure or `async` block.
    leave: usize,
    result: Var,
}

struct Builder<'a> {
    about: Setting<'a>,
    project: &'a Project,
    /// The uses of constants that a source is in.
    constants: &'a HashSet<NodeId>,
    file_id: FileId,
    file: &'a File,
    tree: &'a Tree,
    /// The function itself.
    function: NodeId,
    steps: Vec<Step>,
    vars: Vec<Variable>,
    notes: Vec<Note>,
    /// The variables with a name.
    known: HashMap<VariableId, Var>,
    blocks: Vec<Block>,
    current: usize,
    /// The function and the closures that we are in, from the outside in.
    exits: Vec<Exit>,
    /// The closures a variable can be, as in `let f = |x| x + 1`. Empty while we
    /// are in one of them.
    closures: HashMap<Var, Vec<NodeId>>,
    /// The functions a variable can be, as in `let run = sqlx::query`.
    functions: HashMap<Var, Vec<NodeId>>,
    /// The variables that can also hold something else, which we cannot read.
    unclear: HashSet<Var>,
    /// The code that gives a reference to write with, such as `&mut name`.
    lent: HashSet<NodeId>,
    /// The code that gives an item of a list or a part of one, such as `list[0].name`.
    items: HashSet<NodeId>,
    /// Code that may run after what comes below it. `None` while we put that code
    /// where it is run.
    late: Option<Vec<Late>>,
    /// How many values there are in all steps.
    values: usize,
    is_cut: bool,
    /// Blocks that are no code of their own, see [`Builder::skip_empty_blocks`].
    on_the_way: HashSet<usize>,
    /// See [`Graph::keeps_fields`].
    same_fields: HashSet<NodeId>,
    /// See [`Graph::inputs_of_closures`].
    inputs_of_closures: HashMap<StepId, Handed>,
    /// Whether this only is to find out what the function gives back.
    finds_given: bool,
    /// For each call of the project's own functions, what these give back, if we know it.
    given: HashMap<NodeId, Vec<Given>>,
    /// The calls that give something that is no part of what they get.
    gives_new: HashSet<NodeId>,
    /// Those that are done are taken out.
    to_answer: Answers,
    /// Whether there were some at the start.
    has_answers: bool,
    /// See [`Graph::answers`].
    answers: Vec<(usize, bool)>,
    /// How many questions we are in that the function asked before. See [`Builder::earlier_test`].
    earlier_tests: usize,
    /// See [`changed_inside`](questions::changed_inside). Most functions do not need it.
    changed_inside: Option<HashSet<VariableId>>,
    /// The steps of the closures and the other code that we read here, because one can run at
    /// several places. The second part is whether this is only a question.
    codes: HashMap<(NodeId, bool), Option<Rc<Code>>>,
    /// The last error that a pattern took out of a result.
    last_error: Option<LastError>,
}

/// In `Err(Error { path, code })`, the error is only taken out once, for both names.
struct LastError {
    block: usize,
    /// The pattern, or the `let` around it.
    by: NodeId,
    result: Value,
    error: Value,
}

const FIXED: Value = Value::Fixed(None);

impl<'a> Builder<'a> {
    // Blocks and steps

    fn text(&self, span: Span) -> &'a str {
        self.tree.text(span)
    }

    /// The last name of what some code calls.
    fn name_of(&self, node: NodeId) -> Option<&'a str> {
        let name = self.tree.kind(self.tree.name_node(node)).name();
        name.map(|name| self.text(name))
    }

    fn new_block(&mut self) -> usize {
        self.blocks.push(Block::default());
        self.blocks.len() - 1
    }

    /// Adds an arrow from the current block.
    fn go(&mut self, to: usize, test: Option<Test>) {
        self.blocks[self.current].next.push(Arrow { to, test });
    }

    /// Goes to a new block, which only starts here.
    fn split(&mut self, test: Option<Test>) {
        let next = self.new_block();
        self.go(next, test);
        self.current = next;
    }

    fn step(&mut self, node: NodeId, action: Action) -> StepId {
        self.values += match &action {
            Action::Set(_, from) => from.len(),
            Action::Make(_, parts) => parts.len(),
            Action::Call(call) => call.args.len() + call.changes.len() + call.shared.len(),
            _ => 0,
        };
        let id = StepId(self.steps.len() as u32);
        self.steps.push(Step { node, action });
        self.blocks[self.current].steps.push(id);
        id
    }

    /// Whether there is too much for another copy of a closure.
    fn is_full_of_copies(&mut self) -> bool {
        let is_full = self.steps.len() > MAX_WITH_COPIES
            || self.blocks.len() > MAX_WITH_COPIES
            || self.values > MAX_VALUES_WITH_COPIES;
        self.is_cut |= is_full;
        is_full
    }

    /// Whether there is too much to go on.
    fn is_full(&self) -> bool {
        self.steps.len() > MAX_STEPS || self.blocks.len() > MAX_STEPS
    }

    fn set(&mut self, node: NodeId, var: Var, from: Vec<Value>) {
        for &value in &from {
            self.point(var, Path::WHOLE, value);
        }
        self.step(node, Action::Set(var, from));
    }

    fn add(&mut self, node: NodeId, var: Var, from: Value) {
        self.point(var, Path::WHOLE, from);
        self.step(node, Action::Add(var, Path::WHOLE, from));
    }

    // Variables

    fn new_var(&mut self, is_named: bool) -> Var {
        self.vars.push(Variable {
            is_named,
            call: None,
            is_seen_by_caller: false,
            is_own_copy: false,
        });
        self.notes.push(Note::default());
        Var(self.vars.len() as u32 - 1)
    }

    /// A value that has no name.
    fn new_value(&mut self) -> Var {
        self.new_var(false)
    }

    fn note(&mut self, var: Var) -> &mut Note {
        &mut self.notes[var.0 as usize]
    }

    fn named(&mut self, id: VariableId) -> Var {
        if let Some(&var) = self.known.get(&id) {
            return var;
        }
        // `#[cfg(unix)] let a = 1;` may or may not replace an older `a`.
        let first = self.file.names.first_version(id);
        let var = match self.known.get(&first) {
            Some(&var) => var,
            None => self.new_var(true),
        };
        self.known.insert(first, var);
        self.known.insert(id, var);
        let node = self.file.names.created_at(id);
        if let Kind::Binding { mutable, .. } = self.tree.kind(node) {
            self.note(var).is_mutable |= *mutable;
        }
        var
    }

    /// Makes a value from others.
    fn made_of(&mut self, node: NodeId, parts: Vec<Value>) -> Value {
        if parts.iter().all(|part| matches!(part, Value::Fixed(_))) {
            return FIXED;
        }
        let var = self.new_value();
        self.set(node, var, parts);
        Value::In(var, node, Path::WHOLE)
    }

    /// The same for something that we cannot tell the parts of, such as `a + b`.
    fn mixed(&mut self, node: NodeId, parts: Vec<Value>) -> Value {
        let parts = parts.into_iter().map(|part| part.part(Path::VAGUE));
        let parts = parts.collect();
        self.made_of(node, parts)
    }

    fn variable(&mut self, node: NodeId) -> Option<Var> {
        let id = self.file.names.variable(node)?;
        Some(self.named(id))
    }

    /// Gives a value a step of its own if a rule asks for this code.
    fn if_picked(&mut self, node: NodeId, value: Value) -> Value {
        if self.about.picked.is_empty() {
            return value;
        }
        match self.about.picked.get(&self.place(node)) {
            Some(false) => self.picked(node, value, About::Value),
            Some(true) => {
                let value = self.picked(node, value, About::Source);
                self.picked(node, value, About::Value)
            }
            None => value,
        }
    }

    /// The value of a constant that a source is in, as if a function without inputs gave it.
    fn constant(&mut self, node: NodeId) -> Value {
        self.ask_about(node, Vec::new(), About::Run)
    }

    fn picked(&mut self, node: NodeId, value: Value, about: About) -> Value {
        let picked = self.ask_about(node, vec![value], about);
        if let Value::In(to, ..) = picked {
            let targets = self.targets(value);
            self.point_to(to, targets);
            self.note(to).owner = self.owner_of(value);
        }
        picked
    }

    /// Adds a call that nobody wrote, mostly because a rule asks for some code.
    fn ask_about(&mut self, node: NodeId, args: Vec<Value>, about: About) -> Value {
        let to = self.new_value();
        let call = Action::Call(Call {
            about,
            to,
            args,
            closures: Vec::new(),
            itself: Vec::new(),
            is_unclear: false,
            changes: Vec::new(),
            shared: Vec::new(),
            functions: Vec::new(),
        });
        let step = self.step(node, call);
        self.vars[to.0 as usize].call = Some(step);
        Value::In(to, node, Path::WHOLE)
    }

    fn place(&self, node: NodeId) -> Place {
        Place {
            file: self.file_id,
            node,
        }
    }

    // The end

    /// Leaves out blocks that never run or have nothing in them, and numbers the others so that a
    /// block comes before those it leads to, except in a loop.
    fn finish(mut self, result: Var) -> Graph {
        self.skip_empty_blocks();
        let mut order = Vec::new();
        let mut seen = vec![false; self.blocks.len()];
        seen[0] = true;
        let mut work = vec![(0, 0)];
        while let Some((block, arrow)) = work.pop() {
            match self.blocks[block].next.get(arrow) {
                Some(next) => {
                    work.push((block, arrow + 1));
                    if !std::mem::replace(&mut seen[next.to], true) {
                        work.push((next.to, 0));
                    }
                }
                None => order.push(block),
            }
        }
        order.reverse();
        let mut numbers = vec![0; self.blocks.len()];
        for (new, &old) in order.iter().enumerate() {
            numbers[old] = new;
        }
        let mut blocks = self.blocks;
        let sorted = order.into_iter().map(|old| {
            let mut block = std::mem::take(&mut blocks[old]);
            for arrow in &mut block.next {
                arrow.to = numbers[arrow.to];
            }
            block
        });
        Graph {
            blocks: sorted.collect(),
            result,
            end: seen[END].then_some(numbers[END]),
            keeps_fields: self.same_fields,
            inputs_of_closures: self.inputs_of_closures,
            answers: {
                let answers = self.answers.into_iter().filter(|&(block, _)| seen[block]);
                answers
                    .map(|(block, is_yes)| (numbers[block], is_yes))
                    .collect()
            },
            is_cut: self.is_cut,
            steps: self.steps,
            vars: self.vars,
        }
    }

    /// Lets an arrow skip a block that has nothing in it, and is only there for what a condition
    /// says, or for the error of `x?`.
    ///
    /// The empty `else` of an `if` stays. It comes after the code of the `if`, so if data can get
    /// somewhere with and without that code, a route shows the way through it.
    fn skip_empty_blocks(&mut self) {
        let has_answer: HashSet<usize> = self.answers.iter().map(|&(block, _)| block).collect();
        let only_goes_on = |block: usize| match &self.blocks[block] {
            Block { steps, next }
                if steps.is_empty()
                    && self.on_the_way.contains(&block)
                    && !has_answer.contains(&block) =>
            {
                match next[..] {
                    [Arrow { to, test: None }] => Some(to),
                    _ => None,
                }
            }
            _ => None,
        };
        let mut ends: Vec<Option<usize>> = vec![None; self.blocks.len()];
        // The last block that started a way through each one. In `loop {}`, one leads to itself.
        let mut came_from: Vec<Option<usize>> = vec![None; self.blocks.len()];
        for block in 0..self.blocks.len() {
            let mut way = Vec::new();
            let mut at = block;
            let end = loop {
                match (ends[at], only_goes_on(at)) {
                    (Some(end), _) => break end,
                    (None, Some(next)) if came_from[at].replace(block) != Some(block) => {
                        way.push(at);
                        at = next;
                    }
                    _ => break at,
                }
            };
            way.into_iter().for_each(|block| ends[block] = Some(end));
        }
        for arrow in self.blocks.iter_mut().flat_map(|block| &mut block.next) {
            arrow.to = ends[arrow.to].unwrap_or(arrow.to);
        }
    }
}

#[cfg(test)]
mod by_hand;

#[cfg(test)]
mod tests {
    use zeroday_ast::Project;

    use super::*;

    /// The graph of the first function, with one text for each block.
    fn blocks(code: &str) -> Vec<String> {
        let tree = zeroday_rust::read(code.to_owned());
        let project = Project::new(
            vec![("src/lib.rs".to_owned(), tree)],
            Vec::new(),
            zeroday_libraries::known(),
        );
        let (id, file) = project.files().next().unwrap();
        let is_function = |id: &NodeId| matches!(file.tree.kind(*id), Kind::Function { .. });
        let function = file.tree.nodes().find(is_function).unwrap();
        let place = Place {
            file: id,
            node: function,
        };
        let fields = Fields::of(&project);
        let about = Setting {
            project: &project,
            fields: &fields,
            shared_types: &SharedTypes::default(),
            errors: None,
            through_fields: false,
            given: &HashMap::new(),
            picked: &HashMap::new(),
            compared: &HashSet::new(),
            may_be_source: &|_| false,
        };
        let graph = Graph::of(about, &HashSet::new(), place).unwrap();
        let text = |node: NodeId| match file.tree.kind(node) {
            Kind::Function { .. } | Kind::Block { .. } => "result",
            _ => file.tree.text(file.tree.node(node).span),
        };
        let block = |block: &Block| {
            let steps = block.steps.iter().map(|&id| text(graph.step(id).node));
            let arrows = block.next.iter().map(|arrow| match arrow.test {
                Some(Test {
                    value: Value::In(_, node, _),
                    yes: Some(yes),
                    ..
                }) => {
                    let not = if yes { "" } else { "not " };
                    format!("{} if {not}{}", arrow.to, text(node))
                }
                _ => arrow.to.to_string(),
            });
            let steps = steps.collect::<Vec<_>>().join(", ");
            format!("{steps} -> {}", arrows.collect::<Vec<_>>().join(", "))
        };
        graph.blocks.iter().map(block).collect()
    }

    #[test]
    fn an_if_has_two_ways() {
        let code = "fn f(a: bool) { if a { go(1); } end() }";
        assert_eq!(
            blocks(code),
            [
                "a: bool -> 2 if not a, 1 if a",
                "go(1) -> 3",
                // The empty `else`.
                " -> 3",
                "end(), result -> 4",
                " -> 5",
                " -> "
            ]
        );
    }

    #[test]
    fn a_question_mark_leaves_the_function() {
        let code = "fn f(x: X) { ask(x)?; end() }";
        assert_eq!(
            blocks(code),
            [
                "x: X, ask(x) -> 2 if not ask(x), 1 if ask(x)",
                "end(), result -> 2",
                " -> 3",
                " -> "
            ]
        );
    }

    #[test]
    fn a_loop_goes_back() {
        let code = "fn f() { loop { if ok() { break; } next(); } end() }";
        assert_eq!(
            blocks(code),
            [
                " -> 1",
                "ok() -> 6 if not ok(), 2 if ok()",
                " -> 3",
                "end(), result -> 4",
                " -> 5",
                " -> ",
                " -> 7",
                "next() -> 1"
            ]
        );
    }

    #[test]
    fn a_return_in_a_closure_only_leaves_the_closure() {
        let code = "fn f() { each(|x| { if x { return; } go(1) }); end() }";
        assert_eq!(
            blocks(code),
            [
                // It can run any number of times.
                "|x| { if x { return; } go(1) } -> 1, 7",
                "x, x, x -> 3 if not x, 2 if x",
                " -> 5",
                " -> 4",
                "go(1), result -> 5",
                " -> 6",
                " -> 1, 7",
                "each(|x| { if x { return; } go(1) }), end(), result -> 8",
                " -> 9",
                " -> "
            ]
        );
    }

    #[test]
    fn a_worker_runs_again_at_the_end() {
        let runs_last = |code: &str| {
            let blocks = blocks(code).join("\n");
            let (before, after) = blocks.split_once("end()").unwrap();
            assert!(before.contains("go(rx)"), "{blocks}");
            after.contains("go(rx)")
        };
        // It can get what is sent later.
        let code = "fn f() { let (tx, rx) = channel(); spawn(|| go(rx)); end(); }";
        assert!(runs_last(code));
        assert!(!runs_last(
            "fn f() { let rx = 1; spawn(|| go(rx)); end(); }"
        ));
    }

    #[test]
    fn code_after_a_return_is_left_out() {
        let code = "fn f() { return; end() }";
        assert_eq!(blocks(code), [" -> 1", " -> 2", " -> "]);
    }

    /// Nothing depends on the answer yet, so there is only one way.
    #[test]
    fn a_no_in_a_variable_is_one_step() {
        let code = "fn f(a: bool) { let b = !a; go(b); }";
        assert_eq!(
            blocks(code),
            [
                "a: bool -> 1",
                "!a, let b = !a;, go(b), result -> 2",
                " -> 3",
                " -> ",
            ]
        );
    }

    /// All arms come right after the value. None of them has an empty block before it.
    #[test]
    fn a_match_goes_to_each_arm() {
        let code = "fn f(a: u8) { match a { 1 => go(1), _ => go(2) } }";
        assert_eq!(
            blocks(code)[..3],
            ["a: u8 -> 2, 1", "go(2), go(2) -> 3", "go(1), go(1) -> 3"]
        );
    }

    /// A list without more items says nothing about what was in it.
    #[test]
    fn the_end_of_a_for_says_nothing() {
        let code = "fn f(a: A) { for b in a { go(b); } end(); }";
        assert_eq!(blocks(code)[1], " -> 3, 2");
    }

    /// The name in a `matches!` gets its value from all of it, which is what a route shows.
    #[test]
    fn a_name_in_a_matches() {
        let code = "fn f(a: Option<u8>) { if matches!(a, Some(n) if n > 1) { go(1); } }";
        assert_eq!(blocks(code)[1], "matches!(a, Some(n) if n > 1) -> 3, 2");
    }

    /// Nobody reads these tuples, so they get no step.
    #[test]
    fn a_tuple_that_is_taken_apart() {
        let code =
            "fn f(a: A) { (b, c) = (c, b); let (Some(d), Some(e)) = (x(), y()) else { return }; }";
        assert_eq!(blocks(code)[0], "a: A, x(), y() -> 2, 1");
    }

    /// Only the call that gets a closure runs it, also if it is in a `Box` or a `Some`.
    #[test]
    fn a_closure_for_a_call_runs_once() {
        for code in [
            "fn f() { run(|| go(1)); }",
            "fn f() { run(Box::new(|| go(1))); }",
            "fn f() { run(Some(|| go(1))); }",
        ] {
            let steps = blocks(code).join(", ");
            assert_eq!(steps.matches("|| go(1) ->").count(), 1, "{code}: {steps}");
        }
    }
}
