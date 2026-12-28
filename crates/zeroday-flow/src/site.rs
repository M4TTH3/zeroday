//! What each call in a function means for one rule.

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};

use zeroday_ast::{File, FileId, Kind, NodeId, Place, Project, Type};

use crate::ask::{Clean, Function, Origin, Speed, Taint};
use crate::graph::{Action, Call, Graph, StepId, Value, Var};
use crate::library::{self, Effect, SINKS};

/// A rule, prepared for quick answers.
pub struct Rule<'a> {
    pub taint: &'a Taint,
    /// Dangerous functions, by the last part of their name.
    sinks: HashMap<&'static str, Vec<Danger>>,
    /// Whether numbers are safe.
    pub numbers_are_clean: bool,
}

/// A dangerous function.
#[derive(Clone)]
struct Danger {
    /// The type or module, for one that we know from a library.
    owner: Option<&'static str>,
    function: Function,
    /// `None` for all arguments.
    argument: Option<usize>,
}

impl<'a> Rule<'a> {
    pub fn new(taint: &'a Taint) -> Self {
        let mut sinks: HashMap<&'static str, Vec<Danger>> = HashMap::new();
        let mut kinds = HashSet::new();
        for sink in &taint.sinks {
            let name = sink.function.name;
            let last = name.rsplit("::").next().unwrap_or(name);
            sinks.entry(last).or_default().push(Danger {
                owner: None,
                function: sink.function.clone(),
                argument: sink.argument,
            });
            if !sink.function.is_method {
                let known = SINKS.iter().filter(|known| {
                    let is_it = |owner: &&str| fits_end(&format!("{owner}::{last}"), name);
                    known.names.contains(&last) && known.owners.iter().any(is_it)
                });
                kinds.extend(known.map(|known| known.kind));
            }
        }
        if !taint.no_library_sinks {
            for known in SINKS.iter().filter(|known| kinds.contains(known.kind)) {
                for &name in known.names {
                    for (&owner, &arg) in pairs(known.owners, known.args) {
                        sinks.entry(name).or_default().push(Danger {
                            owner: Some(owner),
                            function: crate::ask::call(name),
                            argument: Some(arg),
                        });
                    }
                }
            }
        }
        Rule {
            taint,
            sinks,
            numbers_are_clean: taint.cleaners.iter().any(|c| c.0 == Clean::Numbers),
        }
    }

    /// Whether a function or closure input holds untrusted data.
    pub fn is_source(&self, project: &Project, param: Place) -> bool {
        let file = project.file(param.file);
        let Kind::Param { ty: Some(ty), .. } = *file.tree.kind(param.node) else {
            return false;
        };
        let is_source = |name: &String| {
            self.taint.sources.iter().any(|source| match source.0 {
                Origin::WebRequest => library::is_from_a_visitor(name),
                Origin::InputOfType(ty) => project.name_ends_with(name, ty),
                Origin::Function(_) => false,
            })
        };
        // It can also be in another type, such as `Option<Query<Params>>`.
        let mut todo = vec![ty];
        while let Some(ty) = todo.pop() {
            let names = file.names.globals(ty);
            if names.iter().any(is_source) {
                return true;
            }
            if let Kind::NamedType { segments, types } = file.tree.kind(ty)
                && let Some(&last) = segments.last()
                && !library::is_from_the_server(file.tree.text(last))
            {
                todo.extend(types);
            }
        }
        false
    }

    /// Whether a call gives untrusted data. Does not check where the value comes
    /// from that a method is called on.
    pub fn may_be_source(&self, project: &Project, call: Place) -> bool {
        self.source_functions()
            .any(|function| may_be(project, call, function))
    }

    fn source_functions(&self) -> impl Iterator<Item = &Function> {
        let sources = self.taint.sources.iter();
        sources.filter_map(|source| match &source.0 {
            Origin::Function(function) => Some(function),
            _ => None,
        })
    }
}

fn pairs<'a, A, B>(a: &'a [A], b: &'a [B]) -> impl Iterator<Item = (&'a A, &'a B)> {
    a.iter().flat_map(move |a| b.iter().map(move |b| (a, b)))
}

/// Whether a full name ends with another one.
fn fits_end(full: &str, end: &str) -> bool {
    let before = full.strip_suffix(end);
    before.is_some_and(|before| before.is_empty() || before.ends_with("::"))
}

/// Whether the name of a call fits, without looking at [`Function::after`].
pub fn may_be(project: &Project, call: Place, function: &Function) -> bool {
    match project.file(call.file).tree.kind(call.node) {
        Kind::MethodCall { method, .. } if function.is_method => {
            project.file(call.file).tree.text(*method) == function.name
        }
        Kind::MethodCall { .. } | Kind::Call { .. } | Kind::Path { .. } => {
            !function.is_method && project.is_named(call, function.name)
        }
        _ => false,
    }
}

/// What comes out of a call.
#[derive(Clone, Debug, PartialEq)]
pub enum Result {
    /// Untrusted data.
    Source,
    /// Data from some of its arguments, by number.
    Only(Vec<usize>),
    /// See the summaries of these functions, by number.
    Own(Vec<usize>),
    /// We know the library.
    Known(Effect),
    /// Data from every argument, but that is a guess.
    Guess,
}

/// A function that is an argument, as in `list.map(run)`.
#[derive(Clone, Debug)]
pub struct Passed {
    pub node: NodeId,
    pub is_sink: bool,
    pub result: Result,
}

/// One call in a function.
#[derive(Clone, Debug)]
pub struct Site {
    pub result: Result,
    /// The dangerous arguments, by number.
    pub sinks: Vec<usize>,
    /// Whether it says that its arguments are safe.
    pub is_check: bool,
    pub passed: Vec<Passed>,
    /// Whether it is worth a stop on a route. `x.to_string()` is not.
    pub is_shown: bool,
    /// Its last name.
    pub name: String,
}

/// Looks at the calls of one function.
pub struct Sites<'a> {
    pub project: &'a Project,
    pub rule: &'a Rule<'a>,
    pub graph: &'a Graph,
    pub file_id: FileId,
    /// The project's own functions that each call can go to, by number.
    pub targets: &'a HashMap<NodeId, Vec<usize>>,
    /// What each variable is set to, wherever that is.
    values: OnceCell<HashMap<Var, Vec<Value>>>,
}

impl<'a> Sites<'a> {
    pub fn new(
        project: &'a Project,
        rule: &'a Rule<'a>,
        graph: &'a Graph,
        file_id: FileId,
        targets: &'a HashMap<NodeId, Vec<usize>>,
    ) -> Self {
        Sites {
            project,
            rule,
            graph,
            file_id,
            targets,
            values: OnceCell::new(),
        }
    }

    pub fn file(&self) -> &'a File {
        self.project.file(self.file_id)
    }

    fn place(&self, node: NodeId) -> Place {
        Place {
            file: self.file_id,
            node,
        }
    }

    /// Looks at every call.
    pub fn all(&self) -> HashMap<StepId, Site> {
        let steps = self.graph.steps();
        let calls = steps.filter_map(|(id, step)| match &step.action {
            Action::Call(call) => Some((id, self.site(step.node, call))),
            _ => None,
        });
        calls.collect()
    }

    fn site(&self, node: NodeId, call: &Call) -> Site {
        let tree = &self.file().tree;
        let name = self.name(node);
        let args: &[NodeId] = match tree.kind(node) {
            Kind::Call { args, .. } | Kind::MethodCall { args, .. } => args,
            _ => &[],
        };
        let is_function = |&&arg: &&NodeId| {
            matches!(tree.kind(arg), Kind::Path { .. })
                && self.file().names.variable(arg).is_none()
                && !self.file().names.globals(arg).is_empty()
        };
        let passed = args.iter().filter(is_function).map(|&arg| Passed {
            node: arg,
            is_sink: !self.dangers(arg, None).is_empty(),
            result: self.result(arg, None, self.name(arg)),
        });
        let first = call.args.first().copied();
        // For `x.f(a)`, `a` is number 1 for us and number 0 for a rule.
        let is_method = matches!(tree.kind(node), Kind::MethodCall { .. });
        let shift = usize::from(is_method);
        let mut sinks = Vec::new();
        for danger in self.dangers(node, first) {
            match danger {
                Some(number) => sinks.push(number + shift),
                None => sinks.extend(shift..call.args.len()),
            }
        }
        sinks.sort_unstable();
        sinks.dedup();
        let mut checks = self.rule.taint.checks.iter();
        Site {
            result: self.result(node, first, name),
            sinks,
            is_check: checks.any(|check| self.fits(node, first, check)),
            passed: passed.collect(),
            is_shown: matches!(tree.kind(node), Kind::Macro { .. }),
            name: name.to_owned(),
        }
    }

    /// The last name of a function, method or macro.
    pub fn name(&self, node: NodeId) -> &'a str {
        let tree = &self.file().tree;
        let name = tree.kind(tree.name_node(node)).name();
        name.map_or("", |name| tree.text(name))
    }

    fn result(&self, node: NodeId, first: Option<Value>, name: &str) -> Result {
        let rule = self.rule;
        let fits = |function: &Function| self.fits(node, first, function);
        let is_cleaner = |clean: &Clean| match clean {
            Clean::Function(function) => fits(function),
            Clean::Numbers => false,
        };
        if rule.taint.cleaners.iter().any(|c| is_cleaner(&c.0)) {
            return Result::Known(Effect::Clean);
        }
        if rule.source_functions().any(fits) {
            return Result::Source;
        }
        if let Some((_, args)) = rule.taint.passes.iter().find(|(f, _)| fits(f)) {
            return Result::Only(args.clone());
        }
        if let Some(own) = self.targets.get(&node).filter(|own| !own.is_empty())
            && rule.taint.speed != Speed::Fast
        {
            return Result::Own(own.clone());
        }
        let known = match self.file().tree.kind(node) {
            Kind::Macro { .. } => library::macro_(name),
            // `Shape::new` can be anything, but it is made of its arguments.
            _ => library::function(name),
        };
        match known {
            Some(effect) => Result::Known(effect),
            None if rule.taint.unknown_is_clean => Result::Known(Effect::Clean),
            None => Result::Guess,
        }
    }

    /// The dangerous arguments of a function, as a rule counts them. `None`
    /// stands for all of them.
    fn dangers(&self, node: NodeId, first: Option<Value>) -> Vec<Option<usize>> {
        if self.rule.sinks.is_empty() {
            return Vec::new();
        }
        let tree = &self.file().tree;
        if matches!(tree.kind(node), Kind::Macro { .. }) {
            return Vec::new();
        }
        let name = self.name(node);
        let mut found = Vec::new();
        let mut look = |last: &str| {
            for danger in self.rule.sinks.get(last).into_iter().flatten() {
                let is_it = match danger.owner {
                    Some(owner) => self.belongs_to(node, first, owner, last),
                    None => self.fits(node, first, &danger.function),
                };
                if is_it {
                    found.push(danger.argument);
                }
            }
        };
        look(name);
        // It can have another name here, as in `use sqlx::query as run`.
        if !matches!(tree.kind(node), Kind::MethodCall { .. }) {
            let full = self.file().names.globals(tree.name_node(node)).iter();
            let mut others: Vec<&str> = full
                .filter_map(|full| full.rsplit("::").next())
                .filter(|&last| last != name)
                .collect();
            others.sort_unstable();
            others.dedup();
            others.into_iter().for_each(look);
        }
        found
    }

    /// Whether a call is `owner::name`, or `x.name()` for an `x` of that type.
    fn belongs_to(&self, node: NodeId, first: Option<Value>, owner: &str, name: &str) -> bool {
        let tree = &self.file().tree;
        if let Kind::MethodCall { .. } = tree.kind(node) {
            return first.is_some_and(|first| self.is_a(first, owner));
        }
        let full = format!("{owner}::{name}");
        // Without an import that we can see, `File::open` is all there is.
        let is_part = |name: &String| name.contains("::") && fits_end(&full, name);
        let mut names = self.file().names.globals(tree.name_node(node)).iter();
        names.any(|name| fits_end(name, &full) || is_part(name))
    }

    /// Whether a call is what a rule named. `first` is its first argument.
    fn fits(&self, node: NodeId, first: Option<Value>, function: &Function) -> bool {
        let place = self.place(node);
        let is_it = may_be(self.project, place, function)
            || match (self.file().tree.kind(node), function.name.rsplit_once("::")) {
                (Kind::MethodCall { .. }, Some((owner, name))) if !function.is_method => {
                    self.name(node) == name && first.is_some_and(|first| self.is_a(first, owner))
                }
                _ => false,
            };
        is_it
            && function.after.is_none_or(|after| {
                let from = call_or_type(after);
                first.is_some_and(|first| self.comes_from(first, from, &mut HashSet::new()))
            })
    }

    /// Whether a value is of a type, because somebody wrote it down or because
    /// it was made with a function of the type.
    fn is_a(&self, value: Value, ty: &str) -> bool {
        let last = ty.rsplit("::").next().unwrap_or(ty);
        // Modules and functions do not have methods.
        if !last.starts_with(char::is_uppercase) {
            return false;
        }
        let from = From {
            call: None,
            ty,
            any_method: library::BUILDERS.contains(&last),
        };
        self.comes_from(value, from, &mut HashSet::new())
    }

    fn comes_from(&self, value: Value, wanted: From, seen: &mut HashSet<Var>) -> bool {
        let Value::In(var, node) = value else {
            return false;
        };
        let fits_type = |ty: &Type| {
            let targets = std::iter::successors(Some(ty), |ty| {
                let last = ty.name.rsplit("::").next();
                let is_pointer = matches!(last, Some("Box" | "Rc" | "Arc" | "MutexGuard"));
                is_pointer.then(|| ty.args.first()).flatten()
            });
            let mut names = targets.map(|ty| ty.name.as_str());
            names.any(|name| fits_end(name, wanted.ty) || fits_end(wanted.ty, name))
        };
        if let Some(ty) = self.project.type_of(self.place(node)) {
            return fits_type(&ty);
        }
        if !seen.insert(var) {
            return false;
        }
        if let Some(step) = self.graph.var(var).call {
            let step = self.graph.step(step);
            let Action::Call(call) = &step.action else {
                return false;
            };
            let tree = &self.file().tree;
            let first = call.args.first().copied();
            let Kind::MethodCall { .. } = tree.kind(step.node) else {
                let names = self.file().names.globals(tree.name_node(step.node));
                let is_it = |name: &String| match wanted.call {
                    Some(call) => self.project.name_ends_with(name, call),
                    None => name.rsplit_once("::").is_some_and(|(owner, _)| {
                        fits_end(owner, wanted.ty) || fits_end(wanted.ty, owner)
                    }),
                };
                return names.iter().any(is_it);
            };
            let is_same = wanted.any_method || {
                let known = library::function(self.name(step.node));
                matches!(known, Some(Effect::Passes | Effect::First))
            };
            return is_same && first.is_some_and(|first| self.comes_from(first, wanted, seen));
        }
        let values = self.values.get_or_init(|| self.all_values());
        let mut all = values.get(&var).into_iter().flatten();
        all.any(|&value| self.comes_from(value, wanted, seen))
    }

    fn all_values(&self) -> HashMap<Var, Vec<Value>> {
        let mut all: HashMap<Var, Vec<Value>> = HashMap::new();
        for (_, step) in self.graph.steps() {
            if let Action::Set(var, from) = &step.action {
                all.entry(*var).or_default().extend(from);
            }
        }
        all
    }
}

/// Where a value has to come from.
#[derive(Clone, Copy)]
struct From<'a> {
    /// A function that gives it. Without it, any function of the type counts.
    call: Option<&'a str>,
    ty: &'a str,
    /// Whether to go back through all methods, or only those that give the same
    /// value again.
    any_method: bool,
}

/// For `Command::new`, also accepts a variable with the type `Command`.
fn call_or_type(name: &str) -> From<'_> {
    From {
        call: Some(name),
        ty: name.rsplit_once("::").map_or(name, |(ty, _)| ty),
        any_method: true,
    }
}
