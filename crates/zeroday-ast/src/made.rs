//! What the project's own macros make.
//!
//! With `macro_rules! make { ($name:ident) => { fn $name() {} } }`, a `make!(save);` gives its
//! module a function `save`. The names in a file do not know that, because the macro can be in
//! another one. Here, each call of a macro says what its `$name` is, see [`inputs`]. The code
//! stays the one in the `macro_rules`, so one function there can have many names.

mod inputs;

use std::collections::{BTreeSet, HashMap, HashSet};

use rayon::prelude::*;

use self::inputs::{Inputs, Rule, Turn, inputs_of, rules};
use crate::calls::{MAX_TARGETS, has_one_rule};
use crate::for_others::modules_of;
use crate::macro_words::is_input;
use crate::names::join;
use crate::project::{File, FileId, Place, Project};
use crate::{Kind, NodeId, Span, Tree};

/// How many names we look at in one file, for all macros that it uses. Real files have a
/// few, and somebody can use a very large macro thousands of times.
const MAX_IN_FILE: usize = 10_000;

/// How many `use checks::*` of one module we look into.
const MAX_STARS: usize = 100;

/// How many different things we keep for one `$name`.
const MAX_VALUES: usize = 1_000;

/// Everything that a macro makes, where the macro is used.
#[derive(Debug, Default)]
pub(crate) struct Made {
    /// By where they are and their own name.
    functions: HashMap<(Home, String), Functions>,
    /// The names that a function only gets where the macro is used, as with `fn $name()`.
    given: HashMap<String, Vec<Place>>,
    /// For each module, those that it gets everything from, as with `use checks::*`.
    stars: HashMap<String, Vec<String>>,
    /// The full names of the code in a `macro_rules` that gets them from a call. That is for
    /// functions, types, and the fields of types.
    names: HashMap<Place, BTreeSet<String>>,
    /// The other way around, without the fields.
    defined: HashMap<String, Vec<Place>>,
    /// The last names of the types. Most names are none of these, and then nobody has to look
    /// further.
    types: HashSet<String>,
    macros: HashMap<Place, Macro>,
    /// The files with code that can have its name from a call: those with a `$`, and those that
    /// get a type from a macro. Rules ask for names all the time, and most files are none of these.
    here: HashSet<FileId>,
    /// The macros that make something with a name that we could not find out.
    unclear: BTreeSet<String>,
}

/// What a `macro_rules` gets, from every call of it.
#[derive(Debug, Default)]
struct Macro {
    /// Where the code of each rule is.
    bodies: Vec<Span>,
    /// By the rule and the name of the input.
    values: HashMap<(usize, String), Vec<Value>>,
    /// Whether some calls are missing in this.
    is_cut: bool,
}

/// What one `$name` is in one call.
#[derive(Clone, Debug)]
pub(crate) struct Value {
    /// The call of the macro.
    pub call: Place,
    turn: Turn,
    pub text: String,
    /// The code itself, if it could be read.
    pub code: Option<NodeId>,
}

/// Where a function belongs to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Home {
    /// A module or a type, by its full name.
    Named(String),
    /// A function, if the `make!()` is in there. Only the code in it can use what that makes.
    Function(Place),
}

/// One call of a macro, and the turn of its `$( .. )*` that made something.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Use {
    call: Place,
    turn: Turn,
}

/// The functions with one name in one home. There can be several, for example one for each
/// system.
#[derive(Debug, Default)]
pub(crate) struct Functions {
    /// Where they are, in the `macro_rules`.
    pub places: Vec<Place>,
    /// Who made them. This is empty if we are not sure.
    pub uses: Vec<Use>,
    /// Whether one of them could be missing, or have another name.
    pub is_unsure: bool,
}

/// Everything that a file gets from macros.
#[derive(Default)]
struct Found {
    functions: Vec<One>,
    /// Code in a macro with one of its full names.
    names: Vec<(Place, String)>,
    /// Functions and types with their full name.
    defined: Vec<(String, Place)>,
    types: Vec<String>,
    /// For each macro, which rule it was and what `$name` is there.
    values: Vec<(Place, usize, String, Value)>,
    /// Macros with a call that we could not read.
    cut: Vec<Place>,
    unclear: BTreeSet<String>,
}

/// One function that a file gets from a macro.
struct One {
    home: Home,
    name: String,
    function: Place,
    by: Option<Use>,
    is_given: bool,
    is_sure: bool,
}

/// Something with a name in the code of a `macro_rules`.
struct InMacro {
    node: NodeId,
    /// For a method, the type in `impl $ty { .. }`.
    ty: Option<NodeId>,
    /// Whether this is a method of `impl Trait for $ty`.
    /// [`Calls`](crate::Calls) finds those by the trait.
    is_of_trait: bool,
}

/// What we know about a `macro_rules`.
struct Maker<'t> {
    rules: Vec<Rule<'t>>,
    functions: Vec<InMacro>,
    types: Vec<InMacro>,
    /// Whether it always makes the same ones.
    has_one_rule: bool,
    /// Whether several are like `fn $name()`. Then any of them can have a name that it gets.
    has_several_names: bool,
}

impl<'t> Maker<'t> {
    fn new(tree: &'t Tree, definition: NodeId) -> Self {
        let (functions, types) = items_in(tree, definition);
        let is_given =
            |one: &&InMacro| !one.is_of_trait && name_of(tree, one.node).starts_with('$');
        Maker {
            rules: rules(tree, definition),
            has_one_rule: has_one_rule(tree, definition),
            has_several_names: functions.iter().filter(is_given).count() > 1,
            functions,
            types,
        }
    }

    /// Whether what it makes gets a name from the call.
    fn takes_names(&self, tree: &Tree) -> bool {
        let is_input = |id: NodeId| name_of(tree, id).starts_with('$');
        let mut all = self.functions.iter().chain(&self.types);
        all.any(|one| is_input(one.node) || one.ty.is_some_and(is_input))
    }
}

impl Made {
    pub fn of(project: &Project) -> Self {
        let has_input =
            |(id, file): (FileId, &File)| file.tree.source().contains('$').then_some(id);
        let mut made = Made {
            here: project.files().filter_map(has_input).collect(),
            ..Made::default()
        };
        let mut makers = HashMap::new();
        for &at in project.all_macros().flat_map(|(_, places)| places) {
            let maker = Maker::new(&project.file(at.file).tree, at.node);
            let bodies = maker.rules.iter().map(|rule| rule.body).collect();
            let new = Macro {
                bodies,
                ..Macro::default()
            };
            made.macros.insert(at, new);
            makers.insert(at, maker);
        }
        if makers.is_empty() {
            return made;
        }
        let ids: Vec<FileId> = project.files().map(|(id, _)| id).collect();
        let files = ids.par_iter();
        let files = files.map(|&id| {
            let mut reader = Reader {
                project,
                id,
                file: project.file(id),
                makers: &makers,
                found: Found::default(),
                left: MAX_IN_FILE,
            };
            reader.read();
            (reader.found, stars_in(project.file(id)))
        });
        let mut modules: HashSet<&String> = HashSet::new();
        for (&id, (found, stars)) in ids.iter().zip(files.collect::<Vec<_>>()) {
            if !found.types.is_empty() {
                made.here.insert(id);
                modules.extend(&project.file(id).modules);
            }
            made.add(found);
            for (module, others) in stars {
                let all = made.stars.entry(module).or_default();
                all.extend(others.iter().cloned());
                all.truncate(MAX_STARS);
            }
        }
        // With an `include!`, a module can be several files.
        let is_in = |file: &File| file.modules.iter().any(|module| modules.contains(module));
        let others = project.files().filter(|(_, file)| is_in(file));
        made.here.extend(others.map(|(id, _)| id));
        made
    }

    fn add(&mut self, found: Found) {
        for one in found.functions {
            if one.is_given {
                let places = self.given.entry(one.name.clone()).or_default();
                add(places, one.function);
            }
            let same = self.functions.entry((one.home, one.name)).or_default();
            add(&mut same.places, one.function);
            same.is_unsure |= !one.is_sure;
            same.uses
                .extend(one.by.filter(|_| same.places.len() <= MAX_TARGETS));
        }
        for (place, name) in found.names {
            let names = self.names.entry(place).or_default();
            if names.len() < MAX_VALUES {
                names.insert(name);
            }
        }
        self.types.extend(found.types);
        for (name, place) in found.defined {
            add(self.defined.entry(name).or_default(), place);
        }
        for (definition, rule, name, value) in found.values {
            let of = self.macros.entry(definition).or_default();
            let values = of.values.entry((rule, name)).or_default();
            match values.len() < MAX_VALUES {
                true => values.push(value),
                false => of.is_cut = true,
            }
        }
        for definition in found.cut {
            self.macros.entry(definition).or_default().is_cut = true;
        }
        self.unclear.extend(found.unclear);
    }

    /// Everything that a macro makes with this full name.
    pub fn defined(&self, full_name: &str) -> &[Place] {
        self.defined.get(full_name).map_or(&[], Vec::as_slice)
    }

    /// The full name of everything that macros make, with where it is.
    pub fn all_defined(&self) -> impl Iterator<Item = (&str, &[Place])> {
        let defined = self.defined.iter();
        defined.map(|(name, places)| (name.as_str(), places.as_slice()))
    }

    /// Whether a call of its macro gives this name to some code.
    pub fn has_name(&self, code: Place, full_name: &str) -> bool {
        let names = self.names.get(&code);
        names.is_some_and(|names| names.contains(full_name))
    }

    /// The full name of `Key::new` after a `make!(Key)` in the same module. The names of a file do
    /// not know this if the macro is in another one.
    pub fn name_from_here(&self, project: &Project, at: Place, name: &str) -> Option<String> {
        if !self.can_name(at) || !self.is_from_here(name) {
            return None;
        }
        let first = name.split("::").next().unwrap_or(name);
        let modules = modules_of(project.file(at.file), at.node).into_iter();
        let mut modules =
            modules.filter(|module| !self.defined(&join(module, &[first])).is_empty());
        modules.next().map(|module| join(module, &[name]))
    }

    /// Whether some code can have its name from the call of a macro.
    pub fn can_name(&self, code: Place) -> bool {
        self.here.contains(&code.file)
    }

    /// Whether a name can start with a type that a macro makes.
    pub fn is_from_here(&self, name: &str) -> bool {
        !self.types.is_empty() && self.types.contains(name.split("::").next().unwrap_or(name))
    }

    /// Whether a macro makes this type.
    pub fn is_made(&self, ty: Place) -> bool {
        self.names.contains_key(&ty)
    }

    /// The use of a macro that makes the field `name` of the type `owner`. `field` is the code of
    /// it in the macro.
    pub fn use_with_field(
        &self,
        project: &Project,
        field: Place,
        owner: &str,
        name: &str,
    ) -> Option<Use> {
        let tree = &project.file(field.file).tree;
        let ty = name_of(tree, tree.node(field.node).parent?);
        let owner = owner.rsplit("::").next().unwrap_or(owner);
        let types = self.values(project, field, ty).0.iter();
        let types: Vec<&Value> = types.filter(|ty| ty.text == owner).collect();
        let own = name_of(tree, field.node);
        let values: Vec<&Value> = match own.starts_with('$') {
            false => types,
            true => {
                let values = self.values(project, field, own).0.iter();
                let is_of_owner =
                    |value: &&Value| ty == owner || types.iter().any(|ty| ty.is_beside(value));
                let values = values.filter(|value| value.text == name);
                values.filter(is_of_owner).collect()
            }
        };
        match values[..] {
            [only] => Some(Use {
                call: only.call,
                turn: only.turn.clone(),
            }),
            _ => None,
        }
    }

    /// The macros that make something with a name that we could not find out.
    pub fn unclear(&self) -> impl Iterator<Item = &str> {
        self.unclear.iter().map(String::as_str)
    }

    /// The methods of a type with one name.
    pub fn methods(&self, ty: &str, name: &str) -> Option<&Functions> {
        if self.functions.is_empty() {
            return None;
        }
        self.functions
            .get(&(Home::Named(ty.to_owned()), name.to_owned()))
    }

    /// The full names of some code in a macro, if a call of the macro gives them. `names` are
    /// those in the macro, such as `$name::new`.
    pub fn full_names(
        &self,
        project: &Project,
        at: Place,
        names: &[String],
    ) -> Option<Vec<String>> {
        if self.macros.is_empty() || !names.iter().any(|name| name.contains('$')) {
            return None;
        }
        if let Some(names) = self.names.get(&at) {
            return Some(names.iter().cloned().collect());
        }
        let mut found = BTreeSet::new();
        for name in names {
            let parts: Vec<&str> = name.split("::").collect();
            let input = parts.iter().position(|part| is_input(part));
            let values = input.map(|input| self.values(project, at, parts[input]).0);
            for value in values? {
                // In `axum::routing::$name`, it is the one from there.
                let (before, after) = (&parts[..input?], &parts[input? + 1..]);
                let full = match before {
                    [] => self.names_of(project, value),
                    _ => vec![join(&before.join("::"), &[&value.text])],
                };
                found.extend(full.iter().map(|name| join(name, after)));
                if found.len() > MAX_VALUES {
                    return None;
                }
            }
        }
        (!found.is_empty()).then(|| found.into_iter().collect())
    }

    /// The full names that a value can mean where the macro is called.
    fn names_of(&self, project: &Project, value: &Value) -> Vec<String> {
        let file = project.file(value.call.file);
        let names = value.code.map_or(&[][..], |code| file.names.globals(code));
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        match names {
            [] if !value.text.chars().all(is_word) => Vec::new(),
            [] => vec![value.text.clone()],
            // The macro can make the type that it gets the name of.
            [only] => {
                let made = self.name_from_here(project, value.call, only);
                vec![made.unwrap_or_else(|| only.clone())]
            }
            names => names.to_vec(),
        }
    }

    /// What an input such as `$name` is in each call of the macro that this code is in, and
    /// whether these are all calls.
    pub fn values(&self, project: &Project, at: Place, name: &str) -> (&[Value], bool) {
        let tree = &project.file(at.file).tree;
        let mut around = tree.around(at.node);
        let found = around.find(|&id| is_macro_rules(tree, id));
        let found = found.and_then(|node| self.macros.get(&Place { node, ..at }));
        let start = tree.node(at.node).span.start;
        let found = found.and_then(|of| {
            let is_in = |body: &Span| body.start <= start && start < body.end;
            let rule = of.bodies.iter().position(is_in)?;
            Some((of.values.get(&(rule, name.to_owned()))?, !of.is_cut))
        });
        found.map_or((&[], false), |(values, is_all)| (values, is_all))
    }

    /// The one that made something with the call and turn of `by`.
    pub fn value_for(&self, project: &Project, at: Place, name: &str, by: &Use) -> Option<&Value> {
        let (values, _) = self.values(project, at, name);
        let is_beside = |value: &&Value| {
            let mut turns = value.turn.iter().zip(&by.turn);
            value.call == by.call && turns.all(|(a, b)| a == b)
        };
        let mut values = values.iter().filter(is_beside);
        let first = values.next()?;
        values.next().is_none().then_some(first)
    }

    /// Every name that a function only gets where the macro is used, with these functions.
    pub fn given_names(&self) -> impl Iterator<Item = (&str, &[Place])> {
        let given = self.given.iter();
        given.map(|(name, places)| (name.as_str(), places.as_slice()))
    }

    /// The functions with one of these full names that some code can use.
    pub fn find(&self, project: &Project, at: Place, names: &[String]) -> Functions {
        let mut found = Functions::default();
        if self.functions.is_empty() {
            return found;
        }
        let file = project.file(at.file);
        for full in names {
            let mut homes = Vec::new();
            let name = match full.rsplit_once("::") {
                Some((owner, name)) => {
                    homes.push(Home::Named(owner.to_owned()));
                    name
                }
                None => {
                    let around = file
                        .tree
                        .around(at.node)
                        .filter(|&id| is_function(&file.tree, id));
                    homes.extend(around.map(|node| Home::Function(Place { node, ..at })));
                    for module in modules_of(file, at.node) {
                        homes.push(Home::Named(module.to_owned()));
                        let stars = self.stars.get(module).into_iter().flatten();
                        homes.extend(stars.cloned().map(Home::Named));
                    }
                    full
                }
            };
            let homes = homes.into_iter().map(|home| (home, name.to_owned()));
            for same in homes.filter_map(|key| self.functions.get(&key)) {
                same.places
                    .iter()
                    .for_each(|&at| add(&mut found.places, at));
                found.is_unsure |= same.is_unsure;
            }
        }
        found
    }
}

impl Value {
    /// Whether something in the macro gets both at once.
    fn is_beside(&self, other: &Value) -> bool {
        let mut turns = self.turn.iter().zip(&other.turn);
        self.call == other.call && turns.all(|(a, b)| a == b)
    }

    /// The code itself, if it could be read.
    pub fn place(&self) -> Option<Place> {
        let node = self.code?;
        Some(Place { node, ..self.call })
    }
}

/// One more than the most that a call can go to is enough to see that there are too many.
fn add(places: &mut Vec<Place>, place: Place) {
    if places.len() <= MAX_TARGETS && !places.contains(&place) {
        places.push(place);
    }
}

fn is_function(tree: &Tree, id: NodeId) -> bool {
    matches!(tree.kind(id), Kind::Function { .. })
}

/// The functions and types that a `macro_rules` makes. Has none inside of another function or
/// module.
fn items_in(tree: &Tree, definition: NodeId) -> (Vec<InMacro>, Vec<InMacro>) {
    let (mut functions, mut types) = (Vec::new(), Vec::new());
    let mut todo = vec![(definition, None, false)];
    while let Some((node, ty, is_of_trait)) = todo.pop() {
        let new = InMacro {
            node,
            ty,
            is_of_trait,
        };
        let (ty, is_of_trait) = match *tree.kind(node) {
            Kind::Function { body: Some(_), .. } => {
                functions.push(new);
                continue;
            }
            Kind::TypeDef { .. } | Kind::Interface { .. } => {
                types.push(new);
                continue;
            }
            Kind::Impl {
                target, interface, ..
            } => (Some(target), interface.is_some()),
            Kind::Function { .. } | Kind::Module { .. } => continue,
            _ => (ty, is_of_trait),
        };
        tree.each_child(node, &mut |child| todo.push((child, ty, is_of_trait)));
    }
    (functions, types)
}

/// For each module in a file, the modules in its `use checks::*`.
fn stars_in(file: &File) -> Vec<(String, &[String])> {
    let is_star = |&id: &NodeId| matches!(file.tree.kind(id), Kind::Import { star: true, .. });
    let stars = file.tree.nodes().filter(is_star);
    let found = stars.flat_map(|id| {
        let others = file.names.globals(id);
        let modules = modules_of(file, id).into_iter();
        modules.map(move |module| (module.to_owned(), others))
    });
    found.collect()
}

/// Goes through the calls of macros in one file.
struct Reader<'p> {
    project: &'p Project,
    id: FileId,
    file: &'p File,
    makers: &'p HashMap<Place, Maker<'p>>,
    found: Found,
    /// How many more names there is room for.
    left: usize,
}

/// One call of a macro.
struct Call<'p> {
    node: NodeId,
    args: &'p [NodeId],
    /// The macro.
    definition: Place,
    maker: &'p Maker<'p>,
    /// Where the things that it makes belong to.
    here: Vec<Home>,
    /// Whether it always makes the same, for every build.
    is_sure: bool,
}

impl<'p> Reader<'p> {
    fn read(&mut self) {
        let (file, id) = (self.file, self.id);
        for node in file.tree.nodes() {
            let Kind::Macro { path, args } = file.tree.kind(node) else {
                continue;
            };
            let name = Place {
                file: id,
                node: *path,
            };
            let definitions = self.project.macro_definitions(name);
            let is_in_macro = || {
                file.tree
                    .around(node)
                    .any(|id| is_macro_rules(&file.tree, id))
            };
            let is_sure = definitions.len() == 1 && !is_in_macro();
            for &definition in &definitions {
                let Some(maker) = self.makers.get(&definition) else {
                    continue;
                };
                let makes_none = maker.functions.is_empty() && maker.types.is_empty();
                let call = Call {
                    node,
                    args,
                    definition,
                    maker,
                    here: if makes_none {
                        Vec::new()
                    } else {
                        self.home_of(node)
                    },
                    is_sure,
                };
                match inputs_of(&file.tree, node, &maker.rules) {
                    Some((rule, inputs)) => self.add_exactly(&call, rule, &inputs),
                    None => self.add_guesses(&call),
                }
                if self.left == 0 {
                    return;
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

    /// Adds what a macro makes if we know what each `$name` is.
    fn add_exactly(&mut self, call: &Call, rule: usize, inputs: &Inputs) {
        let tree = &self.file.tree;
        let place = Place {
            file: self.id,
            node: call.node,
        };
        let mut codes: HashMap<Span, NodeId> = HashMap::new();
        for node in tree.inside(call.node) {
            codes.entry(tree.node(node).span).or_insert(node);
        }
        for (name, values) in inputs.all() {
            if !self.has_room(values.len()) {
                return;
            }
            let values = values.iter().map(|(turn, span)| Value {
                call: place,
                turn: turn.clone(),
                text: tree.text(*span).to_owned(),
                code: codes.get(span).copied(),
            });
            let of = |value| (call.definition, rule, name.to_owned(), value);
            self.found.values.extend(values.map(of));
        }
        let other = self.project.file(call.definition.file);
        let body = call.maker.rules[rule].body;
        let is_in = |one: &&InMacro| {
            let span = other.tree.node(one.node).span;
            body.start <= span.start && span.end <= body.end
        };
        for one in call.maker.functions.iter().filter(is_in) {
            for (turn, name) in self.names_from(&other.tree, one, inputs) {
                let homes = match one.ty {
                    None => call.here.clone(),
                    Some(ty) => self.types_from(call, other, ty, &turn, inputs, &codes),
                };
                if !self.has_room(homes.len()) {
                    return;
                }
                let by = Use { call: place, turn };
                self.add_function(call, one, &name, homes, Some(by));
            }
        }
        for one in call.maker.types.iter().filter(is_in) {
            for (turn, name) in self.names_from(&other.tree, one, inputs) {
                self.add_type(call, one, &name, &turn, inputs);
            }
        }
    }

    /// The names that something in a macro gets in one call, for each turn.
    fn names_from(&self, tree: &Tree, one: &InMacro, inputs: &Inputs) -> Vec<(Turn, String)> {
        let own = name_of(tree, one.node);
        if own.starts_with('$') {
            let text = |span: Span| self.file.tree.text(span).to_owned();
            let names = inputs.of(own).iter();
            return names
                .map(|(turn, span)| (turn.clone(), text(*span)))
                .collect();
        }
        // In `$( impl $ty { fn new() {} } )*`, there is a `new` for each type.
        let ty = one.ty.map(|ty| name_of(tree, ty));
        let types = ty.map_or(&[][..], |ty| inputs.of(ty));
        match types {
            [] => vec![(Turn::new(), own.to_owned())],
            types => {
                let turns = types.iter().map(|(turn, _)| turn.clone());
                turns.map(|turn| (turn, own.to_owned())).collect()
            }
        }
    }

    /// The types that `impl $ty` is for.
    fn types_from(
        &self,
        call: &Call,
        other: &File,
        ty: NodeId,
        turn: &[u32],
        inputs: &Inputs,
        codes: &HashMap<Span, NodeId>,
    ) -> Vec<Home> {
        let own = name_of(&other.tree, ty);
        let types: Vec<String> = match own.starts_with('$') {
            true => {
                let spans = inputs.beside(own, turn);
                let names = spans.flat_map(|span| {
                    let code = codes.get(&span);
                    let names = code.map_or(&[][..], |&code| self.file.names.globals(code));
                    match names {
                        [] => vec![self.file.tree.text(span).to_owned()],
                        names => names.to_vec(),
                    }
                });
                names.collect()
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
            if by.is_some() && (has_full(&home) || !is_any_full) {
                let full = match &home {
                    Home::Named(owner) => join(owner, &[name]),
                    Home::Function(_) => name.to_owned(),
                };
                self.found.names.push((function, full.clone()));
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

    fn add_type(&mut self, call: &Call, one: &InMacro, name: &str, turn: &[u32], inputs: &Inputs) {
        let tree = &self.project.file(call.definition.file).tree;
        let parts = match tree.kind(one.node) {
            Kind::TypeDef { parts, .. } => &parts[..],
            _ => &[],
        };
        let at = |node| Place {
            node,
            ..call.definition
        };
        self.found.types.push(name.to_owned());
        for home in &call.here {
            let full = match home {
                Home::Named(owner) => join(owner, &[name]),
                Home::Function(_) => name.to_owned(),
            };
            for (number, &part) in parts.iter().enumerate() {
                let own = name_of(tree, part);
                let number = number.to_string();
                let names: Vec<&str> = match own {
                    "" => vec![&number],
                    _ if own.starts_with('$') => {
                        let spans = inputs.beside(own, turn);
                        spans.map(|span| self.file.tree.text(span)).collect()
                    }
                    _ => vec![own],
                };
                if !self.has_room(names.len()) {
                    return;
                }
                let names = names.iter().map(|name| (at(part), join(&full, &[name])));
                self.found.names.extend(names);
            }
            self.found.names.push((at(one.node), full.clone()));
            self.found.defined.push((full, at(one.node)));
        }
    }

    /// Adds what a macro can make, if nobody knows which of its rules this is. Then each name in
    /// `make!(save, User)` can be the one of each function.
    fn add_guesses(&mut self, call: &Call) {
        self.found.cut.push(call.definition);
        let (file, tree) = (self.file, &self.file.tree);
        let other = self.project.file(call.definition.file);
        if call.maker.takes_names(&other.tree) {
            let name = tree.kind(tree.name_node(call.node)).name();
            let name = name.map(|name| tree.text(name).to_owned());
            self.found.unclear.extend(name);
        }
        let is_name = |arg: &&NodeId| matches!(tree.kind(**arg), Kind::Path { .. });
        let given: Vec<NodeId> = call.args.iter().filter(is_name).copied().collect();
        let types = given.iter().flat_map(|&arg| file.names.globals(arg));
        let types: Vec<String> = types.cloned().collect();
        for one in call.maker.functions.iter().filter(|one| !one.is_of_trait) {
            let own = name_of(&other.tree, one.node);
            let is_given = own.starts_with('$');
            let names: Vec<&str> = match is_given {
                true => {
                    let names = given.iter();
                    names.map(|&arg| tree.text(tree.node(arg).span)).collect()
                }
                false => vec![own],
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
                self.found.functions.extend(names.iter().map(|&name| One {
                    home: home.clone(),
                    name: name.to_owned(),
                    function,
                    by: None,
                    is_given,
                    is_sure: call.is_sure && is_clear,
                }));
            }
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

/// The name of something, which is one such as `$name` if the macro gets it.
fn name_of(tree: &Tree, node: NodeId) -> &str {
    match tree.kind(node) {
        Kind::Other { name, .. } if *name == "metavariable" => tree.text(tree.node(node).span),
        kind => kind.name().map_or("", |name| tree.text(name)),
    }
}

fn is_macro_rules(tree: &Tree, id: NodeId) -> bool {
    matches!(tree.kind(id), Kind::Other { name, .. } if *name == "macro_rules")
}
