//! Follows a router from where something is added to it to where the server starts.
//!
//! This goes from the inside to the outside. In `Router::new().nest("/api", users()).layer(auth)`,
//! what `users` gives comes to the call of `nest`, which adds an address, and from there to
//! the call of `layer`, which adds a layer. Each of these places is a [`RouterSpot`], and an [`Arrow`]
//! says what is added on the way to the next one.
//!
//! All routes in a router go the same way from there, so each spot is only looked at once.
//!
//! This is no part of the graph for data, though both go through variables, fields and calls. The
//! order counts here: a layer is only around the routes that are already there, and `nest` puts
//! its address in front of the others.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use zeroday_ast::{
    File, HttpMethod, Kind, Literal, NodeId, Order, Place, Project, Tree, UNKNOWN, VariableId,
    is_select, macro_name,
};

use super::addresses::{self, join};
use super::chains::{Branch, Chains, Layer, List, Lists};
use super::handlers::attributes;
use super::names::{self, Around, RouterMethod, RouterPart};
use super::own_routes::added_method;

/// A place in the code that has a router, or something that is in one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RouterSpot {
    /// The code.
    pub at: Place,
    /// How it has the router.
    pub has: Has,
    /// The number of the field that has it, as in `App { router }`. `None` if it is no struct.
    field: Option<u32>,
    /// The input of a function that the router comes from, as `scope` in
    /// `scope.route("/a", load)`. Whoever calls the function can have an address in front.
    input: Option<Place>,
    /// Whether it only answers the addresses that are left, as in `fallback(missing)`.
    pub is_rest: bool,
    /// Whether it started in test code. Nothing else goes through test code.
    pub in_tests: bool,
    /// The calls that it is in, see [`RouterWalk::calls`].
    calls: u32,
}

/// How a place has a router.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Has {
    /// Its value is the router.
    It,
    /// Its value has several parts, and the one with this number is the router.
    Part(u32),
    /// It is a function that gives the router.
    Makes,
    /// It is a function that adds to the router that it gets, as in `configure(add)`.
    Adds,
    /// It is a variable that was changed, as in `routes.push(x);`.
    Variable,
}

/// The way from one place to the next one.
#[derive(Clone, Debug)]
pub struct Arrow {
    pub to: Goal,
    /// The address that is put before the ones inside.
    pub address: Option<String>,
    /// Whether `/` means nothing behind this address.
    pub drops_slash: bool,
    /// What is put around it.
    pub layers: List,
    /// The methods that it lets in, as in `warp::get().and(routes)`. Empty for all.
    pub methods: Vec<HttpMethod>,
}

/// Where an arrow leads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Goal {
    /// The spot with this number.
    Spot(u32),
    /// The code that starts the server.
    Server(Place),
    /// We do not know what happens to the router after this place.
    Lost(Place),
    /// Only tests use the router after this place.
    Tests(Place),
}

/// Finds the way that routers take.
pub struct RouterWalk<'a> {
    project: &'a Project,
    /// What routers already have.
    pub chains: Chains,
    /// The lists of layers.
    pub lists: Lists,
    spots: Vec<RouterSpot>,
    numbers: HashMap<RouterSpot, u32>,
    /// The code of all spots.
    seen: HashSet<Place>,
    /// The arrows from each spot, for those that were looked at.
    arrows: Vec<Vec<Arrow>>,
    /// The call through which a function was entered, and the number of the one before it.
    /// What a function gives back only goes there. The first one has the number 1, and 0 is
    /// for no call.
    calls: Vec<(Place, u32)>,
    call_numbers: HashMap<(Place, u32), u32>,
    variables: HashMap<Place, Rc<Uses>>,
    /// The names of fields, with their numbers.
    fields: HashMap<&'a str, u32>,
    /// How often a variable had a value that gets to many uses, see [`RouterWalk::enter_variable`].
    wide: HashMap<Place, usize>,
    /// Who calls each function, without and with the callers in test code.
    callers: HashMap<(Place, bool), Rc<[Place]>>,
    /// Every `from` of the project that gets a router of a library.
    from_routers: Option<Vec<Place>>,
}

/// What is done with a variable.
struct Uses {
    /// The uses that can take the router to another place. Leaves out lines such as
    /// `config.service(load);`, which only add to it.
    all: Vec<NodeId>,
    /// Whether it gets another value somewhere.
    changes: bool,
    /// Where each of them is in a function, for the functions that we needed so far.
    places: RefCell<HashMap<NodeId, Rc<Places>>>,
}

impl Uses {
    fn places_in(&self, root: NodeId, read: impl FnOnce() -> Places) -> Rc<Places> {
        let mut places = self.places.borrow_mut();
        Rc::clone(places.entry(root).or_insert_with(|| Rc::new(read())))
    }
}

/// The uses of a variable by the piece of an [`Order`] that they are in.
#[derive(Default)]
struct Places {
    in_piece: HashMap<NodeId, Vec<NodeId>>,
    /// They are in another function, and that can run at any time.
    always: Vec<NodeId>,
}

/// How many spots to look at. The largest projects have some 10,000.
const MAX_SPOTS: usize = 500_000;

/// How many calls to remember on the way into functions.
const MAX_CALLS: usize = 6;

impl<'a> RouterWalk<'a> {
    pub fn new(project: &'a Project) -> Self {
        RouterWalk {
            project,
            chains: Chains::default(),
            lists: Lists::default(),
            spots: Vec::new(),
            numbers: HashMap::new(),
            seen: HashSet::new(),
            arrows: Vec::new(),
            calls: Vec::new(),
            call_numbers: HashMap::new(),
            variables: HashMap::new(),
            fields: HashMap::new(),
            wide: HashMap::new(),
            callers: HashMap::new(),
            from_routers: None,
        }
    }

    /// Adds code whose value is something for a router. `input` is the one that the router
    /// comes from. Gives the number of the spot.
    pub fn start(&mut self, at: Place, is_rest: bool, input: Option<Place>) -> u32 {
        let in_tests = self.project.file(at.file).is_test(at.node);
        self.number(RouterSpot {
            at,
            has: Has::It,
            field: None,
            input,
            is_rest,
            in_tests,
            calls: 0,
        })
    }

    /// The same spot for only one call of the function that it is in, such as `routing::post(run)`
    /// in a `fn post(self, path: &str, run: H)` for `app.post("/a", add)`. If that call is in
    /// another function, there can be one more for that, and so on. The last one is the closest.
    pub fn start_for(&mut self, spot: u32, calls: &[Place]) -> u32 {
        let mut spot = self.spots[spot as usize];
        for &call in calls {
            spot.calls = self.enter(spot, call);
            spot.in_tests |= self.project.file(call.file).is_test(call.node);
        }
        self.number(spot)
    }

    /// Every call that surely goes to a function, and where it is only named. Those in test code
    /// are left out.
    pub fn calls_of(&mut self, function: Place) -> Vec<Place> {
        let (project, all) = (self.project, self.callers_of(function, false));
        let targets = |at: Place| project.calls().named_targets(project, at);
        let mut sure = all.to_vec();
        sure.retain(|&at| targets(at).contains(&function) || self.adds_with(at, function));
        sure
    }

    /// Whether this is something like `app.open("/a", load)`, where `open` is a method that the
    /// project adds to the router of a library.
    fn adds_with(&mut self, call: Place, function: Place) -> bool {
        let tree = &self.project.file(call.file).tree;
        let Kind::MethodCall { receiver, .. } = *tree.kind(call.node) else {
            return false;
        };
        if added_method(self.project, call) != Some(function) {
            return false;
        }
        // A `file.open("/a", load)` has nothing to do with it.
        let names = self.project.full_names(call);
        let mut types = names.iter().filter_map(|name| name.rsplit_once("::"));
        let on = Place {
            node: receiver,
            ..call
        };
        types.any(|(ty, name)| self.project.calls().is_added_to(name, ty))
            || self.chains.read(self.project, &mut self.lists, on).part == RouterPart::Router
    }

    /// Follows everything that was added, and gives the arrows from each spot.
    pub fn run(&mut self) -> &[Vec<Arrow>] {
        while let Some(&spot) = self.spots.get(self.arrows.len()) {
            let mut arrows = match self.arrows.len() < MAX_SPOTS {
                true => self.next(spot),
                false => vec![Arrow::to(Goal::Lost(spot.at))],
            };
            for arrow in &mut arrows {
                if let Some(input) = spot.input.filter(|_| !matches!(arrow.to, Goal::Spot(_))) {
                    self.add_unknown(arrow, input);
                }
            }
            self.arrows.push(arrows);
        }
        &self.arrows
    }

    /// Puts what an input can already have around an arrow, if we do not see who gives it.
    fn add_unknown(&mut self, arrow: &mut Arrow, input: Place) {
        let branch = self
            .chains
            .unknown_input(self.project, &mut self.lists, input);
        self.add_branch(arrow, &branch);
    }

    /// The same if the arrow puts another address in front of it.
    fn add_unknown_inside(&mut self, arrow: &mut Arrow, input: Place) {
        let branch = self
            .chains
            .unknown_input(self.project, &mut self.lists, input);
        let outer = std::mem::replace(arrow, Arrow::to(arrow.to));
        self.add_branch(arrow, &branch);
        let outer = Branch {
            address: outer.address,
            layers: outer.layers,
            methods: outer.methods,
            input: None,
        };
        self.add_branch(arrow, &outer);
    }

    fn add_branch(&mut self, arrow: &mut Arrow, branch: &Branch) {
        let inner = (arrow.address.as_deref(), arrow.drops_slash);
        arrow.drops_slash = match inner {
            (Some(_), drops_slash) => drops_slash,
            _ => false,
        };
        arrow.address = join(branch.address.as_deref(), inner.0, false);
        arrow.layers = self.lists.join(arrow.layers, branch.layers);
        if arrow.methods.is_empty() {
            arrow.methods.clone_from(&branch.methods);
        }
    }

    /// The arrows from a function to a call of it. If the router comes from an input of the
    /// function, `argument` can already have an address and layers.
    fn out_of(
        &mut self,
        spot: RouterSpot,
        function: Place,
        to: RouterSpot,
        argument: impl Fn(usize) -> Option<NodeId>,
    ) -> Vec<Arrow> {
        let tree = &self.project.file(function.file).tree;
        let number = spot.input.filter(|input| {
            input.file == function.file && tree.node(input.node).parent == Some(function.node)
        });
        let Some(input) = number else {
            return self.only(to);
        };
        let params = match tree.kind(function.node) {
            Kind::Function { params, .. } | Kind::Closure { params, .. } => &params[..],
            _ => &[],
        };
        let number = params.iter().position(|&param| param == input.node);
        let to = RouterSpot { input: None, ..to };
        let Some(node) = number.and_then(argument) else {
            let mut arrow = self.arrow(to);
            self.add_unknown(&mut arrow, input);
            return vec![arrow];
        };
        let at = Place { node, ..to.at };
        let chain = self.chains.read(self.project, &mut self.lists, at);
        let branches = chain.branches.iter().map(|branch| {
            let input = branch.input;
            let mut arrow = self.arrow(RouterSpot { input, ..to });
            self.add_branch(&mut arrow, branch);
            arrow
        });
        branches.collect()
    }

    /// The code of a spot.
    pub fn place(&self, spot: u32) -> Place {
        self.spots[spot as usize].at
    }

    /// Whether a router came through this code.
    pub fn was_at(&self, at: Place) -> bool {
        self.seen.contains(&at)
    }

    fn number(&mut self, spot: RouterSpot) -> u32 {
        self.seen.insert(spot.at);
        *self.numbers.entry(spot).or_insert_with(|| {
            self.spots.push(spot);
            u32::try_from(self.spots.len() - 1).expect("there are fewer spots")
        })
    }

    /// An arrow that adds nothing.
    fn arrow(&mut self, spot: RouterSpot) -> Arrow {
        Arrow::to(Goal::Spot(self.number(spot)))
    }

    /// The only way goes to this spot, and adds nothing.
    fn only(&mut self, spot: RouterSpot) -> Vec<Arrow> {
        vec![self.arrow(spot)]
    }

    /// Where the router goes from a spot.
    fn next(&mut self, spot: RouterSpot) -> Vec<Arrow> {
        let tree = self.tree(spot);
        let node = spot.at.node;
        let lost = vec![Arrow::to(Goal::Lost(spot.at))];
        if spot.has == Has::Variable {
            return self.leave_variable(spot);
        }
        let Some(parent) = tree.node(node).parent else {
            return lost;
        };
        let up = spot.at_node(parent);
        match *tree.kind(parent) {
            Kind::Block { value, .. } if value == Some(node) => self.only(up),
            Kind::Block { .. } => self.leave_line(spot, parent),
            Kind::If { condition, .. } if condition != node => self.only(up),
            Kind::Match { on, ref arms } if on == node => {
                let arms = arms.iter().filter_map(|&arm| match *tree.kind(arm) {
                    Kind::Arm { pattern, .. } => Some(pattern),
                    _ => None,
                });
                arms.flat_map(|pattern| self.enter_pattern(spot, pattern, None))
                    .collect()
            }
            Kind::Match { .. }
            | Kind::OrReturn { .. }
            | Kind::Await { .. }
            | Kind::Async { .. }
            | Kind::Cast { .. }
            | Kind::Borrow { mutable: true, .. }
            | Kind::Unary { .. }
            | Kind::Other { .. } => self.only(up),
            // Looking at a router puts it nowhere. A list or function can still be used.
            Kind::Borrow { .. } if matches!(spot.has, Has::It | Has::Part(_)) => Vec::new(),
            Kind::Borrow { .. } => self.only(up),
            Kind::Arm { body, .. } if body == node => self.only(up),
            Kind::Let { pattern, .. } => self.enter_pattern(spot, pattern, Some(parent)),
            Kind::LetCondition { pattern, .. } | Kind::For { pattern, .. } => {
                self.enter_pattern(spot, pattern, None)
            }
            Kind::Assign { target, value, .. } if value == node => {
                match self.project.file(spot.at.file).names.variable(target) {
                    Some(variable) => self.enter_variable(spot, variable, Some(parent)),
                    // `*router = ..`
                    None => self.changed(spot, target),
                }
            }
            // `self.router = self.router.route(..)` puts the old one nowhere.
            Kind::Assign {
                target, op: None, ..
            } if target == node => Vec::new(),
            Kind::Return { .. } => match Order::root_of(tree, parent) {
                Some(root) => self.leave_function(spot, root),
                None => lost,
            },
            Kind::Break { .. } => {
                let mut around = tree.around(parent);
                match around.find(|&id| matches!(tree.kind(id), Kind::Loop { .. })) {
                    Some(node) => self.only(spot.at_node(node)),
                    None => lost,
                }
            }
            Kind::Function { .. } | Kind::Closure { .. } => self.leave_function(spot, parent),
            Kind::List { ref items } => self.enter_list(spot, parent, items),
            Kind::Field { name, .. } => match (spot.has, spot.field) {
                (Has::Part(part), _) if tree.text(name) == part.to_string() => {
                    self.only(RouterSpot { has: Has::It, ..up })
                }
                (Has::It, Some(field)) => match self.field(tree.text(name)) == field {
                    true => self.only(RouterSpot { field: None, ..up }),
                    false => Vec::new(),
                },
                _ => lost,
            },
            // `App { router }`
            Kind::Named { name, .. } if spot.has == Has::It && spot.field.is_none() => {
                let field = Some(self.field(tree.text(name)));
                match tree.node(parent).parent {
                    Some(new) if matches!(tree.kind(new), Kind::New { .. }) => {
                        self.only(RouterSpot {
                            field,
                            ..spot.at_node(new)
                        })
                    }
                    _ => lost,
                }
            }
            // `App { name, ..app }`
            Kind::New { base, .. } if base == Some(node) => self.only(up),
            Kind::Macro { .. } => self.enter_macro(spot, parent),
            Kind::Call { ref args, .. } => self.enter_call(spot, parent, args),
            Kind::MethodCall {
                receiver, ref args, ..
            } if receiver == node => self.on_router(spot, parent, args),
            Kind::MethodCall {
                receiver, ref args, ..
            } => self.enter_method(spot, parent, receiver, args),
            _ => lost,
        }
    }

    /// The number of a field with this name.
    fn field(&mut self, name: &'a str) -> u32 {
        let next = u32::try_from(self.fields.len()).expect("there are fewer fields");
        *self.fields.entry(name).or_insert(next)
    }

    fn tree(&self, spot: RouterSpot) -> &'a Tree {
        &self.project.file(spot.at.file).tree
    }

    /// A tuple such as `(router, docs)`, or a list with several routers.
    fn enter_list(&mut self, spot: RouterSpot, list: NodeId, items: &[NodeId]) -> Vec<Arrow> {
        let tree = self.tree(spot);
        let up = spot.at_node(list);
        let number = items.iter().position(|&item| item == spot.at.node);
        let is_tuple = tree.text(tree.node(list).span).starts_with('(');
        let has = match number.and_then(|number| u32::try_from(number).ok()) {
            Some(number) if is_tuple && spot.has == Has::It => Has::Part(number),
            _ => spot.has,
        };
        self.only(RouterSpot { has, ..up })
    }

    /// A line of its own, such as `config.service(load);`.
    fn leave_line(&mut self, spot: RouterSpot, block: NodeId) -> Vec<Arrow> {
        /// How many lines after it to look at.
        const MAX: usize = 50;

        let tree = self.tree(spot);
        let node = spot.at.node;
        let Kind::Block { body, value, .. } = tree.kind(block) else {
            return Vec::new();
        };
        // In `{ #[cfg(a)] { one } #[cfg(not(a))] { other } }`, both are the value.
        if tree.is_conditional(node) {
            let place = body.partition_point(|&line| line < node);
            let mut later = body[place..]
                .iter()
                .chain(value)
                .filter(|&&line| line != node);
            let is_last = later
                .by_ref()
                .take(MAX)
                .all(|&line| tree.is_conditional(line));
            if is_last && later.next().is_none() {
                return self.only(spot.at_node(block));
            }
        }
        self.changed(spot, node)
    }

    /// The variable in `routes.push(x)` or `add(&mut routes)` has the router now.
    fn changed(&mut self, spot: RouterSpot, code: NodeId) -> Vec<Arrow> {
        let file = self.project.file(spot.at.file);
        let mut node = code;
        let mut field = spot.field;
        let variable = loop {
            node = match *file.tree.kind(node) {
                Kind::MethodCall { receiver, .. } => receiver,
                // `self.router = ..`
                Kind::Field { of, name } if field.is_none() => {
                    field = Some(self.field(file.tree.text(name)));
                    of
                }
                Kind::Borrow { value, .. } | Kind::Unary { value, .. } => value,
                _ => break file.names.variable(node),
            };
        };
        match variable {
            Some(variable) => self.only(RouterSpot {
                has: Has::Variable,
                field,
                ..spot.at_node(file.names.created_at(variable))
            }),
            None => vec![Arrow::to(Goal::Lost(spot.at))],
        }
    }

    /// Whoever uses a changed variable gets the router. If it is an input such as
    /// `config: &mut ServiceConfig`, so does whoever calls the function.
    fn leave_variable(&mut self, spot: RouterSpot) -> Vec<Arrow> {
        let file = self.project.file(spot.at.file);
        let tree = &file.tree;
        let created = spot.at.node;
        let Some(variable) = file.names.variable(created) else {
            return Vec::new();
        };
        let spot = RouterSpot {
            has: Has::It,
            ..spot
        };
        let parent = tree.node(created).parent;
        // A closure has no types most of the time, as in `configure(|config| ..)`.
        let is_lent = match (parent.map(|param| tree.kind(param)), tree.kind(created)) {
            (Some(Kind::Param { mutable: true, .. }), _) => true,
            (Some(Kind::Param { ty: None, .. }), Kind::Binding { mutable, .. }) => !mutable,
            _ => false,
        };
        let mut arrows = Vec::new();
        let Some(param) = parent.filter(|_| is_lent) else {
            let uses = self.uses(spot, variable);
            for &node in &uses.all {
                arrows.push(self.arrow(spot.at_node(node)));
            }
            return arrows;
        };
        let function = tree.node(param).parent;
        let Some(function) = function else {
            return arrows;
        };
        let (Kind::Function { params, .. } | Kind::Closure { params, .. }) = tree.kind(function)
        else {
            return arrows;
        };
        let number = params.iter().position(|&one| one == param).unwrap_or(0);
        if matches!(tree.kind(function), Kind::Closure { .. }) {
            // The router that `configure(|config| ..)` is called on has the address.
            arrows.push(self.arrow(RouterSpot {
                has: Has::Adds,
                input: None,
                ..spot.at_node(function)
            }));
            return arrows;
        }
        for (call, before) in self.callers(spot, function) {
            let to = RouterSpot {
                at: call,
                calls: before,
                ..spot
            };
            let tree = self.tree(to);
            if !matches!(
                tree.kind(call.node),
                Kind::Call { .. } | Kind::MethodCall { .. }
            ) {
                arrows.push(self.arrow(RouterSpot {
                    has: Has::Adds,
                    input: None,
                    ..to
                }));
                continue;
            }
            let Some(given) = argument(tree, call.node, number) else {
                continue;
            };
            for arrow in self.changed(to, given) {
                let Goal::Spot(next) = arrow.to else {
                    arrows.push(arrow);
                    continue;
                };
                let next = self.spots[next as usize];
                let function = spot.at_node(function).at;
                let argument = |number| argument(tree, call.node, number);
                arrows.extend(self.out_of(spot, function, next, argument));
            }
        }
        if arrows.is_empty() {
            arrows.push(Arrow::to(Goal::Lost(spot.at_node(function).at)));
        }
        arrows
    }

    /// What a function or closure gives goes to whoever calls it.
    fn leave_function(&mut self, spot: RouterSpot, function: NodeId) -> Vec<Arrow> {
        let file = self.project.file(spot.at.file);
        let here = spot.at_node(function);
        match file.tree.kind(function) {
            Kind::Closure { .. } => {
                let to = RouterSpot {
                    has: Has::Makes,
                    ..here
                };
                let around = file.tree.node(function).parent;
                let around = around.map(|node| file.tree.kind(node));
                // What `map` is called on gives the address to `scope.map(|scope| ..)`.
                return match around {
                    Some(Kind::MethodCall { method, .. })
                        if matches!(file.tree.text(*method), "map" | "pipe" | "then") =>
                    {
                        self.only(RouterSpot { input: None, ..to })
                    }
                    _ => self.out_of(spot, here.at, to, |_| None),
                };
            }
            Kind::Async { .. } => return self.only(here),
            _ => {}
        }
        if attributes(file, function).any(|(_, name)| names::gives_to_a_server(name)) {
            return vec![Arrow::to(Goal::Server(here.at))];
        }
        let callers = self.callers(spot, function);
        if callers.is_empty() {
            return vec![Arrow::to(match self.project.calls().callers(here.at) {
                [] => Goal::Lost(here.at),
                _ => Goal::Tests(here.at),
            })];
        }
        let mut arrows = Vec::new();
        for (at, calls) in callers {
            let tree = &self.project.file(at.file).tree;
            let is_call = matches!(
                tree.kind(at.node),
                Kind::Call { .. } | Kind::MethodCall { .. }
            );
            let to = RouterSpot {
                at,
                has: if is_call { spot.has } else { Has::Makes },
                calls,
                ..spot
            };
            let argument = |number| argument(tree, at.node, number);
            arrows.extend(self.out_of(spot, here.at, to, argument));
        }
        arrows
    }

    /// Every call that a function can go back to, with the number of the calls around it.
    /// Also where it is only named, as in `configure(add)`.
    fn callers(&mut self, spot: RouterSpot, function: NodeId) -> Vec<(Place, u32)> {
        if let Some(last) = (spot.calls as usize).checked_sub(1) {
            return vec![self.calls[last]];
        }
        let function = Place {
            node: function,
            ..spot.at
        };
        let callers = self.callers_of(function, spot.in_tests);
        callers.iter().map(|&at| (at, 0)).collect()
    }

    fn callers_of(&mut self, function: Place, in_tests: bool) -> Rc<[Place]> {
        let project = self.project;
        let read = || {
            let calls = project.calls();
            let is_used = |at: &&Place| in_tests || !project.file(at.file).is_test(at.node);
            let all = calls.callers(function).iter();
            // Next to an own `get`, that is also the `get` in `#[utoipa::path(get)]`.
            let is_code = |at: &&Place| !is_word_in_attribute(&project.file(at.file).tree, at.node);
            let all = all
                .map(|caller| &caller.call)
                .filter(is_used)
                .filter(is_code);
            let mut all: Vec<Place> = all.copied().collect();
            all.sort_unstable();
            all.dedup();
            // A method of another type can have the same name.
            let is_sure = |at: &&Place| calls.named_targets(project, **at).contains(&function);
            let sure: Rc<[Place]> = all.iter().filter(is_sure).copied().collect();
            if sure.is_empty() { all.into() } else { sure }
        };
        let callers = self.callers.entry((function, in_tests));
        Rc::clone(callers.or_insert_with(read))
    }

    /// The number for the calls around a function that this call enters.
    fn enter(&mut self, spot: RouterSpot, call: Place) -> u32 {
        let mut depth = 0;
        let mut at = spot.calls;
        while let Some(last) = (at as usize).checked_sub(1) {
            at = self.calls[last].1;
            depth += 1;
        }
        // Then we forget them, and what comes back goes to every caller.
        let before = if depth < MAX_CALLS { spot.calls } else { 0 };
        *self.call_numbers.entry((call, before)).or_insert_with(|| {
            self.calls.push((call, before));
            u32::try_from(self.calls.len()).expect("there are fewer calls")
        })
    }

    /// Takes a value apart, as in `let (router, docs) = ..`. `from` is the line that does it.
    fn enter_pattern(
        &mut self,
        spot: RouterSpot,
        pattern: NodeId,
        from: Option<NodeId>,
    ) -> Vec<Arrow> {
        let file = self.project.file(spot.at.file);
        let tree = &file.tree;
        let mut spot = spot;
        let mut has = spot.has;
        let mut pattern = pattern;
        loop {
            match tree.kind(pattern) {
                Kind::Binding { inner: None, .. } => {
                    let Some(variable) = file.names.variable(pattern) else {
                        return Vec::new();
                    };
                    return self.enter_variable(RouterSpot { has, ..spot }, variable, from);
                }
                // `Ok(router)` and `Some(router)`.
                Kind::Pattern {
                    path: Some(path),
                    parts,
                } if parts.len() == 1 && !tree.text(tree.node(*path).span).ends_with("Err") => {
                    pattern = parts[0];
                }
                // `let App { router, .. } = app`
                Kind::Pattern {
                    path: Some(_),
                    parts,
                } if spot.field.is_some() => {
                    let part = parts.iter().find_map(|&part| match *tree.kind(part) {
                        Kind::Named { name, value } => {
                            (Some(self.field(tree.text(name))) == spot.field).then_some(value)
                        }
                        _ => None,
                    });
                    let Some(part) = part else {
                        return Vec::new();
                    };
                    pattern = part;
                    spot.field = None;
                }
                Kind::Pattern { path: None, parts } => {
                    let Has::Part(part) = has else {
                        return Vec::new();
                    };
                    let is_rest = |id: &NodeId| tree.text(tree.node(*id).span) == "..";
                    let start = parts.iter().take(part as usize + 1);
                    match parts.get(part as usize) {
                        Some(&next) if !start.into_iter().any(is_rest) => pattern = next,
                        _ => return vec![Arrow::to(Goal::Lost(spot.at))],
                    }
                    has = Has::It;
                }
                // `None`, `Err(e)` and the like have no router.
                _ => return Vec::new(),
            }
        }
    }

    /// Every place that can get the router out of a variable.
    fn enter_variable(
        &mut self,
        spot: RouterSpot,
        variable: VariableId,
        from: Option<NodeId>,
    ) -> Vec<Arrow> {
        /// Hundreds of `if x { app = app.merge(y); }` in a row would need too many arrows.
        const MANY: usize = 50;

        let file = self.project.file(spot.at.file);
        let created = spot.at_node(file.names.created_at(variable));
        let uses = self.uses(spot, variable);
        let reached = match from {
            Some(from) if uses.changes => {
                let is_wide = self
                    .wide
                    .get(&created.at)
                    .is_some_and(|&count| count > MANY);
                let reached = match is_wide {
                    true => Vec::new(),
                    false => self.uses_after(spot, variable, &uses, from),
                };
                if is_wide || reached.len() > MANY {
                    *self.wide.entry(created.at).or_default() += 1;
                    // Then we forget the order.
                    return self.only(RouterSpot {
                        has: Has::Variable,
                        ..created
                    });
                }
                reached
            }
            _ => uses.all.clone(),
        };
        let nodes = reached.into_iter();
        let mut arrows: Vec<Arrow> = nodes.map(|node| self.arrow(spot.at_node(node))).collect();
        if arrows.is_empty() && from.is_some() {
            arrows.push(Arrow::to(Goal::Lost(created.at)));
        }
        arrows
    }

    fn uses(&mut self, spot: RouterSpot, variable: VariableId) -> Rc<Uses> {
        let file = self.project.file(spot.at.file);
        let tree = &file.tree;
        let created = Place {
            node: file.names.created_at(variable),
            ..spot.at
        };
        let read = || {
            let mut uses = Uses {
                all: Vec::new(),
                changes: false,
                places: RefCell::default(),
            };
            for &node in file.names.uses_of(variable) {
                if !matches!(tree.kind(node), Kind::Path { .. }) {
                    continue;
                }
                match tree.node(node).parent.map(|parent| tree.kind(parent)) {
                    Some(Kind::Assign {
                        target, op: None, ..
                    }) if *target == node => uses.changes = true,
                    _ if is_only_a_change(tree, node) => {}
                    _ => uses.all.push(node),
                }
            }
            Rc::new(uses)
        };
        Rc::clone(self.variables.entry(created).or_insert_with(read))
    }

    /// The uses that can come after a line, before the variable gets another value.
    fn uses_after(
        &mut self,
        spot: RouterSpot,
        variable: VariableId,
        uses: &Uses,
        from: NodeId,
    ) -> Vec<NodeId> {
        let file = self.project.file(spot.at.file);
        let tree = &file.tree;
        let Some(root) = Order::root_of(tree, from) else {
            return uses.all.clone();
        };
        let order = self.project.order_of(Place {
            node: root,
            ..spot.at
        });
        let is_new_value = |node: NodeId| match *tree.kind(node) {
            Kind::Assign {
                target, op: None, ..
            } => {
                // After `#[cfg(a)] let app = ..`, it is also the `app` from before.
                let target = file.names.variable(target);
                target.is_some_and(|target| {
                    let mut all = file.names.each_version(target);
                    all.any(|one| one == variable)
                })
            }
            _ => false,
        };
        let Some(after) = order.after(tree, from, &is_new_value) else {
            return uses.all.clone();
        };
        let places = uses.places_in(root, || {
            let mut places = Places::default();
            for &node in &uses.all {
                match order.piece_of(tree, node).filter(|&piece| piece != root) {
                    Some(piece) => places.in_piece.entry(piece).or_default().push(node),
                    None => places.always.push(node),
                }
            }
            places
        });
        // After `app = app.route(..)`, there is mostly one line until the next one. So this does
        // not go through all uses again.
        let reached = after.nodes.iter();
        let reached = reached.filter_map(|piece| places.in_piece.get(piece));
        let mut found: Vec<NodeId> = reached.flatten().chain(&places.always).copied().collect();
        found.sort_unstable();
        found
    }

    /// The router is in the input of a macro.
    fn enter_macro(&mut self, spot: RouterSpot, call: NodeId) -> Vec<Arrow> {
        let file = self.project.file(spot.at.file);
        let up = spot.at_node(call);
        let path = file.tree.name_node(call);
        let name = file.tree.kind(path).name();
        let name = name.map_or("", |name| file.tree.text(name));
        match macro_name(self.project, file, path) {
            Some("vec" | "smallvec" | "join" | "try_join") => self.only(up),
            _ if is_select(self.project, up.at) => self.only(up),
            _ if names::lists_routes(name) => self.only(up),
            Some("assert" | "assert_eq" | "debug" | "format" | "info" | "println" | "trace") => {
                Vec::new()
            }
            _ => vec![Arrow::to(Goal::Lost(up.at))],
        }
    }

    /// The router is an input of one of the project's own functions.
    fn enter_own(&mut self, spot: RouterSpot, call: Place, input: usize) -> Option<Vec<Arrow>> {
        let calls = self.project.calls();
        let mut functions = calls.named_targets(self.project, call);
        if functions.is_empty() {
            functions.push(added_method(self.project, call)?);
        }
        Some(self.enter_functions(spot, call, input, &functions))
    }

    /// For `x.into()` with a router of a library, the `from` of the project that gets it.
    fn enter_from(&mut self, spot: RouterSpot, call: Place) -> Option<Vec<Arrow>> {
        let project = self.project;
        let functions = self.from_routers.get_or_insert_with(|| {
            let all = project.calls().with_last_name("from").iter();
            all.copied()
                .filter(|&at| gets_a_router(project, at))
                .collect()
        });
        let only = functions.clone();
        (only.len() == 1).then(|| self.enter_functions(spot, call, 0, &only))
    }

    /// The method of the project that a call goes to, if the router is in a field of what it is
    /// called on. Then that has a type of the project, although we do not always know which one.
    fn method_of_field(&self, spot: RouterSpot, call: Place) -> Option<Place> {
        /// How many methods with the same name to look at.
        const MAX: usize = 100;

        let field = spot.field?;
        let name = self.project.file(call.file).tree.kind(call.node).name()?;
        let name = self.project.file(call.file).tree.text(name);
        let has_it = |&&at: &&Place| {
            let parts = parts_of_self(self.project, at).into_iter();
            let mut parts = parts.filter_map(|name| self.fields.get(name));
            parts.any(|&one| one == field)
        };
        let all = self.project.calls().with_last_name(name);
        let mut all = all.iter().take(MAX).filter(has_it);
        all.next().copied().filter(|_| all.next().is_none())
    }

    fn enter_functions(
        &mut self,
        spot: RouterSpot,
        call: Place,
        input: usize,
        functions: &[Place],
    ) -> Vec<Arrow> {
        let calls = self.enter(spot, call);
        let mut arrows = Vec::new();
        for &at in functions {
            let tree = &self.project.file(at.file).tree;
            let Kind::Function { params, body, .. } = tree.kind(at.node) else {
                continue;
            };
            let pattern = params
                .get(input)
                .and_then(|&param| match *tree.kind(param) {
                    Kind::Param { pattern, .. } => Some(pattern),
                    _ => None,
                });
            match pattern.filter(|_| body.is_some()) {
                Some(pattern) => {
                    let inside = RouterSpot { at, calls, ..spot };
                    arrows.extend(self.enter_pattern(inside, pattern, None));
                }
                None => arrows.push(Arrow::to(Goal::Lost(call))),
            }
        }
        arrows
    }

    /// The router is an input of a function, or the function itself.
    fn enter_call(&mut self, spot: RouterSpot, call: NodeId, args: &[NodeId]) -> Vec<Arrow> {
        let file = self.project.file(spot.at.file);
        let tree = &file.tree;
        let up = spot.at_node(call);
        let given = RouterSpot {
            has: match spot.has {
                Has::Part(_) => spot.has,
                _ => Has::It,
            },
            ..up
        };
        let Some(input) = args.iter().position(|&arg| arg == spot.at.node) else {
            // `make()`, where `make` is a closure.
            return match (spot.has, args) {
                (Has::Adds, &[arg]) => self.changed(up, arg),
                _ => self.only(given),
            };
        };
        if let Some(arrows) = self.enter_own(spot, up.at, input) {
            return arrows;
        }
        let path = tree.name_node(call);
        let name = tree.kind(path).name().map_or("", |name| tree.text(name));
        if name == "drop" {
            return Vec::new();
        }
        let names = file.names.globals(path);
        let is_server = names::starts_a_server(name)
            || names.iter().any(|name| name.ends_with("HttpServer::new"));
        if is_server {
            return vec![Arrow::to(Goal::Server(up.at))];
        }
        // After `use axum::routing::*`, a name can be from there too.
        let is_kept = matches!(name, "Ok" | "Some")
            || names::router_method(name) == Some(RouterMethod::Keeps)
            || matches!(name, "from" | "new" | "pin" | "ready" | "take")
                && (names.is_empty() || names.iter().any(|name| !Self::is_around(name)));
        let is_part = names
            .iter()
            .any(|name| names::router_part(name) != RouterPart::Other);
        if is_kept || is_part || matches!(spot.has, Has::Makes | Has::Adds) {
            return self.only(given);
        }
        if spot.field.is_some() {
            return vec![Arrow::to(Goal::Lost(up.at))];
        }
        self.maybe_around(given, up.at)
    }

    /// Whether a function such as `NormalizePath::new` can put something around a router.
    /// `Arc::new` and others from the standard library do not.
    fn is_around(function: &str) -> bool {
        let package = function.split("::").next().unwrap_or_default();
        let owner = function.rsplit("::").nth(1).unwrap_or_default();
        !matches!(
            package,
            "alloc" | "core" | "once_cell" | "parking_lot" | "std" | "tokio"
        ) && !matches!(owner, "" | "Router" | "Service")
    }

    /// We do not know what a function of a library does with a router, so it can put something
    /// around it.
    fn maybe_around(&mut self, spot: RouterSpot, code: Place) -> Vec<Arrow> {
        let layer = Layer {
            at: code,
            is_sure: false,
        };
        let layers = self.lists.add(layer, 0);
        vec![Arrow {
            layers,
            ..self.arrow(spot)
        }]
    }

    /// A method is called on the router, such as `router.layer(auth)`.
    fn on_router(&mut self, spot: RouterSpot, call: NodeId, args: &[NodeId]) -> Vec<Arrow> {
        let tree = self.tree(spot);
        let up = spot.at_node(call);
        let name = tree.kind(call).name().map_or("", |name| tree.text(name));
        if let Some(arrows) = self.enter_own(spot, up.at, 0) {
            return arrows;
        }
        if let Some(function) = self.method_of_field(spot, up.at) {
            return self.enter_functions(spot, up.at, 0, &[function]);
        }
        if name == "into"
            && spot.field.is_none()
            && let Some(arrows) = self.enter_from(spot, up.at)
        {
            return arrows;
        }
        if names::starts_a_server(name) {
            return vec![Arrow::to(Goal::Server(up.at))];
        }
        if name == "split_for_parts" {
            return self.only(RouterSpot {
                has: Has::Part(0),
                ..up
            });
        }
        let closure = args.iter().find_map(|&arg| match tree.kind(arg) {
            Kind::Closure { params, .. } => Some(params),
            _ => None,
        });
        let method = names::router_method(name);
        if spot.field.is_some() && method != Some(RouterMethod::Keeps) && closure.is_none() {
            // It is about the struct, and not about the router in it.
            return vec![Arrow::to(Goal::Lost(up.at))];
        }
        match (method, closure) {
            (Some(RouterMethod::Layer(around)), _) => {
                let is_outside = spot.is_rest && around == Around::Routes;
                let mut layers = 0;
                for &node in args.iter().rev().filter(|_| !is_outside) {
                    let layer = Layer {
                        at: Place { node, ..up.at },
                        is_sure: around != Around::Sometimes,
                    };
                    layers = self.lists.add(layer, layers);
                }
                vec![Arrow {
                    layers,
                    ..self.arrow(up)
                }]
            }
            // `routes.fold(Router::new(), |all, one| all.merge(one))`
            (None, Some(params)) if names::gives_to_a_closure(name) => {
                let input = usize::from(name == "fold");
                let param = params.get(input).map(|&param| tree.kind(param));
                match param {
                    Some(&Kind::Param { pattern, .. }) => self.enter_pattern(spot, pattern, None),
                    _ => self.only(up),
                }
            }
            (Some(_), _) => self.only(up),
            (None, _) => self.maybe_around(up, up.at),
        }
    }

    /// The router is an input of a method, such as `app.nest("/api", router)`.
    fn enter_method(
        &mut self,
        spot: RouterSpot,
        call: NodeId,
        receiver: NodeId,
        args: &[NodeId],
    ) -> Vec<Arrow> {
        let tree = self.tree(spot);
        let up = spot.at_node(call);
        let name = tree.kind(call).name().map_or("", |name| tree.text(name));
        let input = args
            .iter()
            .position(|&arg| arg == spot.at.node)
            .unwrap_or(0);
        if let Some(arrows) = self.enter_own(spot, up.at, input + 1) {
            return arrows;
        }
        if names::starts_a_server(name) {
            return vec![Arrow::to(Goal::Server(up.at))];
        }
        let place = |node: NodeId| Place { node, ..up.at };
        let method = names::router_method(name);
        let is_rest = spot.is_rest || method == Some(RouterMethod::Rest);
        let given = RouterSpot {
            has: Has::It,
            is_rest,
            ..up
        };
        // `auth_layer.layer(router)`
        if let Some(RouterMethod::Layer(Around::Before)) = method
            && name != "and"
        {
            let layer = Layer {
                at: place(receiver),
                is_sure: true,
            };
            let layers = self.lists.add(layer, 0);
            return vec![Arrow {
                layers,
                ..self.arrow(given)
            }];
        }
        if method == Some(RouterMethod::Beside) {
            return self.only(given);
        }
        let chain = self
            .chains
            .read(self.project, &mut self.lists, place(receiver));
        let own = match method {
            Some(RouterMethod::Route | RouterMethod::Nest) if input > 0 => {
                let last = (spot.calls as usize).checked_sub(1);
                let call = last.map(|last| self.calls[last].0);
                addresses::read_in(self.project, place(args[0]), call)
            }
            Some(RouterMethod::Rest) if chain.part != RouterPart::Methods => {
                vec!["/*".to_owned()]
            }
            // We do not know what `other.add("/a", router)` does.
            None if input > 0 && matches!(tree.kind(args[0]), Kind::Literal(Literal::Text)) => {
                vec![UNKNOWN.to_owned()]
            }
            _ => Vec::new(),
        };
        let own: Vec<Option<String>> = match own.is_empty() {
            true => vec![None],
            false => own.into_iter().map(Some).collect(),
        };
        // `builder.serve_with(io, app)` can be about anything.
        let nothing = [Branch::default()];
        let branches = match (method, chain.part) {
            (None, RouterPart::Other) => &nothing[..],
            _ => &chain.branches,
        };
        let mut arrows = Vec::new();
        for branch in branches {
            for own in &own {
                let mut arrow = Arrow {
                    address: own.clone(),
                    drops_slash: method == Some(RouterMethod::Nest),
                    ..self.arrow(RouterSpot {
                        input: branch.input,
                        ..given
                    })
                };
                if let Some(input) = spot.input {
                    self.add_unknown_inside(&mut arrow, input);
                }
                self.add_branch(&mut arrow, branch);
                arrows.push(arrow);
            }
        }
        arrows
    }
}

impl RouterSpot {
    /// The same for other code in the file.
    fn at_node(self, node: NodeId) -> Self {
        RouterSpot {
            at: Place { node, ..self.at },
            ..self
        }
    }
}

impl Arrow {
    fn to(to: Goal) -> Self {
        Arrow {
            to,
            address: None,
            drops_slash: false,
            layers: 0,
            methods: Vec::new(),
        }
    }
}

/// What a call gives to the input with this number. What a method is called on has number 0.
pub fn argument(tree: &Tree, call: NodeId, number: usize) -> Option<NodeId> {
    match tree.kind(call) {
        Kind::Call { args, .. } => args.get(number).copied(),
        Kind::MethodCall { receiver, args, .. } => match number.checked_sub(1) {
            Some(number) => args.get(number).copied(),
            None => Some(*receiver),
        },
        _ => None,
    }
}

/// The names of the fields that `self` has in a method.
fn parts_of_self(project: &Project, method: Place) -> Vec<&str> {
    let File { tree, names, .. } = project.file(method.file);
    let around = tree.node(method.node).parent.map(|node| tree.kind(node));
    let Some(Kind::Impl { target, .. }) = around else {
        return Vec::new();
    };
    let types = names.globals(tree.name_node(*target)).iter();
    let types = types.flat_map(|name| project.defined(name));
    let parts = types.flat_map(|ty| {
        let tree = &project.file(ty.file).tree;
        let parts = match tree.kind(ty.node) {
            Kind::TypeDef { parts, .. } => &parts[..],
            _ => &[],
        };
        parts.iter().filter_map(|&part| match *tree.kind(part) {
            Kind::FieldDef { name, .. } => Some(tree.text(name?)),
            _ => None,
        })
    });
    parts.collect()
}

/// Whether the first input of a function is a router of a library.
fn gets_a_router(project: &Project, function: Place) -> bool {
    let Kind::Function { params, .. } = project.file(function.file).tree.kind(function.node) else {
        return false;
    };
    let ty = params.first().and_then(|&node| {
        let param = Place { node, ..function };
        project.type_of(param)
    });
    ty.is_some_and(|ty| !project.is_own(&ty.name) && ty.name.ends_with("Router"))
}

/// Whether a name is only in something like `#[path(get)]`, and not in code that runs.
fn is_word_in_attribute(tree: &Tree, node: NodeId) -> bool {
    matches!(tree.kind(node), Kind::Path { .. })
        && tree
            .around(node)
            .take_while(|&id| !matches!(tree.kind(id), Kind::Function { .. } | Kind::Block { .. }))
            .any(|id| matches!(tree.kind(id), Kind::Attribute { .. }))
}

/// Whether a line such as `config.service(load);` only adds to a variable.
fn is_only_a_change(tree: &Tree, usage: NodeId) -> bool {
    let mut node = usage;
    while let Some(parent) = tree.node(node).parent {
        match *tree.kind(parent) {
            Kind::MethodCall { receiver, .. } if receiver == node => {
                let name = tree.kind(parent).name().map_or("", |name| tree.text(name));
                if names::starts_a_server(name) {
                    return false;
                }
            }
            Kind::Block { value, .. } => return value != Some(node) && node != usage,
            _ => return false,
        }
        node = parent;
    }
    false
}
