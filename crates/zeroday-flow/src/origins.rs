//! Goes back from a value to what made it, such as the `Command::new("sh")` behind `command` in
//! `command.arg(name)`. That says what a method is for if nobody wrote down a type.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use zeroday_ast::{
    CallFact, File, FileId, NodeId, Passes, Place, Project, Type, TypeFact, fits_end, has_method,
};

use crate::foreign;
use crate::graph::{Action, Graph, Value, Var};
use crate::library;
use crate::taint::NameFit;

/// Finds where the values in one function come from.
pub struct Origins<'a> {
    project: &'a Project,
    graph: &'a Graph,
    file_id: FileId,
    file: &'a File,
    types: RefCell<HashMap<NodeId, Option<Rc<Type>>>>,
    /// What each variable is set to, wherever that is.
    values: OnceCell<HashMap<Var, Vec<Value>>>,
    /// See [`Origins::of`].
    known: RefCell<HashMap<(Var, GoBack), AllFrom>>,
    is_cut: Cell<bool>,
}

type AllFrom = Rc<Vec<MadeFrom>>;

/// Where a value comes from.
#[derive(Clone, PartialEq)]
pub enum MadeFrom {
    /// It has this type, or is a part of something with this type.
    Type(Rc<Type>),
    /// This call to a function made it.
    Call(NodeId),
    /// This call to a method gave it, but it is not the same value.
    Method(NodeId),
    /// That method was `build`, and this is its builder.
    Builder(Value),
}

/// How far to go back through methods.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GoBack {
    /// Through all of them, so `client.get(url).query(a)` comes from the `client`.
    ThroughAny,
    /// Only through those that give the same value again, such as `clone`.
    WhileSame,
}

/// Methods of Rust that give the same value, or the one in a `Result`.
const GIVES_ITSELF: [&str; 10] = [
    "as_mut",
    "as_ref",
    "borrow",
    "borrow_mut",
    "clone",
    "expect",
    "map_err",
    "to_owned",
    "unwrap",
    "unwrap_or_default",
];

/// Whether a function of a library makes a value of the type that it belongs to, by its name.
/// `Client::request(url)` mostly gives something else.
fn is_constructor(function: &str) -> bool {
    let known = [
        "connect",
        "connect_lazy",
        "default",
        "from",
        "new",
        "open",
        "try_from",
        "try_new",
    ];
    known.contains(&function)
        || ["from_", "with_"]
            .iter()
            .any(|one| function.starts_with(one))
}

/// Where a value has to come from.
#[derive(Clone, Copy)]
pub struct MadeBy<'a> {
    /// A function that gives it. Without it, any function of the type counts.
    pub call: Option<&'a str>,
    pub ty: &'a str,
    pub through: GoBack,
    pub fit: NameFit,
}

impl<'a> Origins<'a> {
    pub fn new(project: &'a Project, graph: &'a Graph, file_id: FileId) -> Self {
        Origins {
            project,
            graph,
            file_id,
            file: project.file(file_id),
            types: RefCell::default(),
            values: OnceCell::new(),
            known: RefCell::default(),
            is_cut: Cell::new(false),
        }
    }

    pub fn project(&self) -> &'a Project {
        self.project
    }

    /// Whether something was left out, because there was too much.
    pub fn is_cut(&self) -> bool {
        self.is_cut.get()
    }

    /// The type of some code, if it is written down.
    pub fn type_of(&self, node: NodeId) -> Option<Rc<Type>> {
        let mut types = self.types.borrow_mut();
        let ty = types.entry(node).or_insert_with(|| {
            let place = Place {
                file: self.file_id,
                node,
            };
            self.project.type_of(place).map(Rc::new)
        });
        ty.clone()
    }

    /// The last name of a function, method or macro.
    pub fn name(&self, node: NodeId) -> &'a str {
        self.file.tree.last_name(node).unwrap_or_default()
    }

    /// The full names of what some code calls. A method has none.
    pub fn full_names(&self, node: NodeId) -> &'a [String] {
        self.file.names.globals(self.file.tree.name_node(node))
    }

    /// Whether some code calls a method.
    pub fn is_method(&self, node: NodeId) -> bool {
        self.file
            .tree
            .call(node)
            .is_some_and(|call| call.is_method())
    }

    /// Everything that a variable is set to.
    pub fn set_to(&self, var: Var) -> &[Value] {
        let values = self.values.get_or_init(|| self.all_values());
        values.get(&var).map_or(&[], Vec::as_slice)
    }

    /// Whether a value is of a type, because somebody wrote it down or because
    /// it was made with a function of the type.
    pub fn is_a(&self, value: Value, ty: &str, fit: NameFit) -> bool {
        let last = ty.rsplit("::").next().unwrap_or(ty);
        // Modules and functions do not have methods.
        if !last.starts_with(char::is_uppercase) {
            return false;
        }
        let from = MadeBy {
            call: None,
            ty,
            through: match self.project.type_is(ty, TypeFact::Builder) {
                true => GoBack::ThroughAny,
                false => GoBack::WhileSame,
            },
            fit,
        };
        self.is_from(value, from)
    }

    /// Whether a value is of exactly this type, and cannot be of another one. `method` is what
    /// somebody calls on it. This is for what a library file of a user says, where a guess would hide
    /// bugs.
    pub fn is_surely_a(&self, value: Value, ty: &str, method: &str) -> bool {
        /// Real code needs about five.
        const MAX_STEPS: usize = 100;

        // Modules and functions do not have methods.
        let last = ty.rsplit("::").next().unwrap_or(ty);
        if !last.starts_with(char::is_uppercase) {
            return false;
        }
        let mut is_found = false;
        let mut seen = HashSet::new();
        let mut todo = vec![value];
        while let Some(value) = todo.pop() {
            let Value::In(var, node, _) = value else {
                return false;
            };
            if let Some(known) = self.type_of(node) {
                if !self.is_exact_type(&known, ty, method) {
                    return false;
                }
                is_found = true;
                continue;
            }
            if !seen.insert(var) {
                continue;
            }
            match self.values_before(var, ty) {
                Some(before) if seen.len() <= MAX_STEPS => {
                    is_found |= before.is_empty();
                    todo.extend(before);
                }
                _ => return false,
            }
        }
        is_found
    }

    /// Whether a method of this type is the one of `wanted`. An `Arc<Client>` also has those of a
    /// `Client`, but the `clone` is its own.
    fn is_exact_type(&self, ty: &Type, wanted: &str, method: &str) -> bool {
        for ty in ty.with_target() {
            if self.project.is_exactly(&ty.name, wanted) {
                return true;
            }
            if has_method(&ty.name, method) {
                return false;
            }
        }
        false
    }

    /// Everything that a variable can be a copy of, so nothing if it is a new value of the type
    /// `ty`. `None` if it can be something else.
    fn values_before(&self, var: Var, ty: &str) -> Option<Vec<Value>> {
        let Some(step) = self.graph.var(var).call else {
            let values = self.set_to(var);
            return (!values.is_empty()).then(|| values.to_vec());
        };
        let step = self.graph.step(step);
        if !step.runs() {
            let values = step.action.values();
            return (!values.is_empty()).then_some(values);
        }
        let Action::Call(call) = &step.action else {
            return None;
        };
        let first = call.args.first().map(|&first| vec![first]);
        if self.is_method(step.node) {
            return first.filter(|_| self.gives_itself(step.node, ty));
        }
        let names = self.full_names(step.node);
        let all = |is_it: &dyn Fn(&str) -> bool| {
            !names.is_empty() && names.iter().all(|name| is_it(name))
        };
        if all(&|name| self.project.call_is(name, CallFact::Wraps)) {
            return first;
        }
        let makes_it = |name: &str| {
            name.rsplit_once("::").is_some_and(|(owner, function)| {
                self.project.is_exactly(owner, ty) && is_constructor(function)
            })
        };
        all(&makes_it).then(Vec::new)
    }

    /// Whether a method gives the value before the dot again, if that is of the type `ty`.
    fn gives_itself(&self, call: NodeId, ty: &str) -> bool {
        let name = self.name(call);
        let call = Place {
            file: self.file_id,
            node: call,
        };
        let ours = self.project.effect_of(name);
        let mut yours = self.project.libraries().your_methods(name).iter();
        GIVES_ITSELF.contains(&name)
            || ours.is(CallFact::GivesItself)
            || yours.any(|one| {
                let is_added = || {
                    let name = format!("{}::{name}", one.owner);
                    self.project.is_surely_of_trait(call, &name)
                };
                let is_of_type = || one.owner == ty && !foreign::can_be_added(self.project, call);
                one.gives_itself && (is_of_type() || is_added())
            })
    }

    /// Whether a value can be from there.
    pub fn is_from(&self, value: Value, wanted: MadeBy) -> bool {
        let origins = self.of(value, wanted.through);
        let builders = origins.iter().filter_map(|origin| match origin {
            MadeFrom::Builder(builder) => Some(self.of(*builder, GoBack::ThroughAny)),
            _ => None,
        });
        let builders: Vec<_> = builders.collect();
        let mut all = origins
            .iter()
            .chain(builders.iter().flat_map(|all| all.iter()));
        all.any(|origin| match origin {
            MadeFrom::Type(ty) => {
                let mut types = ty.with_target();
                types.any(|ty| self.is_type(&ty.name, wanted.ty, wanted.fit))
            }
            // This is a guess, and those must not make anything safe.
            MadeFrom::Method(node) if wanted.fit == NameFit::Possible => {
                let made = self.project.effect_of(self.name(*node)).makes;
                made.is_some_and(|ty| self.is_type(ty, wanted.ty, wanted.fit))
                    || self.may_give(*node, wanted)
            }
            MadeFrom::Method(_) | MadeFrom::Builder(_) => false,
            MadeFrom::Call(node) => {
                let mut names = self.full_names(*node).iter();
                names.any(|name| match wanted.call {
                    Some(call) => wanted.fit.fits(self.project, name, call),
                    None => {
                        let parts = name.rsplit_once("::");
                        let libraries = self.project.libraries();
                        let made = libraries.of_call(name).find_map(|effect| effect.makes);
                        let ty = made.or(parts.map(|(owner, _)| owner));
                        ty.is_some_and(|ty| self.is_type(ty, wanted.ty, wanted.fit))
                    }
                }) || wanted.fit == NameFit::Possible && self.may_give(*node, wanted)
            }
        })
    }

    /// Whether the user says that this call gives the type, in a scan with `--strict`. That does not
    /// believe them, so it only is a reason to look closer.
    fn may_give(&self, call: NodeId, wanted: MadeBy) -> bool {
        let can_be = |name: &str| {
            let place = Place {
                file: self.file_id,
                node: call,
            };
            let (owner, _) = name.rsplit_once("::").unwrap_or_default();
            let is_it = |ty: &Type| !ty.is_known() || self.is_type(&ty.name, owner, wanted.fit);
            match self.file.tree.call(call).and_then(|call| call.receiver) {
                Some(receiver) => self.type_of(receiver).is_none_or(|ty| {
                    ty.with_target().any(is_it) || self.project.can_be_of_trait(place, name)
                }),
                None => wanted.fit.is_named(self.project, place, name),
            }
        };
        let mut all = self.project.libraries().guesses(self.name(call)).iter();
        wanted.call.is_none()
            && all.any(|guess| {
                let mut types = guess.types.iter();
                types.any(|ty| self.is_type(ty, wanted.ty, wanted.fit)) && can_be(guess.call)
            })
    }

    /// Goes back to everything a value can come from.
    pub fn of(&self, value: Value, through: GoBack) -> AllFrom {
        /// Real code needs about ten steps. A router with many routes needs one for each.
        const MAX_STEPS: usize = 1_000;

        let Value::In(var, node, _) = value else {
            return Rc::default();
        };
        if let Some(ty) = self.type_of(node) {
            return Rc::new(vec![MadeFrom::Type(ty)]);
        }
        if let Some(known) = self.known.borrow().get(&(var, through)) {
            return known.clone();
        }
        let mut found = Vec::new();
        let mut seen = HashSet::from([var]);
        let mut todo = Vec::new();
        self.look_before(var, through, &mut found, &mut todo);
        while let Some(value) = todo.pop() {
            let Value::In(var, node, _) = value else {
                continue;
            };
            if let Some(ty) = self.type_of(node) {
                found.push(MadeFrom::Type(ty));
                continue;
            }
            if !seen.insert(var) {
                continue;
            }
            if seen.len() > MAX_STEPS || found.len() > MAX_STEPS {
                self.is_cut.set(true);
                break;
            }
            match self.known.borrow().get(&(var, through)) {
                Some(known) => {
                    for origin in known.iter() {
                        if !found.contains(origin) {
                            found.push(origin.clone());
                        }
                    }
                }
                None => self.look_before(var, through, &mut found, &mut todo),
            }
        }
        let found = Rc::new(found);
        let key = (var, through);
        self.known.borrow_mut().insert(key, found.clone());
        found
    }

    /// Adds what gave its value to a variable, and what is still to do before that.
    fn look_before(
        &self,
        var: Var,
        through: GoBack,
        found: &mut Vec<MadeFrom>,
        todo: &mut Vec<Value>,
    ) {
        let Some(step) = self.graph.var(var).call else {
            todo.extend(self.set_to(var));
            return;
        };
        let step = self.graph.step(step);
        if !step.runs() {
            todo.extend(step.action.values());
            return;
        }
        let is_same = || {
            let known = library::passes(self.project.libraries(), self.name(step.node));
            matches!(known, Some(Passes::All | Passes::First))
        };
        let Action::Call(call) = &step.action else {
            return;
        };
        let first = call.args.first();
        match self.is_method(step.node) {
            true => match through == GoBack::ThroughAny || is_same() {
                true => {
                    todo.extend(first);
                    let libraries = self.project.libraries();
                    if !libraries.guesses(self.name(step.node)).is_empty() {
                        found.push(MadeFrom::Method(step.node));
                    }
                }
                false => {
                    found.push(MadeFrom::Method(step.node));
                    if self
                        .project
                        .effect_of(self.name(step.node))
                        .is(CallFact::Built)
                        && let Some(&builder) = first
                    {
                        found.push(MadeFrom::Builder(builder));
                    }
                }
            },
            false => {
                found.push(MadeFrom::Call(step.node));
                let mut names = self.full_names(step.node).iter();
                if names.any(|name| self.project.call_is(name, CallFact::Wraps)) {
                    todo.extend(first);
                }
            }
        }
    }

    /// Whether a type can be the one that is wanted. Without an import that we can
    /// see, `Command` is all there is of its name. That is not enough to be sure.
    pub fn is_type(&self, name: &str, wanted: &str, fit: NameFit) -> bool {
        fit.fits(self.project, name, wanted) || fit == NameFit::Possible && fits_end(wanted, name)
    }

    fn all_values(&self) -> HashMap<Var, Vec<Value>> {
        let mut all: HashMap<Var, Vec<Value>> = HashMap::new();
        for (_, step) in self.graph.steps() {
            if let Action::Set(var, _) | Action::Make(var, _) = &step.action {
                all.entry(*var).or_default().extend(step.action.values());
            }
        }
        all
    }
}
