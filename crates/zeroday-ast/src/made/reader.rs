//! Goes through the calls of macros in one file, and says what each of them makes.

use std::cell::OnceCell;
use std::collections::{BTreeSet, HashMap};
use std::sync::OnceLock;

use super::inputs::{Inputs, Turn};
use super::words::{CallInRule, Rules, Word, Words};
use super::{Home, Use, Value, is_function, is_macro_rules, name_of, written};
use crate::calls::has_one_rule;
use crate::for_others::modules_of;
use crate::names::join;
use crate::project::{File, FileId, Place, Project};
use crate::{Kind, NodeId, Span, Tree};

/// How many names we look at in one file, for all macros that it uses. Real files have a
/// few, and somebody can use a very large macro thousands of times.
const MAX_IN_FILE: usize = 10_000;

/// The same for what their inputs are. A `check!(1, 2, 3)` has many of these and makes no name.
const MAX_VALUES_IN_FILE: usize = 50_000;

/// How many words the macros of one file can give to each other, and how many more each macro of it
/// that nobody calls. One that calls itself for the rest of its input reads a long list many times.
const MAX_WORDS_IN_FILE: usize = 300_000;

/// How many calls in other macros the macros of one file can lead to. Several can have the same name,
/// and if each of them calls that name again, there are more and more calls.
const MAX_CALLS_IN_FILE: usize = 100_000;

/// Longer texts are never a name or a type that we know.
const MAX_TEXT: usize = 200;

/// Everything that a file gets from macros.
#[derive(Default)]
pub struct Found {
    pub functions: Vec<One>,
    /// Code in a macro with one of its full names.
    pub names: Vec<(Place, String, Version)>,
    /// Functions and types with their full name.
    pub defined: Vec<(String, Place)>,
    pub types: Vec<String>,
    /// For each macro, which rule it was and what `$name` is there.
    pub values: Vec<(Place, usize, String, Value)>,
    /// Macros with a call that we could read.
    pub used: Vec<Place>,
    /// Macros with a call that we could not read.
    pub cut: Vec<Place>,
}

/// Where the name of some code in a macro is from.
pub struct Version {
    pub by: Use,
    /// For `make! { struct User { .. } }`, the type as it is in the call.
    pub given: Option<Place>,
}

/// One function that a file gets from a macro.
pub struct One {
    pub home: Home,
    pub name: String,
    pub function: Place,
    pub by: Option<Use>,
    pub is_given: bool,
    pub is_sure: bool,
}

/// Something in the code of a `macro_rules`.
struct InMacro {
    node: NodeId,
    /// For a method, the type in `impl $ty { .. }`.
    ty: Option<NodeId>,
    /// Whether this is a method of `impl Trait for $ty`.
    /// [`Calls`](crate::Calls) finds those by the trait.
    is_of_trait: bool,
    /// The function that it is in.
    function: Option<NodeId>,
}

/// A call of another macro of the project, or of the same one.
struct Inner {
    call: InMacro,
    definitions: Vec<Place>,
    /// `None` if its words are not clear.
    place: Option<CallInRule>,
}

/// What we know about a `macro_rules`.
pub struct Maker<'t> {
    pub rules: Rules<'t>,
    functions: Vec<InMacro>,
    types: Vec<InMacro>,
    calls: Vec<Inner>,
    /// For each rule, the inputs that only another macro gets, as `$rest` in `make!($($rest)*)`.
    passed_on: Vec<BTreeSet<&'t str>>,
    /// Whether it always makes the same ones.
    has_one_rule: bool,
    /// Whether several are like `fn $name()`. Then any of them can have a name that it gets.
    has_several_names: bool,
    /// Whether what it makes gets a name from the call.
    pub takes_names: bool,
    codes: OnceLock<Codes>,
}

/// The code in a call or a macro, by its place in the text.
#[derive(Default)]
struct Codes {
    all: HashMap<Span, NodeId>,
    /// The types, by the place of their name.
    types: HashMap<Span, NodeId>,
}

impl Codes {
    fn of(tree: &Tree, root: NodeId) -> Self {
        let mut codes = Codes::default();
        for node in tree.inside(root) {
            codes.all.entry(tree.node(node).span).or_insert(node);
            if let Kind::TypeDef { name, .. } | Kind::Interface { name, .. } = tree.kind(node) {
                codes.types.entry(*name).or_insert(node);
            }
        }
        codes
    }
}

impl<'t> Maker<'t> {
    pub fn new(project: &'t Project, definition: Place) -> Self {
        let tree = &project.file(definition.file).tree;
        let rules = Rules::of(tree, definition);
        let [functions, types, calls] = items_in(tree, definition.node);
        let calls = calls.into_iter().filter_map(|call| {
            let Kind::Macro { path, .. } = tree.kind(call.node) else {
                return None;
            };
            let name = Place {
                node: *path,
                ..definition
            };
            let definitions = project.macro_definitions(name);
            let place = rules.call_at(tree.node(call.node).span);
            (!definitions.is_empty()).then_some(Inner {
                call,
                definitions,
                place,
            })
        });
        let calls: Vec<Inner> = calls.collect();
        let is_given =
            |one: &&InMacro| !one.is_of_trait && name_of(tree, one.node).starts_with('$');
        let is_from_call = |id: NodeId| name_of(tree, id).starts_with('$');
        let mut all = functions.iter().chain(&types);
        let takes_names = all.any(|one| {
            let mut parts = parts_of(tree, one.node).into_iter();
            is_from_call(one.node)
                || one.ty.is_some_and(is_from_call)
                || parts.any(|part| is_from_call(part.node))
        });
        let spans: Vec<Span> = calls
            .iter()
            .map(|one| tree.node(one.call.node).span)
            .collect();
        Maker {
            passed_on: (0..rules.all.len())
                .map(|rule| rules.only_in(rule, &spans))
                .collect(),
            rules,
            has_one_rule: has_one_rule(tree, definition.node),
            has_several_names: functions.iter().filter(is_given).count() > 1,
            functions,
            types,
            calls,
            takes_names,
            codes: OnceLock::new(),
        }
    }

    /// The other macros that it calls.
    pub fn others(&self) -> impl Iterator<Item = Place> {
        let all = self.calls.iter();
        all.flat_map(|one| one.definitions.iter().copied())
    }
}

/// A field or case of a type.
struct Part {
    node: NodeId,
    number: usize,
    /// The case that a field is in.
    case: Option<NodeId>,
}

fn parts_of(tree: &Tree, ty: NodeId) -> Vec<Part> {
    let Kind::TypeDef { parts, .. } = tree.kind(ty) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for (number, &node) in parts.iter().enumerate() {
        let case = None;
        found.push(Part { node, number, case });
        if let Kind::Variant { parts, .. } = tree.kind(node) {
            let parts = parts.iter().enumerate();
            found.extend(parts.map(|(number, &field)| Part {
                node: field,
                number,
                case: Some(node),
            }));
        }
    }
    found
}

/// The functions, the types and the calls of macros in a `macro_rules`. Has no functions and types
/// inside of another function or module.
fn items_in(tree: &Tree, definition: NodeId) -> [Vec<InMacro>; 3] {
    let [mut functions, mut types, mut calls] = [const { Vec::new() }; 3];
    let mut todo = vec![InMacro {
        node: definition,
        ty: None,
        is_of_trait: false,
        function: None,
    }];
    while let Some(one) = todo.pop() {
        let node = one.node;
        let mut inner = |ty, is_of_trait, function| {
            tree.each_child(node, &mut |node| {
                todo.push(InMacro {
                    node,
                    ty,
                    is_of_trait,
                    function,
                });
            });
        };
        let InMacro {
            ty,
            is_of_trait,
            function,
            ..
        } = one;
        match *tree.kind(node) {
            Kind::Function { body, .. } => {
                if body.is_some() {
                    inner(None, false, function.or(Some(node)));
                    if function.is_none() {
                        functions.push(one);
                    }
                }
            }
            Kind::TypeDef { .. } | Kind::Interface { .. } => {
                if function.is_none() {
                    types.push(one);
                }
            }
            Kind::Module { .. } => {}
            Kind::Impl {
                target, interface, ..
            } if function.is_none() => inner(Some(target), interface.is_some(), None),
            Kind::Macro { .. } => {
                inner(ty, is_of_trait, function);
                calls.push(one);
            }
            _ => inner(ty, is_of_trait, function),
        }
    }
    [functions, types, calls]
}

/// Goes through the calls of macros in one file.
pub struct Reader<'p> {
    project: &'p Project,
    id: FileId,
    file: &'p File,
    makers: &'p HashMap<Place, Maker<'p>>,
    pub found: Found,
    /// How many more names there is room for.
    left: usize,
    /// The same for what the inputs of macros are.
    values_left: usize,
    /// How many more words we read of what macros give to each other.
    words_left: usize,
    /// How many more calls in other macros we read.
    calls_left: usize,
}

/// One call of a macro.
struct Call<'p> {
    /// The call in the code of the project, also if this one is in the macro that it calls.
    outer: Place,
    /// Which one it is of all that this leads to.
    step: u32,
    /// Whether it is the one in the code of the project.
    is_first: bool,
    /// The macro.
    definition: Place,
    maker: &'p Maker<'p>,
    /// Where the things that it makes belong to.
    here: Vec<Home>,
    /// Whether it always makes the same, for every build.
    is_sure: bool,
}

/// A call, and what each `$name` is in it.
#[derive(Clone, Copy)]
struct Given<'c, 'p> {
    call: &'c Call<'p>,
    /// The rule that it uses.
    rule: usize,
    inputs: &'c Inputs<'p>,
    /// The code of the call in the project.
    codes: &'c OnceCell<Codes>,
}

impl<'p> Reader<'p> {
    pub fn new(project: &'p Project, id: FileId, makers: &'p HashMap<Place, Maker<'p>>) -> Self {
        Reader {
            project,
            id,
            file: project.file(id),
            makers,
            found: Found::default(),
            left: MAX_IN_FILE,
            values_left: MAX_VALUES_IN_FILE,
            words_left: MAX_WORDS_IN_FILE,
            calls_left: MAX_CALLS_IN_FILE,
        }
    }

    /// Reads every call that is not in a macro itself.
    pub fn read(&mut self) {
        let tree = &self.file.tree;
        for node in tree.nodes() {
            let Kind::Macro { path, .. } = tree.kind(node) else {
                continue;
            };
            let file = self.id;
            let definitions = self.project.macro_definitions(Place { file, node: *path });
            let is_own = definitions.iter().any(|at| self.makers.contains_key(at));
            if is_own && !tree.around(node).any(|id| is_macro_rules(tree, id)) {
                self.read_call(node, &definitions, definitions.len() == 1);
            }
        }
    }

    /// Reads the calls in a macro that nobody calls, as far as we can see. They could still be there.
    pub fn read_inside(&mut self, definition: Place) {
        let makers = self.makers;
        let calls = makers
            .get(&definition)
            .into_iter()
            .flat_map(|one| &one.calls);
        for inner in calls {
            self.read_call(inner.call.node, &inner.definitions, false);
        }
    }

    fn read_call(&mut self, node: NodeId, definitions: &[Place], is_sure: bool) {
        let tree = &self.file.tree;
        let outer = Place {
            file: self.id,
            node,
        };
        let codes = OnceCell::new();
        let mut step = 0;
        let mut todo = Vec::new();
        for &definition in definitions {
            let Some(maker) = self.makers.get(&definition) else {
                continue;
            };
            let makes_none = maker.functions.is_empty() && maker.types.is_empty();
            let here = match makes_none && maker.calls.is_empty() {
                true => Vec::new(),
                false => self.home_of(node),
            };
            let call = Call {
                outer,
                step,
                is_first: true,
                definition,
                maker,
                here,
                is_sure,
            };
            todo.push((call, Words::in_call(tree, outer)));
            step += 1;
        }
        while let Some((call, words)) = todo.pop() {
            if self.left == 0 || self.calls_left == 0 && !call.is_first {
                self.found.cut.push(call.definition);
                continue;
            }
            let Some((rule, inputs)) = words.and_then(|words| call.maker.rules.inputs(words))
            else {
                self.found.cut.push(call.definition);
                self.add_guesses(&call);
                continue;
            };
            self.found.used.push(call.definition);
            let given = Given {
                call: &call,
                rule,
                inputs: &inputs,
                codes: &codes,
            };
            self.add_exactly(&given);
            if self.left == 0 {
                self.found.cut.push(call.definition);
            }
            for (inner, here, words) in self.calls_in(&given) {
                let count = inner.definitions.len();
                self.calls_left = self.calls_left.saturating_sub(count);
                if self.calls_left == 0 {
                    self.found.cut.extend(&inner.definitions);
                    continue;
                }
                for &definition in &inner.definitions {
                    let Some(maker) = self.makers.get(&definition) else {
                        continue;
                    };
                    let next = Call {
                        outer,
                        step,
                        is_first: false,
                        definition,
                        maker,
                        here: here.clone(),
                        is_sure: call.is_sure && inner.definitions.len() == 1,
                    };
                    todo.push((next, words.clone()));
                    step += 1;
                }
            }
        }
    }

    /// Where the things belong to that a macro makes at this place.
    fn home_of(&self, node: NodeId) -> Vec<Home> {
        let (file, tree) = (self.file, &self.file.tree);
        let is_home = |&id: &NodeId| {
            let kind = tree.kind(id);
            is_function(tree, id) || matches!(kind, Kind::Impl { .. } | Kind::Interface { .. })
        };
        match tree.around(node).find(is_home) {
            // `impl Store { make!(save); }` gives the `Store` a method.
            Some(node) if !is_function(tree, node) => {
                named(file.names.globals(match tree.kind(node) {
                    Kind::Impl { target, .. } => *target,
                    _ => node,
                }))
            }
            Some(node) => vec![Home::Function(Place {
                file: self.id,
                node,
            })],
            None => {
                let modules = modules_of(file, node).into_iter();
                modules.map(|name| Home::Named(name.to_owned())).collect()
            }
        }
    }

    /// Counts what is new. Gives `false` if there is no more room.
    fn has_room(&mut self, count: usize) -> bool {
        self.left = self.left.saturating_sub(1 + count);
        self.left > 0
    }

    /// The calls of other macros in the rule that a call uses, with what they get and where the
    /// things belong to that they make.
    fn calls_in<'c>(
        &mut self,
        given: &Given<'_, 'p>,
    ) -> Vec<(&'c Inner, Vec<Home>, Option<Words<'p>>)>
    where
        'p: 'c,
    {
        let call = given.call;
        let maker = call.maker;
        let mut found = Vec::new();
        for inner in &maker.calls {
            let place = inner.place.as_ref();
            if place.is_some_and(|place| place.rule != given.rule) {
                continue;
            }
            let left = &mut self.words_left;
            let all = place.and_then(|place| maker.rules.given_to(place, given.inputs, left));
            let Some(all) = all else {
                found.push((inner, call.here.clone(), None));
                continue;
            };
            for (turn, words) in all {
                let here = match (inner.call.function, inner.call.ty) {
                    (Some(node), _) => vec![Home::Function(Place {
                        node,
                        ..call.definition
                    })],
                    (None, Some(ty)) => self.types_from(given, ty, &turn),
                    (None, None) => call.here.clone(),
                };
                found.push((inner, here, Some(words)));
            }
        }
        found
    }

    /// Adds what a macro makes if we know what each `$name` is.
    fn add_exactly(&mut self, given: &Given<'_, 'p>) {
        let Given {
            call, rule, inputs, ..
        } = *given;
        let passed_on = &call.maker.passed_on[rule];
        'values: for name in inputs.names().filter(|name| !passed_on.contains(name)) {
            for (turn, words) in inputs.of(name) {
                let Some(left) = self.values_left.checked_sub(1) else {
                    self.found.cut.push(call.definition);
                    break 'values;
                };
                self.values_left = left;
                let value = Value {
                    by: call.turn(turn),
                    text: self.text_of(words),
                    code: self.code_at(given, words),
                };
                let of = (call.definition, rule, name.to_owned(), value);
                self.found.values.push(of);
            }
        }
        let tree = &self.project.file(call.definition.file).tree;
        let body = call.maker.rules.all[rule].body;
        let is_in = |one: &&InMacro| {
            let span = tree.node(one.node).span;
            body.start <= span.start && span.end <= body.end
        };
        for one in call.maker.functions.iter().filter(is_in) {
            for (turn, name, _) in self.names_from(tree, one, inputs) {
                let homes = match one.ty {
                    None => call.here.clone(),
                    Some(ty) => self.types_from(given, ty, &turn),
                };
                if !self.has_room(homes.len()) {
                    return;
                }
                self.add_function(call, one, &name, homes, Some(call.turn(&turn)));
            }
        }
        for one in call.maker.types.iter().filter(is_in) {
            for (turn, name, words) in self.names_from(tree, one, inputs) {
                let as_given = self.type_named(given, words);
                self.add_type(given, one, &name, &turn, as_given);
            }
        }
    }

    /// The names that something in a macro gets in one call, for each turn, and the words of the
    /// call that are the name.
    fn names_from<'i>(
        &self,
        tree: &Tree,
        one: &InMacro,
        inputs: &'i Inputs<'p>,
    ) -> Vec<(Turn, String, &'i [Word<'p>])> {
        let own = name_of(tree, one.node);
        if own.starts_with('$') {
            let names = inputs.of(own);
            return names
                .map(|(turn, words)| (turn.clone(), self.text_of(words), words))
                .collect();
        }
        // In `$( impl $ty { fn new() {} } )*`, there is a `new` for each type.
        let ty = one.ty.map_or("", |ty| name_of(tree, ty));
        let mut turns: Vec<Turn> = inputs.of(ty).map(|(turn, _)| turn.clone()).collect();
        if turns.is_empty() {
            turns.push(Turn::new());
        }
        let named = turns.into_iter();
        named.map(|turn| (turn, own.to_owned(), &[][..])).collect()
    }

    /// The types that `impl $ty` is for.
    fn types_from(&self, given: &Given<'_, 'p>, ty: NodeId, turn: &[u32]) -> Vec<Home> {
        let call = given.call;
        let other = self.project.file(call.definition.file);
        let own = name_of(&other.tree, ty);
        let types: Vec<String> = match own.starts_with('$') {
            true => {
                let mut types = Vec::new();
                for (_, words) in given.inputs.beside(own, turn) {
                    let code = self.code_at(given, words);
                    let names = code.map_or(&[][..], |code| {
                        self.project.file(code.file).names.globals(code.node)
                    });
                    match names {
                        [] => types.push(self.text_of(words)),
                        names => types.extend_from_slice(names),
                    }
                }
                types
            }
            false => other.names.globals(ty).to_vec(),
        };
        let mut homes = named(&types);
        homes.extend(made_here(&types, &call.here));
        homes
    }

    fn add_function(
        &mut self,
        call: &Call,
        one: &InMacro,
        name: &str,
        homes: Vec<Home>,
        by: Option<Use>,
    ) {
        let function = Place {
            node: one.node,
            ..call.definition
        };
        let tree = &self.project.file(call.definition.file).tree;
        let is_given = name_of(tree, one.node).starts_with('$');
        let has_full = |home: &Home| matches!(home, Home::Named(owner) if owner.contains("::"));
        let is_any_full = homes.iter().any(has_full);
        for home in homes {
            if let Some(by) = &by
                && (has_full(&home) || !is_any_full)
            {
                let full = home.with(name);
                let version = Version {
                    by: by.clone(),
                    given: None,
                };
                self.found.names.push((function, full.clone(), version));
                self.found.defined.push((full, function));
            }
            if !one.is_of_trait {
                self.found.functions.push(One {
                    home,
                    name: name.to_owned(),
                    function,
                    is_given,
                    is_sure: call.is_sure && by.is_some(),
                    by: by.clone(),
                });
            }
        }
    }

    /// `as_given` is the same type in the call, as for `make! { struct User { .. } }`.
    fn add_type(
        &mut self,
        given: &Given,
        one: &InMacro,
        name: &str,
        turn: &Turn,
        as_given: Option<Place>,
    ) {
        let call = given.call;
        let tree = &self.project.file(call.definition.file).tree;
        let at = |node| Place {
            node,
            ..call.definition
        };
        let parts = parts_of(tree, one.node);
        for home in &call.here {
            let full = home.with(name);
            let owner = [(turn.clone(), full.clone())];
            for part in &parts {
                let owners = match part.case {
                    None => owner.to_vec(),
                    Some(case) => self.names_of_part(tree, case, 0, given.inputs, &owner),
                };
                let names = self.names_of_part(tree, part.node, part.number, given.inputs, &owners);
                if !self.has_room(names.len()) {
                    return;
                }
                self.found
                    .names
                    .extend(names.into_iter().map(|(turn, name)| {
                        let by = call.turn(&turn);
                        (at(part.node), name, Version { by, given: None })
                    }));
            }
            let version = Version {
                by: call.turn(turn),
                given: as_given,
            };
            self.found.names.push((at(one.node), full.clone(), version));
            // The one in the call is already known by this name.
            if as_given.is_none() {
                self.found.types.push(name.to_owned());
                self.found.defined.push((full, at(one.node)));
            }
        }
    }

    /// The full names of a field or case, for each name of what it is in.
    fn names_of_part(
        &self,
        tree: &Tree,
        part: NodeId,
        number: usize,
        inputs: &Inputs<'p>,
        owners: &[(Turn, String)],
    ) -> Vec<(Turn, String)> {
        let own = name_of(tree, part);
        let mut found = Vec::new();
        for (turn, owner) in owners {
            if !own.starts_with('$') {
                let number = number.to_string();
                let own = if own.is_empty() { &number } else { own };
                found.push((turn.clone(), join(owner, &[own])));
                continue;
            }
            for (deeper, words) in inputs.beside(own, turn) {
                let turn = if deeper.len() > turn.len() {
                    deeper
                } else {
                    turn
                };
                found.push((turn.clone(), join(owner, &[&self.text_of(words)])));
            }
        }
        found
    }

    /// Adds what a macro can make, if nobody knows which of its rules this is. Then each name in
    /// `make!(save, User)` can be the one of each function.
    fn add_guesses(&mut self, call: &Call) {
        let (file, tree) = (self.file, &self.file.tree);
        let other = self.project.file(call.definition.file);
        // What another macro gives it is not clear at all.
        let args = match tree.kind(call.outer.node) {
            Kind::Macro { args, .. } if call.is_first => &args[..],
            _ => &[],
        };
        let is_name = |arg: &&NodeId| matches!(tree.kind(**arg), Kind::Path { .. });
        let given: Vec<NodeId> = args.iter().filter(is_name).copied().collect();
        let types = given.iter().flat_map(|&arg| file.names.globals(arg));
        let types: Vec<String> = types.cloned().collect();
        for one in call.maker.functions.iter().filter(|one| !one.is_of_trait) {
            let own = name_of(&other.tree, one.node);
            let is_given = own.starts_with('$');
            let names: Vec<String> = match is_given {
                true => {
                    let names = given.iter();
                    names
                        .map(|&arg| written(tree.text(tree.node(arg).span)))
                        .collect()
                }
                false => vec![own.to_owned()],
            };
            let homes = match one.ty {
                None => call.here.clone(),
                Some(ty) => {
                    let types = match name_of(&other.tree, ty).starts_with('$') {
                        true => &types[..],
                        false => other.names.globals(ty),
                    };
                    let mut homes: Vec<Home> = named(types);
                    homes.extend(made_here(types, &call.here));
                    homes
                }
            };
            if !self.has_room(names.len() * homes.len()) {
                return;
            }
            let is_clear = call.maker.has_one_rule && !call.maker.has_several_names;
            let function = Place {
                node: one.node,
                ..call.definition
            };
            for home in &homes {
                self.found.functions.extend(names.iter().map(|name| One {
                    home: home.clone(),
                    name: name.clone(),
                    function,
                    by: None,
                    is_given,
                    is_sure: call.is_sure && is_clear,
                }));
            }
        }
    }

    /// The code that some words are, if they are after each other in one place.
    fn span_of(&self, words: &[Word]) -> Option<(Place, Span)> {
        let (first, last) = (words.first()?, words.last()?);
        let tree = &self.project.file(first.from.file).tree;
        let is_next = |two: &[Word]| {
            let gap = Span {
                start: two[0].span.end,
                end: two[1].span.start,
            };
            let is_one = two[0].span == two[1].span;
            two[0].from == two[1].from
                && (is_one || gap.start <= gap.end && tree.tokens(gap).is_empty())
        };
        let span = Span {
            start: first.span.start,
            end: last.span.end,
        };
        let is_one = words.windows(2).all(is_next);
        is_one.then_some((first.from, span))
    }

    fn text_of(&self, words: &[Word]) -> String {
        let length: usize = words.iter().map(|word| word.text.len()).sum();
        if length > MAX_TEXT {
            return String::new();
        }
        match self.span_of(words) {
            Some((from, span)) => written(self.project.file(from.file).tree.text(span)),
            None => {
                let words: Vec<&str> = words.iter().map(|word| word.text).collect();
                written(&words.join(" "))
            }
        }
    }

    fn code_at(&self, given: &Given<'_, 'p>, words: &[Word]) -> Option<Place> {
        let (from, span) = self.span_of(words)?;
        let codes = self.codes_of(given, from)?;
        // The code of the type `&'a str` is only the `str`.
        let of_reference = || {
            let is_sign = |word: &&Word| word.text.starts_with(['&', '\'']) || word.text == "mut";
            let count = words.iter().take_while(is_sign).count();
            let is_lifetime = |at: usize| words.get(at).is_some_and(|word| word.text == "'");
            // The name of a lifetime can be a word of its own.
            let count = count + usize::from(count > 0 && is_lifetime(count - 1));
            let first = words.get(count).filter(|_| count > 0)?;
            codes.all.get(&Span {
                start: first.span.start,
                ..span
            })
        };
        let node = *codes.all.get(&span).or_else(of_reference)?;
        Some(Place { node, ..from })
    }

    /// The type that has these words as its name.
    fn type_named(&self, given: &Given<'_, 'p>, words: &[Word]) -> Option<Place> {
        let (from, span) = self.span_of(words)?;
        let node = *self.codes_of(given, from)?.types.get(&span)?;
        Some(Place { node, ..from })
    }

    /// All code in a call or a macro.
    fn codes_of<'c>(&'c self, given: &'c Given<'_, 'p>, from: Place) -> Option<&'c Codes> {
        let codes = || Codes::of(&self.project.file(from.file).tree, from.node);
        match from == given.call.outer {
            true => Some(given.codes.get_or_init(codes)),
            false => Some(self.makers.get(&from)?.codes.get_or_init(codes)),
        }
    }
}

impl Call<'_> {
    fn turn(&self, turn: &[u32]) -> Use {
        Use {
            call: self.outer,
            step: self.step,
            turn: turn.to_vec(),
        }
    }
}

fn named(names: &[String]) -> Vec<Home> {
    names.iter().cloned().map(Home::Named).collect()
}

/// The full names of types that the macro makes too, where it is used. Before that, they only
/// have their own name.
fn made_here(types: &[String], here: &[Home]) -> Vec<Home> {
    let alone = types.iter().filter(|name| !name.contains("::"));
    let full = alone.flat_map(|name| {
        here.iter().filter_map(move |home| match home {
            Home::Named(module) => Some(Home::Named(join(module, &[name]))),
            Home::Function(_) => None,
        })
    });
    full.collect()
}
