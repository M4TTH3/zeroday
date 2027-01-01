//! Cuts a function into simple steps.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::RangeInclusive;

use zeroday_ast::{
    CallFact, Certainty, ExitKind, File, FileId, Guess, InMap, Kind, Literal, NodeId, PackageFact,
    Passes, Place, Project, Span, TUPLE, Tree, Type, TypeFact, VariableId, ends, macro_name,
    only_says_that_it_stopped,
};

use crate::fields::{Fields, Meeting, Path, makes_a_value};
use crate::fixed;
use crate::foreign;
use crate::graph::{
    About, Action, Arrow, Block, Call, Change, Graph, Handed, Step, StepId, Test, Value, Var,
    Variable,
};
use crate::lent::is_lent_to_write;
use crate::letters;
use crate::library;
use crate::shared::SharedTypes;
use crate::shown;
use crate::values;

mod errors;
mod given;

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
        let to_answer = answers_of(&file.tree, function);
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
            late: Some(Vec::new()),
            other_branches: None,
            values: 0,
            is_cut: false,
            same_fields: HashSet::new(),
            inputs_of_closures: HashMap::new(),
            answers_inside: answers_inside(&file.tree, function),
            has_answers: !to_answer.is_empty(),
            to_answer,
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
        let tree = &about.project.file(function.file).tree;
        let mut builder = Builder::new(about, constants, function, finds_given);
        let function = function.node;
        let result = builder.new_value();
        if let Kind::Function { params, body, .. } = tree.kind(function) {
            // After `#[cfg(unix)] a: A`, an input can have two numbers.
            let mut conditional = 0;
            for (number, &param) in params.iter().enumerate() {
                builder.input(param, number - conditional..=number);
                conditional += usize::from(tree.is_conditional(param));
            }
            let last = builder.new_block();
            builder.exits.push(Exit {
                label: None,
                is_function: true,
                leave: last,
                again: None,
                result,
            });
            if let Some(body) = body {
                let value = builder.value(*body);
                builder.set(function, result, vec![value]);
            }
            builder.go(last, None);
            builder.current = last;
            builder.run_late(0);
            builder.go(END, None);
        }
        if let Kind::Global {
            value: Some(value), ..
        } = tree.kind(function)
        {
            let value = builder.value(*value);
            builder.set(function, result, vec![value]);
            builder.go(END, None);
        }
        (!builder.is_full()).then_some((builder, result))
    }
}

/// The number of the block where the function ends, until they are sorted.
const END: usize = 1;

/// What only the builder needs to know about a variable.
#[derive(Clone, Default)]
struct Note {
    /// Whether it is declared with `mut`.
    is_mutable: bool,
    /// Whether it changes without `mut`, like a `Mutex`.
    is_shared: bool,
    /// Whether it is an input that the caller still has, such as
    /// `list: &mut Vec<u8>`.
    belongs_to_caller: bool,
    /// What it points to, as in `let r = &mut name`.
    targets: Vec<Link>,
    /// What it may be a part of, as in `let first = list.get_mut(0)`.
    owner: Option<Link>,
}

/// Another place that changes with a variable, or with a part of it. After
/// `let w = Worker { list: &mut user.names }`, that is so for `w.list` and
/// `user.names`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Link {
    /// The part of the variable.
    at: Path,
    /// The other variable, and the part of that.
    to: Var,
    part: Path,
    /// Whether it is only one of several there, such as `names[0]`. The others stay as they
    /// are if somebody writes to it.
    is_an_item: bool,
    /// Whether it is a field such as an `Arc<DashMap>`, which others can have too. That only
    /// changes when something writes into the map, and not in each call that gets it.
    is_shared: bool,
}

impl Link {
    /// Both are the same as a whole.
    fn whole(to: Var) -> Self {
        Link {
            at: Path::WHOLE,
            to,
            part: Path::WHOLE,
            is_an_item: false,
            is_shared: false,
        }
    }

    /// The same for somebody who only has a part of the variable.
    fn read(self, part: Path, fields: &Fields) -> Option<Link> {
        match fields.meet(self.at, part) {
            Meeting::Apart => None,
            Meeting::Together(rest, beyond) => Some(Link {
                at: rest.all_of_it(),
                part: self.part.then(beyond),
                ..self
            }),
        }
    }

    /// The same for a value that has this one at some place.
    fn inside(self, place: Path) -> Self {
        Link {
            at: place.then(self.at).all_of_it(),
            ..self
        }
    }

    /// The same for something that is made of it, but can look different.
    fn vague(self) -> Self {
        Link {
            at: Path::WHOLE,
            part: self.part.then(Path::VAGUE),
            ..self
        }
    }
}

/// Something that `break`, `continue`, `return` or `?` can leave.
struct Exit<'a> {
    label: Option<&'a str>,
    /// Whether it is a function, closure or `async` block, and not a loop.
    is_function: bool,
    /// The block after it.
    leave: usize,
    /// Where `continue` goes. `None` if it is not a loop.
    again: Option<usize>,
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
    exits: Vec<Exit<'a>>,
    /// The closures a variable can be, as in `let f = |x| x + 1`. Empty while we
    /// are in one of them.
    closures: HashMap<Var, Vec<NodeId>>,
    /// The functions a variable can be, as in `let run = sqlx::query`.
    functions: HashMap<Var, Vec<NodeId>>,
    /// The variables that can also hold something else, which we cannot read.
    unclear: HashSet<Var>,
    /// Code that may run after what comes below it. `None` while we put that code
    /// where it is run.
    late: Option<Vec<Late<'a>>>,
    /// Where the branches of a `select!` start, until we know what this one waits for.
    other_branches: Option<usize>,
    /// How many values there are in all steps.
    values: usize,
    is_cut: bool,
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
    /// See [`answers_of`]. Those that are done are taken out.
    to_answer: HashSet<NodeId>,
    /// Whether there were some at the start.
    has_answers: bool,
    /// Whether the yes or no is in an `Ok(..)`.
    answers_inside: bool,
    /// See [`Graph::answers`].
    answers: Vec<(usize, bool)>,
    /// How many times we are in [`Builder::earlier_test`].
    earlier_tests: usize,
    /// See [`changed_inside`]. Most functions do not need it.
    changed_inside: Option<HashSet<VariableId>>,
}

/// Code that a function starts, and that shares a value with what comes after it.
/// In `spawn(async { rx.recv() }); tx.send(name);` that is the `async` block.
#[derive(Clone)]
enum Late<'a> {
    /// The block, and what is in it.
    Async(NodeId, &'a [NodeId]),
    /// A closure, what it gets, and the call that gets it, with the number of the argument.
    Closure(NodeId, Value, (NodeId, usize)),
    /// The call of an `async` function, as in `spawn(work(rx))`.
    Call(NodeId),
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

    /// Leaves for good. What comes after this is never reached from here.
    fn leave(&mut self, to: Option<usize>) {
        if let Some(to) = to {
            self.go(to, None);
        }
        self.current = self.new_block();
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
        let is_full = self.steps.len() > MAX_WITH_COPIES || self.values > MAX_VALUES_WITH_COPIES;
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
        let node = self.file.names.created_at(id);
        // `#[cfg(unix)] let a = 1;` may or may not replace an older `a`.
        let var = match self.file.names.otherwise(id) {
            Some(old) => self.named(old),
            None => self.new_var(true),
        };
        self.known.insert(id, var);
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

    /// Makes a struct or a tuple from its parts.
    fn make(&mut self, node: NodeId, parts: Vec<(Path, Value)>) -> Value {
        if parts
            .iter()
            .all(|(_, part)| matches!(part, Value::Fixed(_)))
        {
            return FIXED;
        }
        let var = self.new_value();
        for &(at, value) in &parts {
            self.point(var, at, value);
        }
        self.step(node, Action::Make(var, parts));
        Value::In(var, node, Path::WHOLE)
    }

    /// Whether a value turns into something else by itself, as a type with a `Deref` or
    /// `Future` of your own does.
    fn is_changing(&self, node: NodeId) -> bool {
        self.about.fields.has_changing_types() && {
            let place = Place {
                file: self.file_id,
                node,
            };
            let ty = self.project.type_of(place);
            ty.is_some_and(|ty| {
                ty.with_target()
                    .any(|ty| self.about.fields.is_changing(&ty.name))
            })
        }
    }

    /// Whether a value has one of the project's own types.
    fn is_own_type(&self, node: NodeId) -> bool {
        let ty = self.project.type_of(self.place(node));
        ty.is_some_and(|ty| self.project.is_own(&ty.name))
    }

    /// Whether the result of a call has the same fields as what goes in, as in
    /// `pair.clone()` or `Some(pair)`.
    fn keeps_fields(&self, call: NodeId) -> bool {
        match *self.tree.kind(call) {
            Kind::MethodCall {
                receiver,
                method,
                ref args,
                ..
            } => {
                let name = self.text(method);
                let effect = self.project.libraries().named_with(name, args.len() + 1);
                let runs = || effect.is(CallFact::Runs) && !self.is_own_type(receiver);
                let gives_an_item = || {
                    effect.is(CallFact::Item)
                        && match args[..] {
                            [index] => self.is_in_a_list(receiver, index),
                            _ => self.has_items(receiver),
                        }
                };
                // `pin_project` makes these for a type.
                let is_pinned = || {
                    matches!(name, "project" | "project_ref") && !self.project.calls().has_own(name)
                };
                (effect.is(CallFact::SameFields)
                    || self.gives_the_inside(receiver, name)
                    || effect.is(CallFact::WholeItem)
                    || runs()
                    || gives_an_item()
                    || is_pinned())
                    && !foreign::can_be_added(self.project, self.place(call))
                    && !(name == "collect" && self.can_be_collected(call))
                    && !self.is_changing(receiver)
            }
            Kind::Call { callee, ref args } => {
                let names = self.file.names.globals(callee);
                let moves = |name: &String| library::moves_a_value(self.project.libraries(), name);
                self.is_wrapper(callee)
                    || self.runs(callee, args)
                    || !names.is_empty() && names.iter().all(moves)
            }
            Kind::Macro { path, .. } => {
                let name = macro_name(self.project, self.file, path);
                matches!(name, Some("dbg" | "pin" | "vec"))
            }
            _ => false,
        }
    }

    /// Where the value is that a method of a map gives, as in `map.get(&id)`. After an `entry(id)`,
    /// the `or_default()` gives the same one.
    fn value_in_a_map(&self, call: NodeId) -> Option<Path> {
        let Kind::MethodCall {
            receiver,
            method,
            ref args,
            ..
        } = *self.tree.kind(call)
        else {
            return None;
        };
        let (name, of) = (self.text(method), self.place(receiver));
        if self.project.effect_of(name).is(CallFact::OnlyValue) {
            return Some(Path::WHOLE);
        }
        match library::in_map_at(self.project, of, name, args.len())?.0 {
            InMap::Entry | InMap::Values => Some(self.about.fields.in_tuple(1, 2)),
            _ => None,
        }
    }

    /// Whether a method or a field gives the `App` in a type of a library, as `state.inner()` and
    /// `state.0` do for a `State<App>`. In `Arc<App>`, it is one of the `App`.
    fn gives_the_inside(&self, of: NodeId, way: &str) -> bool {
        // It takes time to find a type.
        self.project.libraries().opened_by(way).is_some() && {
            let ty = self.project.type_of(self.place(of));
            let is_it = |ty: &Type| {
                library::gives_the_inside(self.project.libraries(), &ty.name, way)
                    && !self.project.is_own(&ty.name)
            };
            ty.is_some_and(|ty| ty.with_target().any(is_it))
        }
    }

    /// Whether a value is a list, where all items have the same fields.
    fn has_items(&self, node: NodeId) -> bool {
        let ty = self.project.type_of(self.place(node));
        ty.is_some_and(|ty| {
            let mut names = ty.with_target().map(|ty| ty.name.rsplit("::").next());
            names.any(|last| last.is_some_and(|name| self.project.type_is(name, TypeFact::List)))
        })
    }

    /// Whether the error of a `Result` surely has none of the data that we follow. That is so
    /// for one of your own types, and for what your own function gives. An error is a message
    /// to us, so nothing in there counts as data. If a rule asks for the result itself, the
    /// error is a part of that.
    ///
    /// `depth` is how many `Ok(..)` are around the error, so 1 for `Ok(Err(error))`.
    fn has_harmless_error(&self, result: NodeId, depth: usize) -> bool {
        /// Real code needs a few.
        const MAX_STEPS: usize = 20;

        let ty = self.result_type(result, depth);
        let error = ty.as_ref().and_then(|ty| ty.args.get(1));
        let is_own_error = error.is_some_and(|error| {
            self.project.is_own(&error.name) || only_says_that_it_stopped(&error.name)
        });
        let mut node = result;
        for _ in 0..MAX_STEPS {
            let place = self.place(node);
            if self.about.picked.contains_key(&place) || (self.about.may_be_source)(place) {
                return false;
            }
            node = match self.tree.kind(node) {
                Kind::Borrow { value, .. } | Kind::Await { value } => *value,
                Kind::MethodCall { receiver, .. }
                    if matches!(
                        self.name_of(node),
                        Some("as_mut" | "as_ref" | "inspect" | "inspect_err")
                    ) =>
                {
                    *receiver
                }
                Kind::Call { .. } | Kind::MethodCall { .. } => {
                    let calls = self.project.calls();
                    return is_own_error || !calls.named_targets(self.project, place).is_empty();
                }
                Kind::Path { .. } => match self.only_value_of(node) {
                    Some(value) => value,
                    None => return is_own_error,
                },
                _ => return is_own_error,
            };
        }
        false
    }

    /// The value of a variable that never gets another one.
    fn only_value_of(&self, name: NodeId) -> Option<NodeId> {
        let variable = self.file.names.variable(name)?;
        let binding = self.file.names.created_at(variable);
        if self.file.names.otherwise(variable).is_some() {
            return None;
        }
        let is_fixed = matches!(
            self.tree.kind(binding),
            Kind::Binding { mutable: false, .. }
        );
        match *self.tree.kind(self.tree.node(binding).parent?) {
            Kind::Let { pattern, value, .. } if is_fixed && pattern == binding => value,
            _ => None,
        }
    }

    /// Whether `items[index]` is about a list, and not about a map. A map is asked with a
    /// `&key`, and only gives the second part of a pair.
    fn is_in_a_list(&self, items: NodeId, index: NodeId) -> bool {
        let is_number = |id: &NodeId| match self.tree.kind(*id) {
            Kind::Literal(Literal::Number) => true,
            // `items[1..count]`
            Kind::Other { name, .. } => *name == "range",
            _ => false,
        };
        let is_map = || {
            let ty = self.project.type_of(self.place(items));
            ty.is_some_and(|ty| ty.with_target().any(|ty| ty.name.ends_with("Map")))
        };
        match is_number(&index) {
            true => !is_map(),
            false => self.has_items(items),
        }
    }

    /// Whether `collect` can make a type of yours, which has the items somewhere in it.
    fn can_be_collected(&self, call: NodeId) -> bool {
        let is_one = |ty: &str| {
            let defined = self.project.defined(&format!("{ty}::from_iter"));
            !defined.is_empty()
        };
        let all = self.project.calls().with_last_name("from_iter");
        !all.is_empty() && {
            let ty = self.project.type_of(self.place(call));
            ty.is_none_or(|ty| ty.with_parts().any(|ty| is_one(&ty.name)))
        }
    }

    /// The part that some code writes to. The type can tell which others are apart from
    /// it. `code` is what reads it.
    fn typed(&self, code: NodeId, part: Path) -> Path {
        let mut fields = Vec::new();
        let mut node = code;
        loop {
            node = match self.tree.kind(node) {
                Kind::Field { of, name } => {
                    if !self.gives_the_inside(*of, self.text(*name)) {
                        fields.push((*of, self.text(*name)));
                    }
                    *of
                }
                Kind::Borrow { value, .. }
                | Kind::Await { value }
                | Kind::Cast { value, .. }
                | Kind::OrReturn { value }
                | Kind::Unary { value, .. } => *value,
                _ => break,
            };
        }
        let is_unsure = fields
            .iter()
            .any(|(_, name)| self.about.fields.is_unsure(name));
        if part.is_vague() || fields.len() > part.parts().len() || !is_unsure {
            return part;
        }
        let parts = fields.iter().rev().flat_map(|&(of, name)| {
            let place = Place {
                file: self.file_id,
                node: of,
            };
            let ty = self.project.type_of(place);
            let types = ty.iter().flat_map(|ty| ty.with_target()).map(|ty| &ty.name);
            self.about.fields.part_of(types, name).parts().to_vec()
        });
        let parts: Vec<_> = parts.collect();
        part.ending_with(&parts)
    }

    /// Whether some code is `&mut name`, also as a pointer.
    fn is_borrowed(&self, code: NodeId) -> bool {
        match self.tree.kind(code) {
            Kind::Cast { value, .. } => self.is_borrowed(*value),
            Kind::Borrow { mutable, .. } => *mutable,
            _ => false,
        }
    }

    /// What a value lets others change, such as `name` for `&mut name`.
    fn targets(&self, value: Value) -> Vec<Link> {
        let Value::In(var, node, part) = value else {
            return Vec::new();
        };
        let own = || Link {
            part: self.typed(node, part),
            is_an_item: self.is_an_item(node),
            ..Link::whole(var)
        };
        if self.is_borrowed(node) {
            return vec![own()];
        }
        let note = &self.notes[var.0 as usize];
        let targets = note.targets.iter();
        let targets = targets.filter_map(|link| link.read(part, self.about.fields));
        let is_shared = !note.is_shared && self.can_change_inside(node);
        let itself = (note.is_shared || is_shared).then(|| Link { is_shared, ..own() });
        targets.chain(itself).collect()
    }

    /// The input or variable that a value without `&mut` is a reference to.
    fn owner_of(&self, value: Value) -> Option<Link> {
        let Value::In(var, node, part) = value else {
            return None;
        };
        let note = &self.notes[var.0 as usize];
        let owner = note
            .owner
            .and_then(|link| link.read(part, self.about.fields));
        let own = || Link {
            part: self.typed(node, part),
            is_an_item: self.is_an_item(node),
            ..Link::whole(var)
        };
        owner.or_else(|| note.belongs_to_caller.then(own))
    }

    /// Whether a value is made of others that are moved into it, as in
    /// `Worker { rx }` and `Worker::new(rx)`.
    fn takes_in(&self, node: NodeId) -> bool {
        match self.tree.kind(node) {
            Kind::New { .. } => true,
            Kind::Call { callee, args } => {
                let is_type = match self.tree.kind(*callee) {
                    Kind::Path { segments, .. } => segments
                        .iter()
                        .rev()
                        .nth(1)
                        .is_some_and(|&ty| self.text(ty).starts_with(char::is_uppercase)),
                    _ => false,
                };
                let is_lent = |&arg: &NodeId| matches!(self.tree.kind(arg), Kind::Borrow { .. });
                is_type && !args.iter().any(is_lent)
            }
            _ => false,
        }
    }

    /// Notes that a variable now has a value in it, so writing to it can change more.
    /// `at` says which part of it that is.
    fn point(&mut self, var: Var, at: Path, value: Value) {
        let targets = self.link_part(var, at, value);
        let Value::In(from, node, _) = value else {
            return;
        };
        // After `let b = a.clone()` for an `Arc<Mutex<A>>`, both are the same. After
        // `let b = Worker { a }`, what goes into `a` also gets into `b`.
        if self
            .name_of(node)
            .is_some_and(|name| self.project.effect_of(name).is(CallFact::SamePlace))
            || self.takes_in(node)
        {
            for target in targets {
                if target.is_shared || self.note(target.to).is_shared {
                    let back = Link {
                        at: target.part.all_of_it(),
                        to: var,
                        part: at.then(target.at),
                        is_an_item: false,
                        is_shared: target.is_shared,
                    };
                    self.point_to(target.to, vec![back]);
                }
            }
        }
        // `let mut copy = list.name()` can be changed without changing `list`.
        let is_copy = self.vars[var.0 as usize].is_named
            && self.note(var).is_mutable
            && !self.is_a_part(value);
        if from != var && !is_copy {
            let owner = self.owner_of(value);
            let owner = owner.filter(|owner| owner.to != var).map(|owner| Link {
                at: at.then(owner.at).all_of_it(),
                ..owner
            });
            let own = &mut self.note(var).owner;
            *own = owner.or(*own);
        }
    }

    /// Whether a value is still in what it came from, and not a copy.
    fn is_a_part(&self, value: Value) -> bool {
        let Value::In(_, mut node, _) = value else {
            return false;
        };
        let mut has_method = false;
        loop {
            node = match self.tree.kind(node) {
                Kind::MethodCall {
                    receiver, method, ..
                } => {
                    let name = self.text(*method);
                    if library::gives_a_part(self.project.libraries(), name)
                        || self.about.shared_types.lends(name)
                    {
                        return true;
                    }
                    if !self.project.effect_of(name).is(CallFact::SameParts) {
                        return false;
                    }
                    has_method = true;
                    *receiver
                }
                Kind::Borrow { value, .. }
                | Kind::OrReturn { value }
                | Kind::Await { value }
                | Kind::Cast { value, .. }
                | Kind::Unary { value, .. } => *value,
                _ => return !has_method,
            };
        }
    }

    /// Links a part of a variable to what its new value can point to, and gives that.
    fn link_part(&mut self, var: Var, at: Path, value: Value) -> Vec<Link> {
        let targets = self.targets(value);
        let links = targets.iter().map(|link| link.inside(at));
        self.point_to(var, links.collect());
        targets
    }

    fn point_to(&mut self, var: Var, targets: Vec<Link>) {
        for target in targets {
            let known = &mut self.notes[var.0 as usize].targets;
            if target.to == var || known.contains(&target) {
                continue;
            }
            match known.len() < MAX_TARGETS {
                true => known.push(target),
                false => self.is_cut = true,
            }
        }
    }

    /// Notes that the variables in the pattern of a `for` only are an item of the list.
    fn is_one_of_several(&mut self, pattern: NodeId) {
        let inside = self.tree.inside(pattern);
        let vars: Vec<Var> = inside.filter_map(|id| self.variable(id)).collect();
        for var in vars {
            let note = self.note(var);
            for link in note.targets.iter_mut().chain(&mut note.owner) {
                link.is_an_item = true;
            }
        }
    }

    /// Whether this is the `..` in `list[..]`.
    fn is_all_of_it(&self, index: NodeId) -> bool {
        self.text(self.tree.node(index).span) == ".."
    }

    /// Whether some code is an item of a list, or a part of one.
    fn is_an_item(&self, mut node: NodeId) -> bool {
        loop {
            node = match self.tree.kind(node) {
                Kind::Index { of, index } if self.is_all_of_it(*index) => *of,
                Kind::Index { .. } => return true,
                Kind::Borrow { value, .. }
                | Kind::Cast { value, .. }
                | Kind::Unary { value, .. }
                | Kind::Field { of: value, .. } => *value,
                _ => return false,
            };
        }
    }

    /// The variables that change if somebody writes to a value, each with the part that
    /// does.
    fn behind(&mut self, value: Value, is_borrowed: bool) -> Vec<Link> {
        let Value::In(var, node, part) = value else {
            return Vec::new();
        };
        let part = self.typed(node, part);
        let is_input = self.notes[var.0 as usize].belongs_to_caller;
        let note = self.note(var);
        let is_direct = is_borrowed || is_input || note.is_mutable || note.is_shared;
        let first = Link {
            part,
            is_an_item: self.is_an_item(node),
            ..Link::whole(var)
        };
        let mut found: Vec<Link> = is_direct.then_some(first).into_iter().collect();
        let mut seen = HashSet::from([(first.at, var, part)]);
        let mut todo = vec![first];
        while let Some(before) = todo.pop() {
            let note = &self.notes[before.to.0 as usize];
            let links = note.targets.iter().chain(&note.owner);
            for link in links.filter_map(|link| link.read(before.part, self.about.fields)) {
                if found.len() == MAX_TARGETS {
                    self.is_cut = true;
                    return found;
                }
                let at = before.at.then(link.at).all_of_it();
                if seen.insert((at, link.to, link.part)) {
                    let next = Link {
                        at,
                        is_an_item: before.is_an_item || link.is_an_item,
                        is_shared: before.is_shared || link.is_shared,
                        ..link
                    };
                    found.push(next);
                    todo.push(next);
                }
            }
        }
        found
    }

    /// What a call can change through one of its arguments. A part can be vague, as for
    /// `user.name_mut()`. Then the whole user gets what is written there.
    ///
    /// `writes` says that the call writes into something like a `DashMap`.
    fn changes(
        &mut self,
        argument: usize,
        value: Value,
        is_borrowed: bool,
        writes: bool,
    ) -> Vec<Change> {
        let behind = self.behind(value, is_borrowed).into_iter();
        let behind = behind.filter(|link| writes || !link.is_shared);
        let changes = behind.map(|link| Change {
            argument,
            at: link.at,
            var: link.to,
            part: link.part,
            is_everything: !link.part.is_vague() && !link.is_an_item,
        });
        changes.collect()
    }

    // Inputs and patterns

    fn input(&mut self, param: NodeId, numbers: RangeInclusive<usize>) {
        let Kind::Param { pattern, .. } = *self.tree.kind(param) else {
            return;
        };
        let var = match self.tree.kind(pattern) {
            Kind::Binding { inner: None, .. } => self.variable(pattern),
            _ => None,
        };
        let input = var.unwrap_or_else(|| self.new_value());
        let belongs_to_caller = self.belongs_to_caller(param);
        self.note(input).belongs_to_caller = belongs_to_caller;
        if self.finds_given {
            self.mark_input(input, param);
        }
        let value = var.map_or(param, |_| pattern);
        self.vars[input.0 as usize].is_seen_by_caller =
            belongs_to_caller || self.can_change_inside(value);
        self.vars[input.0 as usize].is_own_copy =
            matches!(self.tree.kind(pattern), Kind::Binding { mutable: true, .. });
        let is_sure = numbers.start() == numbers.end();
        for number in numbers {
            self.step(param, Action::Input(input, number));
        }
        if !is_sure {
            // It is not known to be `true` or `false`.
            self.step(param, Action::Add(input, Path::WHOLE, FIXED));
        }
        if var.is_none() {
            self.bind(param, pattern, Value::In(input, param, Path::WHOLE));
        }
    }

    /// Whether a value is something like a map that others have too, and not only a struct with
    /// one in it.
    fn is_shared_itself(&self, value: NodeId) -> bool {
        let shared_types = self.about.shared_types;
        shared_types.is_one(self.project, self.place(value)) == Some(true)
    }

    /// Whether a value has something like a `Mutex` in it.
    fn can_change_inside(&self, value: NodeId) -> bool {
        let place = Place {
            file: self.file_id,
            node: value,
        };
        self.about.shared_types.has(self.project, place)
    }

    /// Whether a call writes into something like a `RefCell` or a `DashMap`, as in
    /// `self.names.insert(name)`. That needs no `mut`.
    fn writes_into_a_shared_one(&self, call: NodeId) -> bool {
        let Kind::MethodCall { receiver, .. } = *self.tree.kind(call) else {
            return false;
        };
        let is_one = |ty: &Type| {
            self.project.type_is(
                ty.name.rsplit("::").next().unwrap_or(&ty.name),
                TypeFact::Shares,
            )
        };
        self.name_of(call)
            .is_some_and(|name| self.project.effect_of(name).is(CallFact::FillsShared))
            && self
                .project
                .type_of(self.place(receiver))
                .is_some_and(|ty| ty.with_target().any(is_one))
    }

    /// Whether the caller can see what a function does to this input. That is so
    /// for `&mut A`, `Option<&mut A>` and `&Mutex<A>`, and maybe for `impl Write`.
    fn belongs_to_caller(&self, param: NodeId) -> bool {
        let Kind::Param { ty, mutable, .. } = *self.tree.kind(param) else {
            return false;
        };
        let Some(ty) = ty else {
            return mutable;
        };
        let function = self.tree.around(param).next();
        let generics = function.map_or(&[][..], |id| self.tree.generics(id));
        let is_generic = |word: &str| generics.iter().any(|&name| self.text(name) == word);
        let mut words = self.tree.tokens(self.tree.node(ty).span).iter();
        mutable
            || words.any(|&word| {
                let word = self.text(word);
                matches!(word, "mut" | "impl")
                    || library::is_shared(self.project.libraries(), word)
                    || is_generic(word)
            })
    }

    fn variable(&mut self, node: NodeId) -> Option<Var> {
        let id = self.file.names.variable(node)?;
        Some(self.named(id))
    }

    /// Puts a value into the variables of a pattern. `step` is the code that
    /// does it.
    fn bind(&mut self, step: NodeId, pattern: NodeId, value: Value) {
        match self.tree.kind(pattern) {
            Kind::Binding { inner, .. } => {
                let value = self.if_picked(pattern, value);
                if let Some(var) = self.variable(pattern) {
                    if let Value::In(from, _, part) = value
                        && self.is_ref_mut(pattern)
                    {
                        let link = Link {
                            part,
                            ..Link::whole(from)
                        };
                        self.point_to(var, vec![link]);
                    }
                    self.set(step, var, vec![value]);
                }
                if let Some(inner) = inner {
                    self.bind(step, *inner, value);
                }
            }
            Kind::AnyOf { options } => {
                let has_names = |&&option: &&NodeId| {
                    let mut inside = self.tree.inside(option);
                    inside.any(|id| matches!(self.tree.kind(id), Kind::Binding { .. }))
                };
                let options: Vec<NodeId> = options.iter().filter(has_names).copied().collect();
                // Only one of them fits. So `Named(x) | Known(x)` gives `x` one of the two, and
                // the second one does not replace the first.
                let (start, after) = (self.current, self.new_block());
                for option in options {
                    self.current = start;
                    self.split(None);
                    self.bind(step, option, value);
                    self.go(after, None);
                }
                self.current = start;
                self.go(after, None);
                self.current = after;
            }
            Kind::Pattern { path, parts } => {
                // For `Err(error)`, the data is in the `Ok`.
                let is_one = |name| path.is_some_and(|path| self.name_of(path) == Some(name));
                let is_error = is_one("Err") && self.is_yes(pattern) == Some(false);
                let is_fine =
                    self.follows_errors() && is_one("Ok") && self.is_yes(pattern) == Some(true);
                let depth = || {
                    let around = self.tree.around(pattern);
                    around
                        .take_while(|&id| self.is_yes(id) == Some(true))
                        .count()
                };
                let value = match value {
                    Value::In(_, node, _) if is_error && self.follows_errors() => {
                        self.error_in(step, node, depth(), value)
                    }
                    Value::In(_, node, _) if is_error && self.has_harmless_error(node, depth()) => {
                        FIXED
                    }
                    Value::In(_, node, _) if is_fine => self.data_in(node, depth(), value),
                    value => value,
                };
                let is_apart = self.takes_apart(pattern, *path, parts);
                let types = path.map_or(&[][..], |path| self.file.names.globals(path));
                let at = |name: &str| value.part(self.about.fields.part_of(types.iter(), name));
                let mut is_after_rest = false;
                for (number, &part) in parts.iter().enumerate() {
                    is_after_rest |= self.text(self.tree.node(part).span) == "..";
                    if let Kind::Named { name, value } = self.tree.kind(part) {
                        let picked = self.if_picked(part, at(self.text(*name)));
                        self.bind(step, *value, picked);
                        continue;
                    }
                    let value = match is_apart {
                        Some(false) => value,
                        Some(true) if !is_after_rest => at(&number.to_string()),
                        _ => value.part(Path::VAGUE),
                    };
                    self.bind(step, part, value);
                }
                // After `let [_, c] = &mut list`, writing to `c` leaves the other items.
                if self.text(self.tree.node(pattern).span).starts_with('[') {
                    self.is_one_of_several(pattern);
                }
            }
            _ => {}
        }
    }

    /// Whether a pattern gives the fields `0`, `1` and so on. `None` if we do not know,
    /// and `false` for `Some(x)` or `[a, b]`, because `x` is like the whole value to us.
    fn takes_apart(&self, pattern: NodeId, path: Option<NodeId>, parts: &[NodeId]) -> Option<bool> {
        let Some(path) = path else {
            let is_tuple = self.is_tuple(pattern);
            return Some(is_tuple);
        };
        let names = self.file.names.globals(path);
        if names.iter().any(|name| self.project.is_own(name)) {
            return Some(true);
        }
        // `Json(user)` of a library.
        (!names.is_empty() && parts.len() == 1).then_some(false)
    }

    /// Whether this is `(a, b)`, and not `[a, b]` or `(a)`.
    fn is_tuple(&self, node: NodeId) -> bool {
        let text = self.text(self.tree.node(node).span);
        text.starts_with('(') && text.contains(',')
    }

    /// Whether a variable is made with `ref mut name`.
    fn is_ref_mut(&self, binding: NodeId) -> bool {
        let start = self.tree.node(binding).span.start as usize;
        let before = self.tree.source()[..start].trim_end();
        let before = before.strip_suffix("mut").map(str::trim_end);
        before.is_some_and(|before| before.ends_with("ref"))
    }

    /// Like [`Builder::bind`], for the code of a value. Takes `(a, b) = (c, d)`
    /// apart.
    fn bind_code(&mut self, step: NodeId, pattern: NodeId, code: NodeId) {
        let mut pairs = Vec::new();
        self.pair_up(pattern, code, &mut pairs);
        let values: Vec<_> = pairs
            .into_iter()
            .map(|(pattern, code)| (pattern, code, self.value(code)))
            .collect();
        for (pattern, code, value) in values {
            self.bind(step, pattern, value);
            if let Some(var) = self.variable(pattern) {
                self.name_function(var, code);
            }
            self.share(step, pattern, code);
        }
    }

    /// For `let list = Mutex::new(a)`, notes that `list` can change without
    /// `mut`. For `let (tx, rx) = channel()`, what goes into one comes out of the
    /// other.
    fn share(&mut self, step: NodeId, pattern: NodeId, code: NodeId) {
        let mut code = code;
        // The `Mutex` can be in an `Arc`, or in a type of your own.
        let name = loop {
            if self.can_change_inside(code) {
                break Some("");
            }
            let Kind::Call { callee, args } = self.tree.kind(code) else {
                break None;
            };
            let Kind::Path { segments, .. } = self.tree.kind(*callee) else {
                break None;
            };
            let mut names = segments.iter().rev().map(|&name| self.text(name));
            if let Some(name) =
                names.find(|name| library::is_shared(self.project.libraries(), name))
            {
                break Some(name);
            }
            match args.first() {
                Some(&first) => code = first,
                None => break None,
            }
        };
        let is_typed = || match self.tree.kind(step) {
            Kind::Let { ty: Some(ty), .. } => {
                let mut words = self.tree.tokens(self.tree.node(*ty).span).iter();
                words.any(|&word| library::is_shared(self.project.libraries(), self.text(word)))
            }
            _ => false,
        };
        match self.tree.kind(pattern) {
            Kind::Pattern { parts, .. } if name.is_some() => {
                let parts = parts.clone();
                let ends = parts.iter().filter_map(|&part| self.variable(part));
                let mut ends: Vec<Var> = ends.collect();
                // A channel has two.
                self.is_cut |= ends.len() > MAX_TARGETS;
                ends.truncate(MAX_TARGETS);
                for &end in &ends {
                    self.point_to(end, ends.iter().copied().map(Link::whole).collect());
                    self.note(end).is_shared = true;
                }
            }
            _ if name.is_some() || is_typed() || self.can_change_inside(pattern) => {
                if let Some(var) = self.variable(pattern) {
                    self.note(var).is_shared = true;
                }
            }
            _ => {}
        }
    }

    /// Notes that a variable is now a function, if it is one.
    fn name_function(&mut self, var: Var, code: NodeId) {
        let Passed {
            closures,
            functions,
            is_all,
            is_unclear,
            ..
        } = self.passed(code);
        if is_unclear {
            self.unclear.insert(var);
        }
        let add = |all: &mut HashMap<Var, Vec<NodeId>>, new: Vec<NodeId>| {
            let known = all.entry(var).or_default();
            for code in new {
                if !known.contains(&code) {
                    known.push(code);
                }
            }
        };
        if !closures.is_empty() {
            add(&mut self.closures, closures);
            if !is_all {
                // It can also be something else.
                add(&mut self.functions, Vec::new());
            }
        }
        if !functions.is_empty() {
            add(&mut self.functions, functions);
        }
    }

    /// The closures and functions that some code can be, as in `list.map(run)` after
    /// `let run = |x| x + 1`. They can also be in a `Box`, or at the end of a block.
    fn passed(&mut self, code: NodeId) -> Passed {
        /// Nobody reads a longer one either.
        const MAX_NODES: usize = 100;

        let mut passed = Passed {
            is_all: true,
            is_plain: true,
            ..Passed::default()
        };
        let mut todo = vec![code];
        let mut count = 0;
        while let Some(code) = todo.pop() {
            count += 1;
            if count > MAX_NODES {
                passed.is_all = false;
                passed.is_unclear = true;
                break;
            }
            match self.tree.kind(code) {
                Kind::Closure { .. } => passed.closures.push(code),
                Kind::Borrow { value, .. } | Kind::Cast { value, .. } => todo.push(*value),
                Kind::Call { callee, args }
                    if let [arg] = args[..]
                        && self.is_wrapper(*callee) =>
                {
                    todo.push(arg);
                }
                Kind::Block {
                    value: Some(value), ..
                } => {
                    passed.is_plain = false;
                    todo.push(*value);
                }
                Kind::If {
                    then,
                    otherwise: Some(otherwise),
                    ..
                } => {
                    passed.is_plain = false;
                    todo.extend([*otherwise, *then]);
                }
                Kind::Match { arms, .. } => {
                    passed.is_plain = false;
                    todo.extend(arms.iter().filter_map(|&arm| match self.tree.kind(arm) {
                        Kind::Arm { body, .. } => Some(*body),
                        _ => None,
                    }));
                }
                Kind::Path { .. } => match self.variable(code) {
                    Some(var) => {
                        let closures = self.closures.get(&var);
                        let functions = self.functions.get(&var);
                        passed.is_all &= closures.is_some() && functions.is_none();
                        passed.is_unclear |= closures.is_none() && functions.is_none();
                        passed.is_unclear |= self.unclear.contains(&var);
                        passed.closures.extend(closures.into_iter().flatten());
                        passed.functions.extend(functions.into_iter().flatten());
                        passed.of.push(var);
                    }
                    None => {
                        passed.is_all = false;
                        let names = self.file.names.globals(code);
                        let name = self.tree.kind(code).name();
                        let name = name.map_or("", |name| self.text(name));
                        if !names.is_empty() && !library::is_plain_value(self.project, name, names)
                        {
                            passed.functions.push(code);
                        }
                    }
                },
                _ => {
                    passed.is_all = false;
                    passed.is_unclear = true;
                }
            }
        }
        passed
    }

    /// Whether a function only puts something into a `Box` or `Some`.
    fn is_wrapper(&self, callee: NodeId) -> bool {
        let mut names = self.file.names.globals(callee).iter();
        names.any(|name| self.project.call_is(name, CallFact::Wraps))
    }

    /// Whether a library function only runs what it gets, as in `spawn_blocking(f)`. The
    /// name is not enough, because one that we do not know can do more.
    fn runs(&self, callee: NodeId, args: &[NodeId]) -> bool {
        let is_code = |&arg: &NodeId| {
            let kind = self.tree.kind(arg);
            matches!(kind, Kind::Closure { .. } | Kind::Async { .. })
        };
        let has_code = args.iter().any(is_code);
        let names = self.file.names.globals(callee);
        let runs = |name: &String| {
            let last = name.rsplit("::").next().unwrap_or(name);
            self.project.effect_of(last).is(CallFact::Runs)
                && !self.project.is_own(name)
                && (has_code
                    || self
                        .project
                        .libraries()
                        .package_is(name, PackageFact::Runtime))
        };
        names.iter().any(runs)
    }

    fn pair_up(&self, pattern: NodeId, code: NodeId, pairs: &mut Vec<(NodeId, NodeId)>) {
        if let (Kind::Pattern { path: None, parts }, Kind::List { items }) =
            (self.tree.kind(pattern), self.tree.kind(code))
        {
            let is_rest = |&part: &NodeId| self.text(self.tree.node(part).span) == "..";
            if parts.len() == items.len() && !parts.iter().any(is_rest) {
                for (&part, &item) in parts.iter().zip(items) {
                    self.pair_up(part, item, pairs);
                }
                return;
            }
        }
        pairs.push((pattern, code));
    }

    // Values

    fn values(&mut self, nodes: &[NodeId]) -> Vec<Value> {
        nodes.iter().map(|&node| self.value(node)).collect()
    }

    /// Adds the steps that work out a value.
    fn value(&mut self, node: NodeId) -> Value {
        match self.is_full() {
            true => FIXED,
            false if self.to_answer.remove(&node) => self.answer(node),
            false => {
                let value = self.value_of(node);
                match self.tree.kind(node) {
                    // It is about what is written there.
                    Kind::Assign { .. } => value,
                    _ => self.if_picked(node, value),
                }
            }
        }
    }

    /// Adds the steps for the result of a function, and remembers where that is a yes or a no.
    /// See [`answers_of`].
    fn answer(&mut self, node: NodeId) -> Value {
        let name = self.name_of(node);
        // In a `Result<bool, Error>`, an error is neither a yes nor a no.
        let node = match self.tree.kind(node) {
            Kind::Call { args, .. }
                if self.answers_inside && matches!(name, Some("Ok" | "Some")) =>
            {
                args.first().copied().unwrap_or(node)
            }
            Kind::Call { .. } | Kind::Path { .. }
                if self.answers_inside && matches!(name, Some("Err" | "None")) =>
            {
                return self.value(node);
            }
            _ => node,
        };
        let name = self.name_of(node);
        let (value, is_yes) = match self.tree.kind(node) {
            Kind::Literal(Literal::Bool) => {
                let is_yes = self.text(self.tree.node(node).span) == "true";
                (self.value(node), is_yes)
            }
            Kind::Call { .. } if matches!(name, Some("Ok" | "Some")) => (self.value(node), true),
            Kind::Call { .. } | Kind::Path { .. } if matches!(name, Some("Err" | "None")) => {
                (self.value(node), false)
            }
            kind => {
                let (no, after) = (self.new_block(), self.new_block());
                let is_test = matches!(
                    kind,
                    Kind::Binary { .. } | Kind::LetCondition { .. } | Kind::Unary { .. }
                );
                let value = match is_test || name == Some("matches") {
                    // This is only a yes or a no.
                    true => {
                        self.condition(node, no);
                        FIXED
                    }
                    false => {
                        let value = self.value(node);
                        self.go(no, Some(Test::is(value, false)));
                        self.split(Some(Test::is(value, true)));
                        value
                    }
                };
                self.answers.push((self.current, true));
                self.go(after, None);
                self.answers.push((no, false));
                self.current = no;
                self.go(after, None);
                self.current = after;
                return value;
            }
        };
        self.split(None);
        self.answers.push((self.current, is_yes));
        value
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
        let to = self.new_value();
        let call = Action::Call(Call {
            about: About::Run,
            to,
            args: Vec::new(),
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

    fn picked(&mut self, node: NodeId, value: Value, about: About) -> Value {
        let picked = self.ask_about(node, vec![value], about);
        if let Value::In(to, ..) = picked {
            let targets = self.targets(value);
            self.point_to(to, targets);
            self.note(to).owner = self.owner_of(value);
        }
        picked
    }

    /// Adds a step that is there because a rule asks for some code.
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

    /// Like [`Builder::value`], for a line that may not always be compiled.
    fn line(&mut self, node: NodeId) -> Value {
        match self.tree.is_conditional(node) {
            true => self.maybe(node),
            false => self.value(node),
        }
    }

    /// Like [`Builder::value`], for code that may not run.
    fn maybe(&mut self, node: NodeId) -> Value {
        let after = self.new_block();
        self.go(after, None);
        self.split(None);
        let value = self.value(node);
        self.go(after, None);
        self.current = after;
        value
    }

    fn value_of(&mut self, node: NodeId) -> Value {
        match self.tree.kind(node) {
            Kind::Path { .. } => match self.variable(node) {
                Some(var) => Value::In(var, node, Path::WHOLE),
                None if self.constants.contains(&node) => self.constant(node),
                None => FIXED,
            },
            Kind::Literal(Literal::Bool) => {
                Value::Fixed(Some(self.text(self.tree.node(node).span) == "true"))
            }
            Kind::Literal(_) => FIXED,

            // The same value in another form.
            &Kind::Field { of, name } => {
                let value = self.same(node, of);
                match self.gives_the_inside(of, self.text(name)) {
                    true => value,
                    false => value.part(self.about.fields.part(self.text(name))),
                }
            }
            Kind::Await { value } => {
                let awaited = self.same(node, *value);
                self.unless_changing(*value, awaited)
            }
            Kind::Borrow { value, .. } | Kind::Cast { value, .. } => self.same(node, *value),
            Kind::Named { value, .. } => self.value(*value),
            Kind::Index { of, index } => self.index(node, *of, *index),
            Kind::Unary { op, value } => match (self.text(*op), self.same(node, *value)) {
                ("!", Value::Fixed(known)) => Value::Fixed(known.map(|known| !known)),
                ("!", value) => self.made_of(node, vec![value]),
                ("*", pointed) => self.unless_changing(*value, pointed),
                (_, value) => value,
            },

            // A new value made of others.
            Kind::Binary { op, left, right } => self.binary(node, self.text(*op), *left, *right),
            // The number only says how many there are.
            &Kind::Repeat { item, count } => {
                let item = self.value(item);
                self.value(count);
                self.made_of(node, vec![item])
            }
            Kind::List { items } => self.list(node, items),
            Kind::New { ty, fields, base } => self.new_struct(node, *ty, fields, *base),
            Kind::Call { callee, args } => {
                let value = self.call(node, *callee, args);
                self.end(node, value);
                value
            }
            Kind::MethodCall { receiver, args, .. } => match args[..] {
                [value] if self.is_like_if(node, *receiver, value) => {
                    self.if_then(node, *receiver, value)
                }
                _ => self.method_call(node, *receiver, args),
            },
            Kind::Macro { path, args } => {
                let value = self.macro_call(node, *path, args);
                self.end(node, value);
                value
            }
            Kind::Closure { body, .. } => {
                // Nobody calls it here, so nothing is known about its inputs.
                let result = self.closure(node, None, |_, _| None);
                self.made_of(*body, vec![result])
            }
            Kind::Async { body } => self.run_later(node, std::slice::from_ref(body)),

            _ => self.statement(node),
        }
    }

    /// The rest of [`Builder::value_of`], for code that decides what runs next or that changes
    /// a variable.
    fn statement(&mut self, node: NodeId) -> Value {
        match self.tree.kind(node) {
            Kind::Block { label, body, value } => self.block(node, *label, body, *value),
            Kind::If {
                condition,
                then,
                otherwise,
            } => self.if_else(node, *condition, *then, *otherwise),
            Kind::LetCondition { .. } => {
                let after = self.new_block();
                self.condition(node, after);
                self.go(after, None);
                self.current = after;
                FIXED
            }
            Kind::Match { on, arms } => self.match_arms(node, *on, arms),
            Kind::Loop { label, body } => self.repeat(node, *label, *body, None),
            Kind::While {
                label,
                condition,
                body,
            } => self.repeat(node, *label, *body, Some(Head::While(*condition))),
            Kind::For {
                label,
                pattern,
                over,
                body,
            } => {
                let all = self.value(*over);
                let head = Head::For(*pattern, self.unless_changing(*over, all));
                self.repeat(node, *label, *body, Some(head))
            }
            Kind::OrReturn { value } => self.or_return(node, *value),
            Kind::Return { value } => {
                self.jump(node, None, *value, |exit| exit.is_function);
                FIXED
            }
            Kind::Break { label, value } => {
                self.jump(node, *label, *value, |exit| exit.again.is_some());
                FIXED
            }
            Kind::Continue { label } => {
                self.go_on(*label);
                FIXED
            }

            // `let user: &User = &guard;`
            Kind::Let {
                pattern,
                ty: Some(_),
                value: Some(code),
                otherwise: None,
            } if self.is_a_reference(*pattern, *code) && self.is_changing(*code) => {
                let value = self.value(*code).part(Path::VAGUE);
                self.bind(node, *pattern, value);
                FIXED
            }
            Kind::Let {
                pattern,
                value,
                otherwise,
                ..
            } => {
                self.create(node, *pattern, *value, *otherwise);
                FIXED
            }
            Kind::Assign { target, op, value } => {
                let from = self.value(*value);
                let from = self.if_picked(node, from);
                if let Some(var) = self.variable(*target) {
                    self.name_function(var, *value);
                }
                self.assign(node, *target, from, op.is_some());
                FIXED
            }
            Kind::Other {
                name: "yield_expression",
                children,
            } => {
                self.hand_out(node, children);
                FIXED
            }
            Kind::Other { children, .. } => {
                let parts = self.values(children);
                match parts[..] {
                    [value] => value,
                    _ => self.mixed(node, parts),
                }
            }
            // Something defined in a function is not run there.
            _ => FIXED,
        }
    }

    /// The value of `code?`.
    fn or_return(&mut self, node: NodeId, code: NodeId) -> Value {
        let value = self.value(code);
        let leave = self.failed();
        if self.follows_errors() {
            self.return_error(node, code, value, leave);
            return self.data_in(code, 0, value).read_at(node);
        }
        // An error is not data, so it does not count as a result.
        self.go(leave, Some(Test::is(value, false)));
        self.split(Some(Test::is(value, true)));
        value.read_at(node)
    }

    /// Goes to the start of a loop, for a `continue`.
    fn go_on(&mut self, label: Option<Span>) {
        let label = label.map(|label| self.text(label));
        let mut loops = self.exits.iter().rev().filter(|exit| exit.again.is_some());
        let exit = loops.find(|exit| label.is_none() || exit.label == label);
        let again = exit.and_then(|exit| exit.again);
        self.leave(again);
    }

    /// In `stream! { yield x; }`, the result of the macro has `x`.
    fn hand_out(&mut self, node: NodeId, given: &[NodeId]) {
        let parts = self.values(given);
        if let Some(&Exit { result, .. }) = self.exits.last() {
            for part in parts {
                self.add(node, result, part);
            }
        }
    }

    fn index(&mut self, node: NodeId, of: NodeId, index: NodeId) -> Value {
        let value = match self.is_in_a_list(of, index) {
            true => {
                let list = self.same(node, of);
                self.unless_changing(of, list)
            }
            false => {
                let ty = self.project.type_of(self.place(of));
                let is_map = |ty: &Type| {
                    library::is_a_map(self.project.libraries(), ty)
                        && !self.project.is_own(&ty.name)
                };
                let is_map = ty.is_some_and(|ty| ty.with_target().any(is_map));
                // The value of a pair, and not its key.
                let part = match is_map {
                    true => self.about.fields.in_tuple(1, 2),
                    false => Path::VAGUE,
                };
                self.same(node, of).part(part)
            }
        };
        self.value(index);
        value
    }

    /// A list or a tuple.
    fn list(&mut self, node: NodeId, items: &[NodeId]) -> Value {
        let parts = self.values(items);
        if !self.is_tuple(node) {
            return self.made_of(node, parts);
        }
        let count = parts.len();
        let parts = parts.into_iter().enumerate();
        let parts = parts.map(|(number, part)| {
            let at = self.about.fields.in_tuple(number, count);
            // Only the first few have a place of their own.
            match at.is_vague() {
                true => (Path::WHOLE, part.part(Path::VAGUE)),
                false => (at, part),
            }
        });
        let parts = parts.collect();
        self.make(node, parts)
    }

    /// A `User { name, ..base }`.
    fn new_struct(
        &mut self,
        node: NodeId,
        ty: NodeId,
        fields: &[NodeId],
        base: Option<NodeId>,
    ) -> Value {
        let types = self.file.names.globals(ty);
        let mut parts = Vec::new();
        for &field in fields {
            let name = match self.tree.kind(field) {
                Kind::Named { name, .. } => self.text(*name),
                _ => "",
            };
            let at = self.about.fields.part_of(types.iter(), name);
            parts.push((at.all_of_it(), self.value(field)));
        }
        parts.extend(base.map(|base| (Path::WHOLE, self.value(base))));
        self.make(node, parts)
    }

    /// A value that comes from another without a step, such as `a.b` from `a`.
    fn same(&mut self, node: NodeId, from: NodeId) -> Value {
        self.value(from).read_at(node)
    }

    /// Whether there is a `&` in the type between a pattern and its value. Only a reference
    /// can turn into one of another type.
    fn is_a_reference(&self, pattern: NodeId, value: NodeId) -> bool {
        let [pattern, value] = [pattern, value].map(|id| self.tree.node(id).span);
        let ty = Span {
            start: pattern.end,
            end: value.start,
        };
        self.text(ty).contains('&')
    }

    /// Forgets what the parts of a value are, if its type turns into something else by
    /// itself. `code` is the value before that.
    fn unless_changing(&self, code: NodeId, value: Value) -> Value {
        match self.is_changing(code) {
            true => value.part(Path::VAGUE),
            false => value,
        }
    }

    fn binary(&mut self, node: NodeId, op: &str, left: NodeId, right: NodeId) -> Value {
        if matches!(op, "&&" | "||") {
            // The right side may not run.
            let after = self.new_block();
            self.condition(node, after);
            self.go(after, None);
            self.current = after;
            return FIXED;
        }
        let parts = vec![self.value(left), self.value(right)];
        match op {
            "==" | "!=" | "<" | ">" | "<=" | ">=" => FIXED,
            _ => self.mixed(node, parts),
        }
    }

    // Calls

    fn call(&mut self, node: NodeId, callee: NodeId, args: &[NodeId]) -> Value {
        // `(|| load(name))()` runs right here.
        if let Kind::Closure { .. } = self.tree.kind(callee) {
            let values: Vec<Value> = args.iter().map(|&arg| self.value(arg)).collect();
            return self.closure(callee, None, |_, number| values.get(number).copied());
        }
        if let [error] = *args
            && self.is_err(callee)
        {
            let value = self.value(error);
            let result = self.add_call(node, vec![(error, Some(value))], None, false);
            return self.with_error(node, result, value);
        }
        let function = self.value(callee);
        let Value::In(var, ..) = function else {
            let values = args.iter().map(|&arg| (arg, None)).collect();
            return self.add_call(node, values, None, false);
        };
        let closures = self.closures.get(&var).cloned().unwrap_or_default();
        let values: Vec<Value> = args.iter().map(|&arg| self.value(arg)).collect();
        let mut results = self.run_closures(&[var], &closures, None, |_, number| {
            values.get(number).copied()
        });
        let is_all = !closures.is_empty() && !self.functions.contains_key(&var);
        if is_all {
            return match results[..] {
                [result] => result,
                _ => self.made_of(node, results),
            };
        }
        // What a variable or a field holds can end up in the result.
        let values = args
            .iter()
            .zip(values)
            .map(|(&arg, value)| (arg, Some(value)));
        let result = self.add_call(node, values.collect(), Some(function), false);
        results.push(result);
        match results[..] {
            [result] => result,
            _ => self.made_of(node, results),
        }
    }

    fn method_call(&mut self, node: NodeId, receiver: NodeId, args: &[NodeId]) -> Value {
        let value = self.value(receiver);
        let name = self.name_of(node);
        if let (Some("limit"), []) = (name, args)
            && let Some(limit) = self.limit_of(receiver)
        {
            let limit = self.value(limit);
            return self.made_of(node, vec![limit]);
        }
        // A method that the type does not have is one of the type inside.
        let value = match name.is_some_and(|name| self.has_method(receiver, name)) {
            true => value,
            false => match self.field_with_method(node, receiver) {
                Some(field) => value.part(field).part(Path::VAGUE),
                None => self.unless_changing(receiver, value),
            },
        };
        // For `(StatusCode::OK, page)`, that is the one of `page`.
        let value = match name.is_some_and(|name| self.project.effect_of(name).is(CallFact::Answer))
        {
            true => self.last_of_tuple(receiver, value),
            false => value,
        };
        let value = match (name, args) {
            // A `to_string` of the type itself goes before the one of `Display`.
            (Some("to_string"), []) if !self.defines(receiver, "to_string") => self
                .as_text(receiver, Some(value), "Display")
                .unwrap_or(value),
            _ => value,
        };
        // `list.lock()` can change `list` even if that is not `mut`.
        let opened = match value {
            Value::In(var, code, part)
                if name.is_some_and(|name| self.project.effect_of(name).is(CallFact::Opened)) =>
            {
                vec![Link {
                    part: self.typed(code, part),
                    ..Link::whole(var)
                }]
            }
            _ => Vec::new(),
        };
        let way = self.of_result(node, receiver, args);
        let part = self.before_method(node, receiver, way, value);
        let mut all = vec![(receiver, Some(part))];
        all.extend(args.iter().map(|&arg| (arg, None)));
        let result = self.add_call(node, all, None, true);
        if let Value::In(var, ..) = result {
            self.point_to(var, opened);
        }
        self.end(node, result);
        if let Some(way) = way {
            return self.after_method(node, receiver, way, value, result);
        }
        let is_error = matches!(name, Some("err" | "expect_err" | "unwrap_err"));
        match is_error && self.has_harmless_error(receiver, 0) {
            true => FIXED,
            false => result,
        }
    }

    /// The `n` in `reader.take(n)`, for what that gives. The rest of it is what the reader has.
    fn limit_of(&self, part: NodeId) -> Option<NodeId> {
        let made = values::value_of(self.file, part).unwrap_or(part);
        let Kind::MethodCall { args, .. } = self.tree.kind(made) else {
            return None;
        };
        let &[limit] = &args[..] else { return None };
        let ty = self.project.outer_type_of(self.place(made))?;
        let is_part = matches!(&*ty.name, "std::io::Take" | "tokio::io::Take");
        (is_part && self.name_of(made) == Some("take")).then_some(limit)
    }

    /// What a value has in it as a text, if that only shows some of its fields. `known` is the
    /// value, if it was already worked out.
    fn as_text(&mut self, code: NodeId, known: Option<Value>, interface: &str) -> Option<Value> {
        let place = self.place(code);
        let paths = shown::paths_in_text(self.project, self.about.fields, place, interface)?;
        let value = known.unwrap_or_else(|| self.value(code));
        let parts = paths.into_iter().map(|path| value.part(path)).collect();
        Some(self.made_of(code, parts))
    }

    /// The value of the last part, if some code is a tuple.
    fn last_of_tuple(&self, code: NodeId, value: Value) -> Value {
        let ty = self.project.type_of(self.place(code));
        let count = ty.map_or(0, |ty| if ty.name == TUPLE { ty.args.len() } else { 0 });
        let last = count.checked_sub(1);
        last.map_or(value, |last| {
            value.part(self.about.fields.in_tuple(last, count))
        })
    }

    /// The `store` of a `struct Guard { store: Store, name: String }` for `guard.save()`, if
    /// that is the `save` of the `Store`, and the `impl Deref for Guard` gives it.
    fn field_with_method(&self, call: NodeId, receiver: NodeId) -> Option<Path> {
        if !self.is_changing(receiver) {
            return None;
        }
        let ty = self.project.type_of(self.place(receiver))?;
        let ty = ty.with_target().find(|ty| self.project.is_own(&ty.name))?;
        let field = self.project.field_of_deref(&ty.name)?;
        let calls = self.project.calls();
        let targets = calls.targets_of_call(self.project, self.place(call));
        // A method for any type can also be the one of the guard.
        let is_of_another = |&function: &Place| {
            let file = self.project.file(function.file);
            let Some(owner) = file.tree.node(function.node).parent else {
                return false;
            };
            let Kind::Impl { target, .. } = file.tree.kind(owner) else {
                return false;
            };
            let names = file.names.globals(file.tree.name_node(*target));
            !names.is_empty()
                && names
                    .iter()
                    .all(|name| *name != ty.name && !self.project.defined(name).is_empty())
        };
        let is_known = targets.certainty != Certainty::SameName;
        let is_it = is_known && targets.functions.iter().all(is_of_another);
        is_it.then(|| self.about.fields.part_of(std::iter::once(&ty.name), field))
    }

    /// Whether a type of the project has a method itself, and not only through a `Deref`.
    fn has_method(&self, receiver: NodeId, method: &str) -> bool {
        self.about.fields.has_changing_types() && self.defines(receiver, method)
    }

    fn defines(&self, receiver: NodeId, method: &str) -> bool {
        let ty = self.project.type_of(self.place(receiver));
        ty.is_some_and(|ty| {
            ty.with_target().any(|ty| {
                let defined = self.project.defined(&format!("{}::{method}", ty.name));
                !defined.is_empty()
            })
        })
    }

    /// Runs a function. An argument that was already worked out comes with its
    /// value. For `run(x)` where `run` is a variable, `function` is what `run` is.
    fn add_call(
        &mut self,
        node: NodeId,
        args: Vec<(NodeId, Option<Value>)>,
        function: Option<Value>,
        has_receiver: bool,
    ) -> Value {
        let passed = self.passed_to(&args);
        let values = self.values_of(node, &args, &passed);
        let itself = self.picked_closures(&passed);
        let args: Vec<NodeId> = args.into_iter().map(|(arg, _)| arg).collect();
        self.note_late_calls(node, &args);
        let keeps_fields = self.keeps_fields(node);
        if keeps_fields {
            self.same_fields.insert(node);
        }
        let mut open = OpenCall {
            node,
            args,
            has_receiver,
            function,
            values,
            passed,
            keeps_fields,
            part: match keeps_fields {
                true => Some(Path::WHOLE),
                false => self.value_in_a_map(node),
            },
        };
        // A closure can get any of the others as its input, so it comes last.
        let closures = self.run_passed(&mut open);
        let (mut changes, shared) = self.changes_by(&open);
        let (owner, targets) = match self.links_through(&open) {
            Some(targets) => (None, targets),
            None => self.links_of_result(&open, &changes),
        };
        self.shift(node, &open.args, &mut open.values, &mut changes);
        let (functions, is_unclear) = self.functions_in(&open);
        let to = self.new_value();
        if !self.gives_new.contains(&node) {
            self.point_to(to, targets);
            self.note(to).owner = owner;
        }
        let mut args = open.values;
        args.extend(function);
        let call = Action::Call(Call {
            about: About::Run,
            to,
            args,
            closures,
            itself,
            is_unclear,
            changes,
            shared,
            functions,
        });
        let step = self.step(node, call);
        self.vars[to.0 as usize].call = Some(step);
        Value::In(to, node, Path::WHOLE)
    }

    /// The closures and functions in each argument.
    fn passed_to(&mut self, args: &[(NodeId, Option<Value>)]) -> Vec<Passed> {
        let passed = args.iter().map(|&(arg, _)| {
            let mut passed = self.passed(arg);
            // Everybody can see that one.
            passed.functions.retain(|&function| function != arg);
            passed
        });
        passed.collect()
    }

    /// What each argument is. That of a closure comes later, because it did not run yet.
    fn values_of(
        &mut self,
        call: NodeId,
        args: &[(NodeId, Option<Value>)],
        passed: &[Passed],
    ) -> Vec<Value> {
        // In `Arc::new(guard)`, it is still the guard.
        let is_wrapper = match *self.tree.kind(call) {
            Kind::Call { callee, .. } => self.is_wrapper(callee),
            _ => false,
        };
        let values = args
            .iter()
            .zip(passed)
            .map(|(&(arg, known), passed)| match known {
                Some(value) => value,
                None if !passed.closures.is_empty() && passed.is_plain => FIXED,
                // `find(&guard)` can be about what is in the guard.
                None => {
                    let value = self.value(arg);
                    match is_wrapper {
                        true => value,
                        false => self.unless_changing(arg, value),
                    }
                }
            });
        values.collect()
    }

    /// The closures that a rule asks for, with the number of the argument. See [`Call::itself`].
    fn picked_closures(&mut self, passed: &[Passed]) -> Vec<(usize, Value)> {
        let mut picked = Vec::new();
        for (number, passed) in passed.iter().enumerate() {
            for &code in &passed.closures {
                if self.about.picked.contains_key(&self.place(code)) {
                    picked.push((number, self.if_picked(code, FIXED)));
                }
            }
        }
        picked
    }

    /// Keeps the calls that run next to the code after them, as in `spawn(work(rx))`.
    fn note_late_calls(&mut self, node: NodeId, args: &[NodeId]) {
        let runs_at_once = |name| library::spawns(name) || matches!(name, "join" | "try_join");
        if self.late.is_none() || !self.name_of(node).is_some_and(runs_at_once) {
            return;
        }
        let is_call = |&arg: &NodeId| {
            let kind = self.tree.kind(arg);
            matches!(kind, Kind::Call { .. } | Kind::MethodCall { .. }) && self.uses_shared(arg)
        };
        let calls = args.iter().copied().filter(is_call).map(Late::Call);
        let calls: Vec<_> = calls.collect();
        if let Some(late) = &mut self.late {
            late.extend(calls);
        }
    }

    /// Runs the closures in the arguments, and says which arguments those are. What they give
    /// back takes the place of the argument.
    fn run_passed(&mut self, open: &mut OpenCall) -> Vec<usize> {
        let mut given = self.given_to_closures(open);
        let mut numbers: Vec<usize> = (0..open.passed.len()).collect();
        // `map(Err)` is the same as `map(|e| Err(e))`.
        numbers.retain(|&number| {
            !open.passed[number].closures.is_empty() || self.is_err(open.args[number])
        });
        // `pipe(|| read(), |x| run(x))` can give the result of one to another, so
        // those without an input come first.
        let has_input = |&code: &NodeId| match self.tree.kind(code) {
            Kind::Closure { params, .. } => !params.is_empty(),
            _ => false,
        };
        numbers.sort_by_key(|&number| open.passed[number].closures.iter().any(has_input));
        // Code that somebody wrote has a few at most.
        let share_results = numbers.len() <= MAX_TARGETS
            && self
                .name_of(open.node)
                .is_none_or(|name| library::passes(self.project.libraries(), name).is_none());
        for &number in &numbers {
            let result = self.run_argument(open, number, &given);
            open.values[number] = result;
            if share_results {
                given.push(result);
            }
        }
        numbers.sort_unstable();
        numbers
    }

    /// Everything that a call can give to its closures.
    fn given_to_closures(&self, open: &OpenCall) -> Vec<Value> {
        let mut given: Vec<Value> = open.values.iter().copied().chain(open.function).collect();
        // After `handlers.add(|request| ..)`, nobody gives the other handlers to this one. But
        // the `retain` of a library gives it the names of the handlers.
        let calls = self.project.calls();
        let is_own = || {
            !calls
                .named_targets(self.project, self.place(open.node))
                .is_empty()
        };
        if let Some(&receiver) = open.receiver()
            && is_own()
            && let Some(ty) = self.project.type_of(self.place(receiver))
            && self.about.fields.only_holds_functions(&ty.name)
        {
            given[0] = FIXED;
        }
        given
    }

    /// Runs the closures in one argument. They can get everything that is `given`.
    fn run_argument(&mut self, open: &OpenCall, number: usize, given: &[Value]) -> Value {
        let node = open.node;
        let name = self.name_of(node);
        let given = &*self.given_to(open, number, given);
        let gets_an_error = number == 1
            && !self.follows_errors()
            && name.is_some_and(|name| library::gives_the_error(self.project.libraries(), name))
            && open
                .receiver()
                .is_some_and(|&receiver| self.has_harmless_error(receiver, 0));
        let names = self.file.names.globals(self.tree.name_node(node));
        let is_state = library::gives_state(self.project.libraries(), names);
        let any = match *given {
            _ if gets_an_error => FIXED,
            // The others are no state.
            [state, ..] if is_state => state,
            [only] => only,
            _ => self.made_of(node, given.to_vec()),
        };
        // Your own function can give anything to it.
        let any = match open.keeps_fields || is_state {
            true => any,
            false => any.part(Path::VAGUE),
        };
        // `list.retain_mut(|item| ..)` lets the closure change the list, and so can a method of
        // your own.
        if open.has_receiver
            && (name.is_some_and(|name| library::gives_a_part(self.project.libraries(), name))
                || self.changes_itself(node))
            && let Value::In(item, ..) = any
        {
            let list = self.behind(open.values[0], true).into_iter();
            let items = list.map(|link| Link {
                is_an_item: true,
                ..link
            });
            let items = items.map(|link| open.link(link)).collect();
            self.point_to(item, items);
        }
        let (project, state) = (self.project, self.place(open.args[0]));
        let input = |param, _| match given.len() {
            _ if is_state => {
                let place = Place {
                    node: param,
                    ..state
                };
                let part = match library::gets_all_of_state(project, state, place) {
                    true => any,
                    false => any.part(Path::VAGUE),
                };
                library::is_state(project, place).then_some(part)
            }
            0 | 1 => Some(any),
            _ => Some(any.read_at(param)),
        };
        let by = (node, number);
        let Passed { of, closures, .. } = &open.passed[number];
        let results = match self.is_err(open.args[number]) {
            true => vec![self.new_error(open.args[number], any)],
            false => self.run_closures(of, closures, Some(by), input),
        };
        if self.late.is_some()
            && name.is_some_and(|name| library::may_run_later(self.project.libraries(), name))
        {
            let used = closures.iter().filter(|&&code| self.uses_shared(code));
            let used: Vec<_> = used.map(|&code| Late::Closure(code, any, by)).collect();
            if let Some(late) = &mut self.late {
                late.extend(used);
            }
        }
        match results[..] {
            [result] => result,
            _ => self.made_of(node, results),
        }
    }

    /// Whether this calls a method of the project with `&mut self`.
    fn changes_itself(&self, call: NodeId) -> bool {
        let calls = self.project.calls();
        let targets = calls.named_targets(self.project, self.place(call));
        targets.iter().any(|target| {
            let tree = &self.project.file(target.file).tree;
            let Kind::Function { params, .. } = tree.kind(target.node) else {
                return false;
            };
            let first = params
                .first()
                .map(|&first| tree.text(tree.node(first).span));
            tree.is_method(target.node)
                && first.is_some_and(|first| first.contains('&') && first.contains("mut "))
        })
    }

    /// What a call can change, for [`Call::changes`] and [`Call::shared`].
    fn changes_by(&mut self, open: &OpenCall) -> (Vec<Change>, Vec<Change>) {
        // Your own `set!(name)` can have `name = 1` in it.
        let is_open = matches!(self.tree.kind(open.node), Kind::Macro { path, .. }
            if macro_name(self.project, self.file, *path).is_none());
        let calls = self.project.calls();
        let is_own = open.function.is_some()
            || !calls
                .named_targets(self.project, self.place(open.node))
                .is_empty();
        let mut changes: Vec<Change> = Vec::new();
        let mut shared = Vec::new();
        for (number, (&arg, &value)) in open.args.iter().zip(&open.values).enumerate() {
            let is_receiver = open.has_receiver && number == 0;
            let writes = is_receiver && self.writes_into_a_shared_one(open.node);
            let is_borrowed = self.is_borrowed(arg) || writes;
            let can_change = is_receiver || is_borrowed || is_open || self.is_reference(value);
            let known = changes.len();
            if can_change {
                changes.extend(self.changes(number, value, is_borrowed, writes));
            }
            if is_receiver && !is_own && changes.len() > known && self.only_sends(open) {
                changes.truncate(known);
                continue;
            }
            let more = self.changes(number, value, true, writes || is_own);
            // Nobody knows if `lib::Client::new(&app)` has anything of the `app`. We also give up if
            // the way to it was too long to keep.
            let more = more.into_iter().filter(|change| !change.part.is_vague());
            shared.extend(more.filter(|change| !changes[known..].contains(change)));
        }
        (changes, shared)
    }

    /// What the result of a call can still be a part of, and everything it can point to.
    fn links_of_result(&self, open: &OpenCall, changes: &[Change]) -> (Option<Link>, Vec<Link>) {
        // `names.first_mut()` and `names.iter_mut()` are only about some of them.
        let name = self.name_of(open.node).filter(|_| open.has_receiver);
        let place = self.place(open.node);
        let shared_types = self.about.shared_types;
        if name.is_some_and(|name| shared_types.gives_a_copy(self.project, place, name)) {
            return (None, Vec::new());
        }
        let gives_a_part =
            name.is_some_and(|name| library::gives_a_part(self.project.libraries(), name));
        let is_a_part = gives_a_part
            && !name.is_some_and(|name| library::gives_all(self.project.libraries(), name));
        // `list.get_mut(0)` can give something that is still a part of `list`.
        let owner = changes
            .iter()
            .find(|change| open.has_receiver && change.argument == 0);
        let owner = owner.map(|change| Link {
            part: change.part,
            is_an_item: is_a_part || !change.is_everything,
            ..Link::whole(change.var)
        });
        // `Some(&mut name)` still points to `name`. After `let x = writer.by_ref()`,
        // `x` points to whatever `writer` does.
        // What `id.strip_prefix(&run.token)` looks for is not in the result.
        let values = match open.has_receiver && self.only_gives_the_first(open.node) {
            true => &open.values[..1],
            false => &open.values[..],
        };
        if let Some(names) = self.names_of_new(open.node) {
            let count = values.len();
            let links = values.iter().enumerate().flat_map(|(number, &value)| {
                let place = self.about.fields.place_in_new(&names, number, count);
                self.targets(value)
                    .into_iter()
                    .map(move |link| link.inside(place))
            });
            return (None, links.collect());
        }
        // Many values have an `Arc` somewhere. That says nothing about what `app.run()` gives, but
        // `Worker::new(app.names.clone())` has that one.
        let keeps_all = open.keeps_fields || self.takes_in(open.node);
        let of = |&value: &Value| {
            let is_one = matches!(value, Value::In(_, node, _) if self.is_shared_itself(node));
            let targets = self.targets(value).into_iter();
            targets.filter(move |link| !link.is_shared || keeps_all || is_one)
        };
        let mut targets: Vec<Link> = values.iter().flat_map(of).collect();
        // `BufWriter::new(out)` writes to an `out` that is `&mut Vec<u8>`.
        let given = values.iter().skip(usize::from(open.has_receiver));
        targets.extend(given.flat_map(|&value| self.owner_of(value)));
        // A statement is not a part of its connection. What it gets goes to the database.
        let is_answer = open.has_receiver
            && !targets.is_empty()
            && !gives_a_part
            && !open.keeps_fields
            && self.only_sends(open);
        if is_answer {
            targets.clear();
        }
        for link in &mut targets {
            link.is_an_item |= is_a_part;
            // Who has what is in the `Mutex` can write into it.
            link.is_shared &= !gives_a_part;
            *link = open.link(*link);
        }
        (owner.map(|owner| open.link(owner)), targets)
    }

    /// The names of the struct or the case in `Row(id, name)`, which makes one of them.
    fn names_of_new(&self, node: NodeId) -> Option<Vec<String>> {
        let Kind::Call { callee, .. } = *self.tree.kind(node) else {
            return None;
        };
        let names = self.file.names.globals(callee).to_vec();
        makes_a_value(self.project, &names).then_some(names)
    }

    /// Whether this is a method of a connection or a client from a library that sends what it gets,
    /// as in `conn.execute(sql, params![name])`. Then the name is in the database, and not in the
    /// `conn`.
    fn only_sends(&self, open: &OpenCall) -> bool {
        let name = self.name_of(open.node);
        name.is_some_and(library::only_sends) && {
            let ty = self.project.type_of(self.place(open.args[0]));
            ty.is_some_and(|ty| {
                let is_own = ty.with_target().any(|ty| self.project.is_own(&ty.name));
                library::does_a_job(self.project.libraries(), &ty) && !is_own
            })
        }
    }

    /// Whether this is a method of a library that gives a part of its value, or only says
    /// something about it. In `key.get_mut(&mut list)`, the part is one of the `list`.
    fn only_gives_the_first(&self, call: NodeId) -> bool {
        let effect = self
            .name_of(call)
            .and_then(|name| library::passes(self.project.libraries(), name));
        let calls = self.project.calls();
        let Kind::MethodCall { args, .. } = self.tree.kind(call) else {
            return false;
        };
        matches!(effect, Some(Passes::First | Passes::Nothing))
            && !args
                .iter()
                .any(|&arg| is_lent_to_write(self.project, self.file, arg))
            && calls
                .named_targets(self.project, self.place(call))
                .is_empty()
    }

    /// The functions that a call can run, for [`Call::functions`] and [`Call::is_unclear`].
    fn functions_in(&self, open: &OpenCall) -> (Vec<(usize, NodeId)>, bool) {
        let called = match open.function {
            Some(Value::In(var, ..)) => Some(var),
            _ => None,
        };
        // Most arguments are no functions at all, such as the first one of `map_or`.
        let is_function = |passed: &Passed| {
            let has_none = passed.closures.is_empty() && passed.functions.is_empty();
            !has_none || self.name_of(open.node) == Some("map_or_else")
        };
        let mut arguments = open.passed.iter().skip(usize::from(open.has_receiver));
        let is_unclear = arguments.any(|passed| passed.is_unclear && is_function(passed))
            || called.is_some_and(|var| self.unclear.contains(&var));
        let called = called.and_then(|var| self.functions.get(&var));
        let all = open.passed.iter().map(|passed| &passed.functions);
        let all = all.chain(called).enumerate();
        let functions = all.flat_map(|(number, all)| all.iter().map(move |&f| (number, f)));
        (functions.collect(), is_unclear)
    }

    /// Puts the code of closures here, one after another. While we are in them,
    /// the variables `of` that hold them have none, so that this ends. For `by`, see
    /// [`Builder::closure`].
    fn run_closures(
        &mut self,
        of: &[Var],
        closures: &[NodeId],
        by: Option<(NodeId, usize)>,
        input: impl Fn(NodeId, usize) -> Option<Value>,
    ) -> Vec<Value> {
        let known = of.iter().filter_map(|&var| {
            let known = self.closures.insert(var, Vec::new())?;
            Some((var, known))
        });
        let known: Vec<_> = known.collect();
        let mut results = Vec::new();
        for &closure in closures {
            if self.is_full_of_copies() {
                break;
            }
            results.push(self.closure(closure, by, &input));
        }
        // The first one is right if a variable is in there twice.
        self.closures.extend(known.into_iter().rev());
        results
    }

    /// In `f(#[cfg(unix)] a, b)`, the `b` can also be the first argument.
    fn shift(
        &mut self,
        node: NodeId,
        args: &[NodeId],
        values: &mut [Value],
        changes: &mut Vec<Change>,
    ) {
        let is_conditional = |&arg: &NodeId| self.tree.is_conditional(arg);
        let Some(first) = args.iter().position(is_conditional) else {
            return;
        };
        if let Value::In(var, ..) = self.made_of(node, values[first..].to_vec()) {
            // The mix has no type. The name of the function has none either, so it
            // stands for the mix.
            let name = self.tree.name_node(node);
            values[first..].fill(Value::In(var, name, Path::WHOLE));
        }
        let changed = changes.iter().map(|change| (change.var, change.part));
        let changed: BTreeSet<(Var, Path)> = changed.collect();
        let numbers = first..args.len();
        changes.extend(numbers.flat_map(|argument| {
            let changed = changed.iter();
            changed.map(move |&(var, part)| Change {
                argument,
                at: Path::WHOLE,
                var,
                part,
                is_everything: false,
            })
        }));
    }

    /// Whether a value is a reference that can be used to change something.
    fn is_reference(&mut self, value: Value) -> bool {
        match value {
            Value::In(var, ..) => {
                let is_input = self.notes[var.0 as usize].belongs_to_caller;
                let note = self.note(var);
                is_input || note.is_shared || !note.targets.is_empty() || note.owner.is_some()
            }
            Value::Fixed(_) => false,
        }
    }

    /// Puts the code of a closure here. It can run any number of times. `input`
    /// gives the value of an input, by its node and number. If it is not called here
    /// but passed on, `by` is the call that gets it, and the number of the argument.
    fn closure(
        &mut self,
        node: NodeId,
        by: Option<(NodeId, usize)>,
        input: impl Fn(NodeId, usize) -> Option<Value>,
    ) -> Value {
        let Kind::Closure { params, body, .. } = self.tree.kind(node) else {
            return FIXED;
        };
        let result = self.new_value();
        self.set(node, result, Vec::new());
        let head = self.new_block();
        let after = self.new_block();
        self.go(head, None);
        self.go(after, None);
        self.current = head;
        for (number, &param) in params.iter().enumerate() {
            let Kind::Param { pattern, ty, .. } = *self.tree.kind(param) else {
                continue;
            };
            let mut value = input(param, number).unwrap_or(FIXED);
            let first = self.steps.len();
            let is_pattern = !matches!(self.tree.kind(pattern), Kind::Binding { .. });
            if self.about.through_fields && is_pattern && ty.is_some() {
                // Its type says what is in the fields, and `end` in `|Head { end, .. }: Head|`
                // is only one of those.
                let given = self.new_value();
                self.set(param, given, vec![value]);
                value = Value::In(given, param, Path::WHOLE);
            }
            self.bind(param, pattern, value);
            if let Some((call, argument)) = by {
                let handed = Handed {
                    call,
                    argument,
                    input: Some(number),
                };
                let steps = (first..self.steps.len()).map(|step| (StepId(step as u32), handed));
                self.inputs_of_closures.extend(steps);
                self.hand_over(param, pattern, handed);
            }
        }
        let done = self.new_block();
        self.function_body(*body, result, done);
        self.current = done;
        self.go(head, None);
        self.go(after, None);
        self.current = after;
        Value::In(result, node, Path::WHOLE)
    }

    /// The variables in a pattern also get what a function gives to it.
    fn hand_over(&mut self, param: NodeId, pattern: NodeId, handed: Handed) {
        let bindings = self.tree.inside(pattern);
        let bindings = bindings.filter(|&id| matches!(self.tree.kind(id), Kind::Binding { .. }));
        let vars: Vec<Var> = bindings.filter_map(|id| self.variable(id)).collect();
        if vars.is_empty() {
            return;
        }
        let given = self.new_value();
        self.step(param, Action::Given(given, handed));
        for var in vars {
            let value = Value::In(given, param, Path::WHOLE);
            self.step(param, Action::Add(var, Path::WHOLE, value));
        }
    }

    /// The body of a closure or `async` block, which ends at `after`.
    fn function_body(&mut self, body: NodeId, result: Var, after: usize) {
        let known = self.late.as_ref().map_or(0, Vec::len);
        let last = self.new_block();
        self.exits.push(Exit {
            label: None,
            is_function: true,
            leave: last,
            again: None,
            result,
        });
        let value = self.value(body);
        self.exits.pop();
        self.add(body, result, value);
        self.go(last, None);
        self.current = last;
        self.run_late(known);
        self.go(after, None);
    }

    /// At the end of a function, puts code there that may run last. `known` is how
    /// much of it was there before the function.
    fn run_late(&mut self, known: usize) {
        let Some(mut late) = self.late.take() else {
            return;
        };
        for code in late.drain(known..) {
            if self.is_full_of_copies() {
                break;
            }
            match code {
                Late::Async(node, bodies) => self.run_later(node, bodies),
                Late::Closure(node, given, by) => {
                    self.closure(node, Some(by), |param, _| Some(given.read_at(param)))
                }
                Late::Call(node) => self.value(node),
            };
        }
        self.late = Some(late);
    }

    /// Whether some code uses a value that other code can change at the same time.
    fn uses_shared(&self, code: NodeId) -> bool {
        let is_shared = |var: &Var| {
            let note = &self.notes[var.0 as usize];
            note.is_shared || note.belongs_to_caller
        };
        self.tree.inside(code).any(|id| {
            let is_name = matches!(self.tree.kind(id), Kind::Path { .. });
            let variable = is_name.then(|| self.file.names.variable(id)).flatten();
            let var = variable.and_then(|variable| self.known.get(&variable));
            var.is_some_and(|var| {
                let note = &self.notes[var.0 as usize];
                is_shared(var)
                    || note
                        .targets
                        .iter()
                        .chain(&note.owner)
                        .any(|link| is_shared(&link.to))
            })
        })
    }

    fn macro_call(&mut self, node: NodeId, path: NodeId, args: &'a [NodeId]) -> Value {
        // Your own `todo!` can do anything.
        let name = macro_name(self.project, self.file, path);
        match (name, args) {
            // A `debug_assert` is left out of the real program.
            (Some("assert"), [test, rest @ ..]) => {
                self.check(*test, rest, None);
                return FIXED;
            }
            // From `anyhow` and `eyre`. It returns an error if the test fails.
            (Some("ensure"), [test, rest @ ..]) => {
                let leave = self.failed();
                self.check(*test, rest, Some((node, leave)));
                return FIXED;
            }
            _ => {}
        }
        if matches!(name, Some("stream" | "try_stream")) {
            return self.run_later(node, args);
        }
        if name == Some("try_join") && self.follows_errors() {
            return self.try_join(node, args);
        }
        if self.match_in(node).is_some() {
            let after = self.new_block();
            self.condition(node, after);
            self.go(after, None);
            self.current = after;
            return FIXED;
        }
        if matches!(name, Some("select" | "select_biased")) {
            return self.one_of(node, args);
        }
        if name.is_none() {
            // It can have a `break` or `return` in it.
            let function = self.exits.iter().rposition(|exit| exit.is_function);
            for number in function.unwrap_or_default()..self.exits.len() {
                self.go(self.exits[number].leave, None);
            }
            self.split(None);
            if self.is_outside() {
                let given = given_by_macro(self.project, self.name_of(node).unwrap_or_default());
                self.answers
                    .extend(given.iter().map(|&is_yes| (self.current, is_yes)));
            }
        }
        // Your own `matches!(a, "b")` looks like a `match` with one arm to us.
        let is_match = self.name_of(node) == Some("matches");
        let shown = match name {
            Some(_) => self.tree.shown_in_macro(args),
            None => Vec::new(),
        };
        // `None` for what is there in several ways, as in `format!("{0} {0:?}", x)`.
        let mut ways = HashMap::new();
        for (number, interface) in shown {
            let way = ways.entry(number);
            way.and_modify(|way| *way = None).or_insert(Some(interface));
        }
        let values = args.iter().enumerate().map(|(number, &arg)| {
            let value = match ways.get(&number) {
                _ if is_match => Some(self.maybe(arg)),
                Some(&Some(interface)) => self.as_text(arg, None, interface),
                _ => None,
            };
            (arg, value)
        });
        let values: Vec<_> = values.collect();
        // `write!(out, ..)` changes `out`, like a method.
        let is_write = matches!(name, Some("write" | "writeln"));
        self.add_call(node, values, None, is_write)
    }

    /// The value of `try_join!(a, b)`, which has the data of all, or one of the errors.
    fn try_join(&mut self, node: NodeId, args: &'a [NodeId]) -> Value {
        let values = self.values(args);
        let all = args.iter().zip(&values);
        let data = all.map(|(&arg, &value)| (arg, Some(self.data_in(arg, 0, value))));
        let result = self.add_call(node, data.collect(), None, false);
        values.iter().fold(result, |result, value| {
            self.with_error(node, result, value.part(Path::ERROR))
        })
    }

    /// Stops here after something like `panic!()` or `exit(1)`. The `value` is what the code gives,
    /// which is the error for `bail!(text)`.
    fn end(&mut self, node: NodeId, value: Value) {
        match ends(self.project, self.place(node)) {
            Some((ExitKind::Error, true)) => {
                let leave = self.failed();
                if self.follows_errors() {
                    self.fail_with(node, value);
                }
                self.leave(Some(leave));
            }
            Some((_, true)) => self.leave(None),
            _ => {}
        }
    }

    /// Runs one of the branches of `select!`. What the others wait for can have run too,
    /// as in `select! { _ = timer => a(), _ = read(&mut text) => b() }`.
    fn one_of(&mut self, node: NodeId, all: &[NodeId]) -> Value {
        let result = self.new_value();
        self.set(node, result, Vec::new());
        let (start, after) = (self.new_block(), self.new_block());
        self.go(start, None);
        self.current = start;
        for &code in all {
            let other = self.new_block();
            self.go(other, None);
            self.split(None);
            let is_waiting = matches!(self.tree.kind(code), Kind::If { .. });
            self.other_branches = is_waiting.then_some(start);
            let value = self.value(code);
            self.add(node, result, value);
            self.go(after, None);
            self.current = other;
        }
        self.go(after, None);
        self.current = after;
        Value::In(result, node, Path::WHOLE)
    }

    /// Code in an `async` block or in `stream! { yield x; }`. It may never run to
    /// its end, or not run at all.
    fn run_later(&mut self, node: NodeId, bodies: &'a [NodeId]) -> Value {
        if bodies.iter().any(|&body| self.uses_shared(body))
            && let Some(late) = &mut self.late
        {
            late.push(Late::Async(node, bodies));
        }
        let result = self.new_value();
        let after = self.new_block();
        self.set(node, result, Vec::new());
        self.go(after, None);
        self.split(None);
        for &body in bodies {
            self.function_body(body, result, after);
        }
        self.current = after;
        Value::In(result, node, Path::WHOLE)
    }

    /// Goes on if a test is true, and to `otherwise` if not. That comes with the macro, which then
    /// returns an error with `rest` in it.
    fn check(&mut self, test: NodeId, rest: &[NodeId], otherwise: Option<(NodeId, usize)>) {
        let no = self.new_block();
        self.condition(test, no);
        let yes = self.current;
        self.current = no;
        let values = self.values(rest);
        if let Some((node, _)) = otherwise.filter(|_| self.follows_errors()) {
            let error = self.mixed(node, values);
            self.fail_with(node, error);
        }
        self.leave(otherwise.map(|(_, leave)| leave));
        self.current = yes;
    }

    // Where it goes next

    fn block(
        &mut self,
        node: NodeId,
        label: Option<Span>,
        body: &[NodeId],
        value: Option<NodeId>,
    ) -> Value {
        let Some(label) = label else {
            for &line in body {
                self.line(line);
            }
            return value.map_or(FIXED, |value| self.line(value));
        };
        let result = self.new_value();
        let after = self.new_block();
        self.exits.push(Exit {
            label: Some(self.text(label)),
            is_function: false,
            leave: after,
            again: None,
            result,
        });
        for &line in body {
            self.line(line);
        }
        if let Some(value) = value {
            let value = self.line(value);
            self.set(node, result, vec![value]);
        }
        self.exits.pop();
        self.go(after, None);
        self.current = after;
        Value::In(result, node, Path::WHOLE)
    }

    /// Goes to a new block if a condition is true, and to `no` if not.
    fn condition(&mut self, node: NodeId, no: usize) {
        match self.tree.kind(node) {
            Kind::Binary { op, left, right } if self.text(*op) == "&&" => {
                self.condition(*left, no);
                self.condition(*right, no);
            }
            Kind::Binary { op, left, right } if self.text(*op) == "||" => {
                let (second, yes) = (self.new_block(), self.new_block());
                self.condition(*left, second);
                self.go(yes, None);
                self.current = second;
                self.condition(*right, no);
                self.go(yes, None);
                self.current = yes;
            }
            Kind::Unary { op, value } if self.text(*op) == "!" => {
                let yes = self.new_block();
                self.condition(*value, yes);
                self.go(no, None);
                self.current = yes;
            }
            Kind::LetCondition { pattern, value } => {
                self.let_condition(node, *pattern, *value, no);
            }
            Kind::Macro { .. } if let Some((on, pattern, guard)) = self.match_in(node) => {
                self.let_condition(node, pattern, on, no);
                if let Some(guard) = guard {
                    self.condition(guard, no);
                }
            }
            Kind::Binary { op, left, right } if self.about.compared.contains(&self.place(node)) => {
                let is_same = self.text(*op) == "==";
                let sides = self.values(&[*left, *right]);
                let value = self.ask_about(node, sides, About::Compared);
                self.go(no, Some(Test::is(value, !is_same)));
                self.split(Some(Test::is(value, is_same)));
            }
            Kind::Binary { op, left, right }
                if matches!(self.text(*op), "==" | "!=")
                    && let Some((value, constant)) = self.compared(*left, *right) =>
            {
                let same = Some(Test {
                    value,
                    yes: None,
                    is_fixed: true,
                    fits: Some(constant),
                });
                let (yes, not) = match self.text(*op) {
                    "==" => (same, None),
                    _ => (None, same),
                };
                self.go(no, not);
                self.split(yes);
            }
            Kind::Path { .. } if let Some(test) = self.earlier_test(node) => {
                self.earlier_tests += 1;
                self.condition(test, no);
                self.earlier_tests -= 1;
            }
            _ => {
                let value = self.value(node);
                self.go(no, Some(Test::is(value, false)));
                self.split(Some(Test::is(value, true)));
            }
        }
    }

    /// The code of the test in `let ok = is_known(&name); if ok {}`. Gives `None` if the name
    /// can have changed since then.
    fn earlier_test(&mut self, node: NodeId) -> Option<NodeId> {
        /// How many tests can be made of others, as in `let ok = !is_bad`.
        const MAX_DEPTH: usize = 3;

        if self.earlier_tests == MAX_DEPTH {
            return None;
        }
        let names = &self.file.names;
        let variable = names.variable(node)?;
        let created = names.created_at(variable);
        // After `#[cfg(test)] let ok = true;`, nobody asked anything in that build.
        let is_only = names.otherwise(variable).is_none();
        let is_fixed = matches!(
            self.tree.kind(created),
            Kind::Binding { mutable: false, .. }
        );
        if !is_only || !is_fixed {
            return None;
        }
        let around = self.tree.around(created).next()?;
        let Kind::Let {
            value: Some(test), ..
        } = *self.tree.kind(around)
        else {
            return None;
        };
        let is_test = matches!(
            self.tree.kind(test),
            Kind::Binary { .. }
                | Kind::Call { .. }
                | Kind::Macro { .. }
                | Kind::MethodCall { .. }
                | Kind::OrReturn { .. }
                | Kind::Unary { .. }
        );
        let mut used = self.tree.inside(test).filter_map(|id| names.variable(id));
        let changed = self.changed_inside.take();
        let changed =
            changed.unwrap_or_else(|| changed_inside(self.project, self.file, self.function));
        let mut is_same = |used: VariableId| {
            let created = names.created_at(used);
            let is_fixed = matches!(
                self.tree.kind(created),
                Kind::Binding { mutable: false, .. }
            );
            // `for user in users.iter_mut()` needs no `mut` to change the `user`.
            is_fixed
                && !is_a_way_to_change(self.tree, created)
                && !changed.contains(&used)
                && self.variable(created).is_none_or(|var| {
                    let note = &self.notes[var.0 as usize];
                    !note.is_shared && !note.belongs_to_caller && note.targets.is_empty()
                })
        };
        let is_same = used.all(|used| names.each_version(used).all(&mut is_same));
        self.changed_inside = Some(changed);
        (is_test && is_same).then_some(test)
    }

    /// The value, pattern and guard of a `matches!`, which is the same as `if let a = x`.
    /// Gives `None` for any other macro, and if we could not read what is in it.
    fn match_in(&self, node: NodeId) -> Option<(NodeId, NodeId, Option<NodeId>)> {
        let Kind::Macro { path, args } = self.tree.kind(node) else {
            return None;
        };
        let is_ours = macro_name(self.project, self.file, *path) == Some("matches");
        let [only] = args[..] else {
            return None;
        };
        let Kind::Match { on, arms } = self.tree.kind(only) else {
            return None;
        };
        match arms[..] {
            [arm] if is_ours => match *self.tree.kind(arm) {
                Kind::Arm { pattern, guard, .. } => Some((*on, pattern, guard)),
                _ => None,
            },
            _ => None,
        }
    }

    /// The value and the constant in `sort == "name"`. Gives `None` if both can be anything.
    fn compared(&mut self, left: NodeId, right: NodeId) -> Option<(Value, NodeId)> {
        let has_own = |node| {
            self.about
                .fields
                .has_own_equality(self.project, self.place(node))
        };
        if has_own(left) || has_own(right) {
            return None;
        }
        let is_constant = |node| fixed::is_a_constant(self.project, self.place(node));
        let (other, constant) = match (is_constant(left), is_constant(right)) {
            (false, true) => (left, right),
            (true, false) => (right, left),
            _ => return None,
        };
        Some((self.value(other), constant))
    }

    fn place(&self, node: NodeId) -> Place {
        Place {
            file: self.file_id,
            node,
        }
    }

    fn let_condition(&mut self, node: NodeId, pattern: NodeId, code: NodeId, no: usize) {
        let other_branches = self.other_branches.take();
        let value = self.value(code);
        if let Some(start) = other_branches {
            self.go(start, None);
            self.split(None);
        }
        let [yes, not] = self.tests(pattern, value);
        self.go(no, not);
        self.split(yes);
        self.bind(node, pattern, value);
    }

    /// What is known if a value fits a pattern, and if it does not.
    fn tests(&self, pattern: NodeId, value: Value) -> [Option<Test>; 2] {
        // Another error than `Err(Error::Closed)` does not mean that it is `Ok`.
        let not = self.is_yes(pattern).filter(|_| self.fits_any(pattern));
        let not = not.map(|yes| Test::is(value, !yes));
        [self.fits(pattern, value), not]
    }

    /// What is known if a value fits a pattern.
    fn fits(&self, pattern: NodeId, value: Value) -> Option<Test> {
        let yes = self.is_yes(pattern);
        let is_fixed = fixed::is_a_fixed_pattern(self.project, self.place(pattern));
        (yes.is_some() || is_fixed || letters::has_a_character(self.tree, pattern)).then_some(
            Test {
                value,
                yes,
                is_fixed,
                fits: Some(pattern),
            },
        )
    }

    /// Whether a pattern such as `Err(_)` fits every `Err`.
    fn fits_any(&self, pattern: NodeId) -> bool {
        let Kind::Pattern { parts, .. } = self.tree.kind(pattern) else {
            return true;
        };
        parts.iter().all(|&part| match self.tree.kind(part) {
            Kind::Binding { inner, .. } => inner.is_none(),
            Kind::Pattern { path: None, parts } => parts.is_empty(),
            _ => false,
        })
    }

    /// Whether a pattern is for `true`, `Ok` or `Some`, or for the other one.
    fn is_yes(&self, pattern: NodeId) -> Option<bool> {
        let path = match self.tree.kind(pattern) {
            Kind::Pattern { path, .. } => (*path)?,
            Kind::Literal(Literal::Bool) => {
                return Some(self.text(self.tree.node(pattern).span) == "true");
            }
            _ => pattern,
        };
        match self.file.names.globals(path) {
            [name] if name == "Ok" || name == "Some" => Some(true),
            [name] if name == "Err" || name == "None" => Some(false),
            _ => None,
        }
    }

    fn if_else(
        &mut self,
        node: NodeId,
        condition: NodeId,
        then: NodeId,
        otherwise: Option<NodeId>,
    ) -> Value {
        let result = self.new_value();
        let (no, after) = (self.new_block(), self.new_block());
        self.condition(condition, no);
        let value = self.value(then);
        self.set(then, result, vec![value]);
        self.go(after, None);
        self.current = no;
        if let Some(otherwise) = otherwise {
            let value = self.value(otherwise);
            self.set(otherwise, result, vec![value]);
        }
        self.go(after, None);
        self.current = after;
        Value::In(result, node, Path::WHOLE)
    }

    /// Whether this is `check.then(|| value)` or `check.then_some(value)`.
    fn is_like_if(&self, call: NodeId, check: NodeId, value: NodeId) -> bool {
        let ty = self.project.type_of(self.place(check));
        if ty.is_some_and(|ty| ty.name != "bool") {
            return false;
        }
        // The project can have a method with the same name.
        let is_from_rust = |id| {
            let name = self.name_of(id);
            name.is_some_and(|name| self.project.named(name).is_empty())
        };
        let is_it = match (self.name_of(call), self.tree.kind(value)) {
            (Some("then"), Kind::Closure { params, .. }) => params.is_empty(),
            // Rust works the value out before it looks at the check, so nothing in there can
            // do harm.
            (Some("then_some"), _) => self.tree.inside(value).all(|id| match self.tree.kind(id) {
                Kind::MethodCall { .. } => {
                    self.name_of(id)
                        .is_some_and(|name| self.project.effect_of(name).is(CallFact::OnlyShows))
                        && is_from_rust(id)
                }
                Kind::Path { .. } | Kind::Field { .. } | Kind::Borrow { .. } => true,
                kind => matches!(kind, Kind::Literal(_)),
            }),
            _ => false,
        };
        is_it && is_from_rust(call)
    }

    fn if_then(&mut self, node: NodeId, condition: NodeId, then: NodeId) -> Value {
        let result = self.new_value();
        let after = self.new_block();
        self.condition(condition, after);
        let values = match self.tree.kind(then) {
            Kind::Closure { .. } => self.run_closures(&[], &[then], None, |_, _| None),
            _ => vec![self.value(then)],
        };
        self.set(then, result, values);
        self.go(after, None);
        self.current = after;
        Value::In(result, node, Path::WHOLE)
    }

    fn match_arms(&mut self, node: NodeId, on: NodeId, arms: &[NodeId]) -> Value {
        let value = self.value(on);
        let result = self.new_value();
        let after = self.new_block();
        let from = self.current;
        let starts: Vec<usize> = arms.iter().map(|_| self.new_block()).collect();
        for (number, &arm) in arms.iter().enumerate() {
            let Kind::Arm {
                pattern,
                guard,
                body,
            } = *self.tree.kind(arm)
            else {
                continue;
            };
            let test = self.fits(pattern, value);
            self.current = from;
            self.go(starts[number], test);
            self.current = starts[number];
            self.bind(pattern, pattern, value);
            if let Some(guard) = guard {
                let next = starts.get(number + 1).copied();
                let no = next.unwrap_or_else(|| self.new_block());
                self.condition(guard, no);
            }
            let value = self.value(body);
            self.set(body, result, vec![value]);
            self.go(after, None);
        }
        self.current = after;
        Value::In(result, node, Path::WHOLE)
    }

    fn repeat(
        &mut self,
        node: NodeId,
        label: Option<Span>,
        body: NodeId,
        head: Option<Head>,
    ) -> Value {
        let is_endless = head.is_none();
        let result = self.new_value();
        let (start, after) = (self.new_block(), self.new_block());
        self.go(start, None);
        self.current = start;
        match head {
            Some(Head::While(condition)) => self.condition(condition, after),
            Some(Head::For(pattern, value)) => {
                self.go(after, None);
                self.split(None);
                self.bind(node, pattern, value);
                self.is_one_of_several(pattern);
            }
            None => {}
        }
        self.exits.push(Exit {
            label: label.map(|label| self.text(label)),
            is_function: false,
            leave: after,
            again: Some(start),
            result,
        });
        self.value(body);
        self.exits.pop();
        self.go(start, None);
        // What runs at the same time also gets what an endless loop sends.
        if is_endless && self.late.as_ref().is_some_and(|late| !late.is_empty()) {
            self.go(after, None);
        }
        self.current = after;
        Value::In(result, node, Path::WHOLE)
    }

    /// Where a `return` goes.
    fn function_end(&self) -> usize {
        let exit = self.exits.iter().rfind(|exit| exit.is_function);
        exit.map_or(END, |exit| exit.leave)
    }

    /// Whether this is code where a `?` gives the answer of the whole function, so not in a
    /// closure. See [`answers_of`].
    fn is_outside(&self) -> bool {
        let functions = self.exits.iter().filter(|exit| exit.is_function);
        self.has_answers && functions.count() == 1
    }

    /// Where a `?` goes. That is a no of the function.
    fn failed(&mut self) -> usize {
        let leave = self.function_end();
        if !self.is_outside() {
            return leave;
        }
        let no = self.new_block();
        self.answers.push((no, false));
        let current = std::mem::replace(&mut self.current, no);
        self.go(leave, None);
        self.current = current;
        no
    }

    /// `return` and `break`. Without a label, it leaves the closest one that
    /// `fits`.
    fn jump(
        &mut self,
        node: NodeId,
        label: Option<Span>,
        value: Option<NodeId>,
        fits: impl Fn(&Exit) -> bool,
    ) {
        let value = value.map(|value| self.value(value));
        let label = label.map(|label| self.text(label));
        let mut exits = self.exits.iter().rev();
        let exit = exits.find(|exit| match label {
            Some(_) => exit.label == label,
            None => fits(exit),
        });
        let Some(&Exit { leave, result, .. }) = exit else {
            return self.leave(None);
        };
        if let Some(value) = value {
            self.add(node, result, value);
        }
        self.leave(Some(leave));
    }

    fn create(
        &mut self,
        node: NodeId,
        pattern: NodeId,
        value: Option<NodeId>,
        otherwise: Option<NodeId>,
    ) {
        let Some(code) = value else {
            return;
        };
        let Some(otherwise) = otherwise else {
            return self.bind_code(node, pattern, code);
        };
        let value = self.value(code);
        let [yes, not] = self.tests(pattern, value);
        let from = self.current;
        self.split(not);
        self.value(otherwise);
        self.leave(None);
        self.current = from;
        self.split(yes);
        self.bind(node, pattern, value);
    }

    fn assign(&mut self, node: NodeId, target: NodeId, from: Value, is_added: bool) {
        let from = self.if_picked(target, from);
        match self.tree.kind(target) {
            Kind::List { items } => {
                let is_tuple = self.is_tuple(target);
                for (number, &item) in items.iter().enumerate() {
                    let from = match is_tuple {
                        true => from.part(self.about.fields.part(&number.to_string())),
                        false => from,
                    };
                    self.assign(node, item, from, is_added);
                }
            }
            Kind::Path { .. } if !is_added => {
                if let Some(var) = self.variable(target) {
                    self.set(node, var, vec![from]);
                }
            }
            _ => {
                let place = match self.set_through_a_method(target) {
                    // For us, `*request.uri_mut() = a` is `request.uri_mut(a)`.
                    Some((call, receiver)) => {
                        self.add_call(call, vec![(receiver, None)], Some(from), true)
                    }
                    None if self.is_full() => FIXED,
                    // Nothing reads it here, so it is not like other picked code.
                    None => self.value_of(target),
                };
                // But `left -= 4` reads what was in there.
                if is_added {
                    self.if_picked(target, place);
                }
                // `user.name = a` leaves nothing of the old name.
                let replaced = match (self.tree.kind(target), place) {
                    (Kind::Field { .. }, Value::In(var, ..)) if !is_added => Some(var),
                    _ => None,
                };
                for link in self
                    .behind(place, true)
                    .into_iter()
                    .filter(|link| !link.is_shared)
                {
                    let (var, part) = (link.to, link.part);
                    let is_all_new = !part.is_vague() && !link.is_an_item;
                    self.link_part(var, part, from);
                    let action = match replaced == Some(var) && is_all_new {
                        true => Action::Replace(var, target, part, from),
                        false => Action::Add(var, part, from),
                    };
                    self.step(node, action);
                }
            }
        }
    }

    /// The call and the `request` in `*request.uri_mut() = a`.
    fn set_through_a_method(&self, target: NodeId) -> Option<(NodeId, NodeId)> {
        let Kind::Unary { value: call, .. } = self.tree.kind(target) else {
            return None;
        };
        let Kind::MethodCall { receiver, .. } = self.tree.kind(*call) else {
            return None;
        };
        let is_it = matches!(self.name_of(*call), Some("uri_mut" | "url_mut"));
        is_it.then_some((*call, *receiver))
    }

    // The end

    /// Leaves out blocks that never run, and numbers the others so that a block
    /// comes before those it leads to, except in a loop.
    fn finish(self, result: Var) -> Graph {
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
}

/// Whether a function gives something like a `Result<bool, Error>`.
fn answers_inside(tree: &Tree, function: NodeId) -> bool {
    let Kind::Function {
        result: Some(result),
        ..
    } = *tree.kind(function)
    else {
        return false;
    };
    let is_named =
        |node: NodeId, name| tree.kind(node).name().map(|name| tree.text(name)) == Some(name);
    matches!(tree.kind(result), Kind::NamedType { types, .. }
        if types.first().is_some_and(|&inside| is_named(inside, "bool")))
}

/// The code that gives the result of a function, if that is a yes or a no. In
/// `if name.is_empty() { return false; } name.len() < 9`, those are the `false` and the
/// comparison.
fn answers_of(tree: &Tree, function: NodeId) -> HashSet<NodeId> {
    let mut found = HashSet::new();
    let Kind::Function {
        body: Some(body),
        result: Some(result),
        ..
    } = *tree.kind(function)
    else {
        return found;
    };
    let result = tree.kind(result).name().map_or("", |name| tree.text(name));
    if !matches!(result, "bool" | "Option") && !library::can_have_an_error(result) {
        return found;
    }
    // The ends, and everything where a `return` can be.
    let mut ends = vec![body];
    let mut todo = vec![body];
    while let Some(node) = todo.pop() {
        match *tree.kind(node) {
            Kind::Closure { .. } | Kind::Async { .. } | Kind::Function { .. } => continue,
            Kind::Return { value: Some(value) } => ends.push(value),
            // In `if_chain! { .. then { return true; } }`, we cannot read when it says that.
            Kind::Macro { .. } => {
                let words = tree.tokens(tree.node(node).span).iter();
                let words = words.filter(|&&word| tree.text(word) == "return");
                let inside = tree.inside(node).map(|id| tree.kind(id));
                let known = inside.filter(|kind| matches!(kind, Kind::Return { .. }));
                if words.count() != known.count() {
                    return HashSet::new();
                }
            }
            _ => {}
        }
        tree.each_child(node, &mut |child| todo.push(child));
    }
    while let Some(node) = ends.pop() {
        match tree.kind(node) {
            // With a label, a `break` can give the value too.
            Kind::Block {
                label: None, value, ..
            } => ends.extend(value),
            Kind::If {
                then, otherwise, ..
            } => {
                ends.push(*then);
                ends.extend(otherwise);
            }
            Kind::Match { arms, .. } => ends.extend(arms),
            Kind::Arm { body, .. } => ends.push(*body),
            _ => {
                found.insert(node);
            }
        }
    }
    found
}

/// Whether a new name can change what it is about, as `user` in `for user in users.iter_mut()`
/// or in `let user = list.get_mut(0)?`.
fn is_a_way_to_change(tree: &Tree, created: NodeId) -> bool {
    let sources = tree.around(created).map(|id| match *tree.kind(id) {
        Kind::Let { value, .. } => value,
        Kind::LetCondition { value, .. } => Some(value),
        Kind::For { over, .. } => Some(over),
        Kind::Match { on, .. } => Some(on),
        // `users.iter_mut().for_each(|user| ..)`
        Kind::MethodCall { receiver, .. } => Some(receiver),
        _ => None,
    });
    let source = sources.flatten().next();
    source.is_some_and(|id| tree.text(tree.node(id).span).contains("mut"))
}

/// The variables with a part that the function changes, as in `user.name = name` and
/// `user.name.push('a')`.
fn changed_inside(project: &Project, file: &File, function: NodeId) -> HashSet<VariableId> {
    let tree = &file.tree;
    let changed = tree.inside(function).filter_map(|id| match tree.kind(id) {
        Kind::Assign { target, .. } => Some(*target),
        Kind::Borrow {
            value,
            mutable: true,
            ..
        } => Some(*value),
        Kind::MethodCall {
            receiver, method, ..
        } if project.effect_of(tree.text(*method)).is(CallFact::Fills) => Some(*receiver),
        _ => None,
    });
    let of = changed.filter_map(|mut node| {
        loop {
            node = match *tree.kind(node) {
                Kind::Field { of, .. } | Kind::Index { of, .. } => of,
                Kind::Unary { value, .. } => value,
                Kind::MethodCall { receiver, .. } => receiver,
                _ => return file.names.variable(node),
            }
        }
    });
    of.collect()
}

/// What a function can give in the middle of a macro. That is a yes or a no, see
/// [`Graph::answers`]. One of a library only stops with an error, as `ensure!` does.
fn given_by_macro(project: &Project, name: &str) -> &'static [bool] {
    let mut seen = HashSet::from([name]);
    let mut todo = vec![name];
    while let Some(name) = todo.pop() {
        for at in project.macros(name) {
            let tree = &project.file(at.file).tree;
            let mut words = tree.tokens(tree.node(at.node).span).iter();
            while let Some(&word) = words.next() {
                let mut rest = words.clone().map(|&word| tree.text(word));
                match (tree.text(word), rest.next()) {
                    ("return", Some("false" | "None"))
                        if matches!(rest.next(), None | Some("}" | ";" | ",")) => {}
                    ("return", Some("Err")) => {}
                    ("return", _) => return &[true, false],
                    // `macro_rules! stop { () => { yes!() } }`
                    (other, Some("!"))
                        if !project.macros(other).is_empty() && seen.insert(other) =>
                    {
                        todo.push(other);
                    }
                    _ => {}
                }
            }
        }
    }
    &[false]
}

/// What decides whether a loop goes on.
enum Head {
    While(NodeId),
    /// The pattern and the list.
    For(NodeId, Value),
}

/// A call that has no step yet.
struct OpenCall {
    node: NodeId,
    /// The code of each argument. The receiver of a method is the first one.
    args: Vec<NodeId>,
    has_receiver: bool,
    /// For `run(x)` where `run` is a variable, what `run` is.
    function: Option<Value>,
    /// What each argument is. For a closure that ran, that is what it gave back.
    values: Vec<Value>,
    /// What each argument can run.
    passed: Vec<Passed>,
    /// See [`Graph::keeps_fields`].
    keeps_fields: bool,
    /// Where in its first argument the result is, if it has the same fields as what is there.
    part: Option<Path>,
}

impl OpenCall {
    fn receiver(&self) -> Option<&NodeId> {
        self.args.first().filter(|_| self.has_receiver)
    }

    /// The same link for the result, which can have other fields.
    fn link(&self, link: Link) -> Link {
        match self.part {
            Some(part) => Link {
                part: link.part.then(part),
                ..link
            },
            None => link.vague(),
        }
    }
}

/// What an argument can run.
#[derive(Default)]
struct Passed {
    /// The variables that hold them.
    of: Vec<Var>,
    closures: Vec<NodeId>,
    functions: Vec<NodeId>,
    /// Whether it can only be one of these closures.
    is_all: bool,
    /// Whether it can be something else than these closures and functions.
    is_unclear: bool,
    /// Whether there is no other code to run, as in `Box::new(|x| x + 1)`.
    is_plain: bool,
}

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
                "go(1), result -> 3",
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
        assert_eq!(
            blocks("fn f() { return; end() }"),
            [" -> 1", " -> 2", " -> "]
        );
    }
}
