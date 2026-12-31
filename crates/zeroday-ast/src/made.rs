//! What the project's own macros make.
//!
//! With `macro_rules! make { ($name:ident) => { fn $name() {} } }`, a `make!(save);` gives its
//! module a function `save`. The names in a file do not know that, because the macro can be in
//! another one. Here, each call of a macro says what its `$name` is, see [`inputs`]. The code
//! stays the one in the `macro_rules`, so one function there can have many names.

mod inputs;
mod reader;
mod words;

use std::collections::{BTreeSet, HashMap, HashSet};

use rayon::prelude::*;

use self::inputs::Turn;
use self::reader::{Found, Maker, Reader};
use crate::calls::MAX_TARGETS;
use crate::for_others::modules_of;
use crate::macro_words::is_input;
use crate::names::join;
use crate::project::{File, FileId, Place, Project};
use crate::{Kind, NodeId, Span, Tree};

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
    /// functions, types, and the fields and cases of types.
    names: HashMap<Place, Names>,
    /// For a type in a call such as `make! { struct User { .. } }`, the same one in the macro.
    again: HashMap<Place, Vec<Place>>,
    /// The other way around, without the fields.
    defined: HashMap<String, Vec<Place>>,
    /// The last names of the types. Most names are none of these, and then nobody has to look
    /// further.
    types: HashSet<String>,
    macros: HashMap<Place, Macro>,
    /// The files with code that can have its name from a call: those with a `$`, and those that
    /// get a type from a macro. Rules ask for names all the time, and most files are none of these.
    here: Vec<bool>,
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
    /// Whether there is a call that we could read.
    is_used: bool,
}

/// What one `$name` is in one call.
#[derive(Clone, Debug)]
pub(crate) struct Value {
    pub by: Use,
    /// Empty if it is very long.
    pub text: String,
    /// The code itself, if it could be read.
    pub code: Option<Place>,
}

/// The full names of some code in a macro.
#[derive(Debug, Default)]
struct Names {
    all: BTreeSet<String>,
    /// The same names, with who gives them.
    versions: Vec<(String, Use)>,
    /// Whether every call has this type in it, as `make! { struct User { .. } }` does.
    are_given: bool,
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
    /// The call in the code of the project.
    pub call: Place,
    /// Which call it is of all that this one leads to, if the macro calls others.
    step: u32,
    turn: Turn,
}

impl Use {
    /// Whether something in the macro gets both at once.
    fn is_beside(&self, other: &Use) -> bool {
        let mut turns = self.turn.iter().zip(&other.turn);
        (self.call, self.step) == (other.call, other.step) && turns.all(|(a, b)| a == b)
    }
}

impl Home {
    /// The full name of something in there.
    fn with(&self, name: &str) -> String {
        match self {
            Home::Named(owner) => join(owner, &[name]),
            Home::Function(_) => name.to_owned(),
        }
    }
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

impl Made {
    pub fn of(project: &Project) -> Self {
        let has_input = |(_, file): (FileId, &File)| file.tree.source().contains('$');
        let mut made = Made {
            here: project.files().map(has_input).collect(),
            ..Made::default()
        };
        let mut makers = HashMap::new();
        for &at in project.all_macros().flat_map(|(_, places)| places) {
            let maker = Maker::new(project, at);
            let bodies = maker.rules.all.iter().map(|rule| rule.body).collect();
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
            let mut reader = Reader::new(project, id, &makers);
            reader.read();
            (reader.found, stars_in(project.file(id)))
        });
        let mut with_types: HashSet<FileId> = HashSet::new();
        for (&id, (found, stars)) in ids.iter().zip(files.collect::<Vec<_>>()) {
            with_types.extend((!found.types.is_empty()).then_some(id));
            made.add(project, found);
            for (module, others) in stars {
                let all = made.stars.entry(module).or_default();
                all.extend(others.iter().cloned());
                all.truncate(MAX_STARS);
            }
        }
        made.mark_what_is_missing(&makers);
        for at in made.uncalled(&makers) {
            let mut reader = Reader::new(project, at.file, &makers);
            reader.read_inside(at);
            with_types.extend((!reader.found.types.is_empty()).then_some(at.file));
            made.add(project, reader.found);
        }
        // With an `include!`, a module can be several files.
        let modules = with_types.iter().flat_map(|&id| &project.file(id).modules);
        let modules: HashSet<&String> = modules.collect();
        let is_in = |file: &File| file.modules.iter().any(|module| modules.contains(module));
        for (id, file) in project.files() {
            made.here[id.index()] |= with_types.contains(&id) || is_in(file);
        }
        made
    }

    /// If we cannot read a call, we also do not know what the macros get that are called in there.
    fn mark_what_is_missing(&mut self, makers: &HashMap<Place, Maker>) {
        let macros = self.macros.iter();
        let cut = macros.filter_map(|(&at, one)| one.is_cut.then_some(at));
        let mut todo: Vec<Place> = cut.collect();
        while let Some(at) = todo.pop() {
            let Some(maker) = makers.get(&at) else {
                continue;
            };
            if maker.takes_names {
                self.unclear.insert(maker.rules.name.to_owned());
            }
            for other in maker.others() {
                let of = self.macros.entry(other).or_default();
                if !std::mem::replace(&mut of.is_cut, true) {
                    todo.push(other);
                }
            }
        }
    }

    /// The macros that nobody calls in a way that we can read. There can still be a call that we
    /// do not see.
    fn uncalled(&self, makers: &HashMap<Place, Maker>) -> Vec<Place> {
        let is_clear = |at: &Place| {
            let of = self.macros.get(at);
            of.is_some_and(|of| of.is_used && !of.is_cut)
        };
        let mut uncalled: Vec<Place> = makers.keys().copied().collect();
        uncalled.retain(|at| !is_clear(at));
        uncalled.sort_unstable();
        uncalled
    }

    fn add(&mut self, project: &Project, found: Found) {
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
        for (place, name, version) in found.names {
            let new = || Names {
                are_given: true,
                ..Names::default()
            };
            let names = self.names.entry(place).or_insert_with(new);
            names.are_given &= version.given.is_some();
            if let Some(given) = version.given {
                add(self.again.entry(given).or_default(), place);
            }
            if names.all.len() < MAX_VALUES {
                names.all.insert(name.clone());
                names.versions.push((name, version.by));
            } else if let Some(definition) = definition_around(project, place) {
                self.macros.entry(definition).or_default().is_cut = true;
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
        for definition in found.used {
            self.macros.entry(definition).or_default().is_used = true;
        }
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
        names.is_some_and(|names| names.all.contains(full_name))
    }

    /// The full name of `Key::new` after a `make!(Key)` in the same module. The names of a file do
    /// not know this if the macro is in another one.
    pub fn name_from_here(&self, project: &Project, at: Place, name: &str) -> Option<String> {
        if self.types.is_empty() || !self.can_name(at) || !self.is_from_here(name) {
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
        self.here.get(code.file.index()) == Some(&true)
    }

    /// Whether a name can start with a type that a macro makes.
    pub fn is_from_here(&self, name: &str) -> bool {
        !self.types.is_empty() && self.types.contains(name.split(':').next().unwrap_or(name))
    }

    /// Each name that the calls of a macro give to some code in it, with who does that.
    pub fn versions(&self, code: Place) -> &[(String, Use)] {
        self.names.get(&code).map_or(&[], |names| &names.versions)
    }

    /// For a type in a call such as `make! { struct User { .. } }`, the same one in the macro.
    pub fn again(&self, given: Place) -> &[Place] {
        self.again.get(&given).map_or(&[], Vec::as_slice)
    }

    /// Whether a type in a macro is always one that is also in the call, as for
    /// `make! { struct User { .. } }`.
    pub fn is_always_given(&self, project: &Project, ty: Place) -> bool {
        let is_known = || {
            let definition = definition_around(project, ty);
            let of = definition.and_then(|definition| self.macros.get(&definition));
            of.is_some_and(|of| !of.is_cut)
        };
        self.names.get(&ty).is_some_and(|names| names.are_given) && is_known()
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
                let is_of_owner = |value: &&Value| {
                    ty == owner || types.iter().any(|ty| ty.by.is_beside(&value.by))
                };
                let values = values.filter(|value| value.text == name);
                values.filter(is_of_owner).collect()
            }
        };
        match values[..] {
            [only] => Some(only.by.clone()),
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
            return Some(names.all.iter().cloned().collect());
        }
        let mut found = BTreeSet::new();
        for name in names {
            if !name.split("::").any(is_input) {
                return None;
            }
            found.extend(self.filled_in(project, at, name)?);
            if found.len() > MAX_VALUES {
                return None;
            }
        }
        (!found.is_empty()).then(|| found.into_iter().collect())
    }

    /// What a name such as `std::$module::$name` is in each call of the macro. `None` if there
    /// are too many.
    fn filled_in(&self, project: &Project, at: Place, name: &str) -> Option<Vec<String>> {
        // Each start of the name, with the call that gave the inputs in it.
        let mut found: Vec<(String, Option<&Use>)> = vec![(String::new(), None)];
        for part in name.split("::") {
            if !is_input(part) {
                for (start, _) in &mut found {
                    *start = join(start, &[part]);
                }
                continue;
            }
            let (values, _) = self.values(project, at, part);
            let mut longer = Vec::new();
            for (start, by) in found {
                let is_same_call = |value: &&Value| by.is_none_or(|by| by.is_beside(&value.by));
                for value in values.iter().filter(is_same_call) {
                    // In `axum::routing::$name`, it is the one from there.
                    let names = match start.is_empty() {
                        true => self.names_of(project, value),
                        false => vec![join(&start, &[&value.text])],
                    };
                    longer.extend(names.into_iter().map(|name| (name, Some(&value.by))));
                    if longer.len() > MAX_VALUES {
                        return None;
                    }
                }
            }
            found = longer;
        }
        Some(found.into_iter().map(|(name, _)| name).collect())
    }

    /// The full names that a value can mean where the macro is called.
    fn names_of(&self, project: &Project, value: &Value) -> Vec<String> {
        let names = value.code.map_or(&[][..], |code| {
            project.file(code.file).names.globals(code.node)
        });
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        let is_number = value.text.starts_with(|c: char| c.is_ascii_digit());
        match names {
            [] if value.text.is_empty() || is_number || !value.text.chars().all(is_word) => {
                Vec::new()
            }
            [] => vec![value.text.clone()],
            // The macro can make the type that it gets the name of.
            [only] => {
                let made = self.name_from_here(project, value.by.call, only);
                vec![made.unwrap_or_else(|| only.clone())]
            }
            names => names.to_vec(),
        }
    }

    /// What an input such as `$name` is in each call of the macro that this code is in, and
    /// whether these are all calls.
    pub fn values(&self, project: &Project, at: Place, name: &str) -> (&[Value], bool) {
        let tree = &project.file(at.file).tree;
        let found = definition_around(project, at);
        let found = found.and_then(|definition| self.macros.get(&definition));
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
        let mut values = values.iter().filter(|value| value.by.is_beside(by));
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

/// One more than the most that a call can go to is enough to see that there are too many.
fn add(places: &mut Vec<Place>, place: Place) {
    if places.len() <= MAX_TARGETS && !places.contains(&place) {
        places.push(place);
    }
}

fn is_function(tree: &Tree, id: NodeId) -> bool {
    matches!(tree.kind(id), Kind::Function { .. })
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

/// The name of something, which is one such as `$name` if the macro gets it.
fn name_of(tree: &Tree, node: NodeId) -> &str {
    match tree.kind(node) {
        Kind::Other { name, .. } if *name == "metavariable" => tree.text(tree.node(node).span),
        kind => kind.name().map_or("", |name| tree.text(name)),
    }
}

/// What a macro was given for a `$name`. As everywhere else, `r#type` is called `type`.
fn written(text: &str) -> String {
    match text.contains('"') {
        true => text.to_owned(),
        false => text.replace("r#", ""),
    }
}

/// The `macro_rules` that some code is in.
fn definition_around(project: &Project, code: Place) -> Option<Place> {
    let tree = &project.file(code.file).tree;
    let mut around = tree.around(code.node);
    let node = around.find(|&id| is_macro_rules(tree, id))?;
    Some(Place { node, ..code })
}

fn is_macro_rules(tree: &Tree, id: NodeId) -> bool {
    matches!(tree.kind(id), Kind::Other { name, .. } if *name == "macro_rules")
}
