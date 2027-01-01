//! Goes back from a value to what made it, such as the `Command::new("sh")` behind `command` in
//! `command.arg(name)`. That says what a method is for if nobody wrote down a type.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use zeroday_ast::{
    CallFact, File, FileId, Kind, NodeId, Passes, Place, Project, Type, TypeFact, fits_end,
};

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
    known: RefCell<HashMap<(Var, Through), AllFrom>>,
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

/// Which methods to go back through.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Through {
    /// All of them, so `client.get(url).query(a)` comes from the `client`.
    AnyMethod,
    /// Only those that give the same value again, such as `clone`.
    SameValue,
}

/// Where a value has to come from.
#[derive(Clone, Copy)]
pub struct MadeBy<'a> {
    /// A function that gives it. Without it, any function of the type counts.
    pub call: Option<&'a str>,
    pub ty: &'a str,
    pub through: Through,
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
        let tree = &self.file.tree;
        let name = tree.kind(tree.name_node(node)).name();
        name.map_or("", |name| tree.text(name))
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
                true => Through::AnyMethod,
                false => Through::SameValue,
            },
            fit,
        };
        self.is_from(value, from)
    }

    /// Whether a value can be from there.
    pub fn is_from(&self, value: Value, wanted: MadeBy) -> bool {
        let names = &self.file.names;
        let tree = &self.file.tree;
        let origins = self.of(value, wanted.through);
        let builders = origins.iter().filter_map(|origin| match origin {
            MadeFrom::Builder(builder) => Some(self.of(*builder, Through::AnyMethod)),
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
            }
            MadeFrom::Method(_) | MadeFrom::Builder(_) => false,
            MadeFrom::Call(node) => {
                let mut names = names.globals(tree.name_node(*node)).iter();
                names.any(|name| match wanted.call {
                    Some(call) => wanted.fit.fits(self.project, name, call),
                    None => {
                        let parts = name.rsplit_once("::");
                        let libraries = self.project.libraries();
                        let made = libraries.of_call(name).find_map(|effect| effect.makes);
                        let ty = made.or(parts.map(|(owner, _)| owner));
                        ty.is_some_and(|ty| self.is_type(ty, wanted.ty, wanted.fit))
                    }
                })
            }
        })
    }

    /// Goes back to everything a value can come from.
    pub fn of(&self, value: Value, through: Through) -> AllFrom {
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
        through: Through,
        found: &mut Vec<MadeFrom>,
        todo: &mut Vec<Value>,
    ) {
        let Some(step) = self.graph.var(var).call else {
            todo.extend(self.set_to(var));
            return;
        };
        let step = self.graph.step(step);
        let code = self.file.tree.kind(step.node);
        if !step.runs() {
            todo.extend(step.action.values());
            return;
        }
        let is_method = matches!(code, Kind::MethodCall { .. });
        let is_same = || {
            let known = library::passes(self.project.libraries(), self.name(step.node));
            matches!(known, Some(Passes::All | Passes::First))
        };
        let Action::Call(call) = &step.action else {
            return;
        };
        let first = call.args.first();
        match is_method {
            true => match through == Through::AnyMethod || is_same() {
                true => todo.extend(first),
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
                let name = self.file.tree.name_node(step.node);
                let mut names = self.file.names.globals(name).iter();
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
