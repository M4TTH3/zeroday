//! Reads what is already in a router when something is added to it.
//!
//! In `web::scope("/a").wrap(auth).service(load)` that is the address `/a` and the layer
//! `auth`. In actix, rocket and salvo a layer is around the whole router, no matter if it comes
//! before or after a route. In axum, `layer` is only around what comes before it, so `routers`
//! finds those.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use zeroday_ast::{File, FileId, Kind, Literal, NodeId, Place, Project, Span, Tree, VariableId};

use crate::addresses::{self, UNKNOWN, join};
use crate::handlers::HttpMethod;
use crate::library::{self, Around, RouterMethod, RouterPart};
use crate::values::{all_values, first_value, is_none, is_nothing};

/// Something around a router, such as `auth` in `layer(auth)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Layer {
    /// The code of it.
    pub at: Place,
    /// Whether it is always there.
    pub is_sure: bool,
}

/// Lists of layers, from the inside to the outside. Two that end the same share that part.
#[derive(Default)]
pub struct Lists {
    /// The first layer of each list, and the number of the list with the others.
    all: Vec<(Layer, List)>,
    numbers: HashMap<(Layer, List), List>,
}

/// The number of a list, so the same one always has the same number. 0 is the empty one.
pub type List = u32;

impl Lists {
    /// Puts one more layer inside of the others.
    pub fn add(&mut self, layer: Layer, others: List) -> List {
        *self.numbers.entry((layer, others)).or_insert_with(|| {
            self.all.push((layer, others));
            List::try_from(self.all.len()).expect("a project has fewer layers")
        })
    }

    /// All layers in a list.
    pub fn read(&self, list: List) -> Vec<Layer> {
        let mut found = Vec::new();
        let mut list = list;
        while let Some(&(layer, others)) = (list as usize).checked_sub(1).map(|at| &self.all[at]) {
            found.push(layer);
            list = others;
        }
        found
    }

    /// Puts all layers of a list inside of the others.
    pub fn join(&mut self, inner: List, others: List) -> List {
        let layers = self.read(inner).into_iter().rev();
        layers.fold(others, |others, layer| self.add(layer, others))
    }

    /// For two ways to the same address. A layer that only one of them has is not sure.
    pub fn merge(&mut self, one: List, other: List) -> List {
        /// How many layers to keep that are not sure. After hundreds of lines such as
        /// `if x { app = app.layer(y); }`, each address would have all of them.
        const MAX: usize = 100;

        if one == other {
            return one;
        }
        let (ours, theirs) = (self.read(one), self.read(other));
        let sure = |layers: &[Layer]| -> HashSet<Place> {
            let layers = layers.iter().filter(|layer| layer.is_sure);
            layers.map(|layer| layer.at).collect()
        };
        let (our_sure, their_sure) = (sure(&ours), sure(&theirs));
        let mut seen = HashSet::new();
        let mut merged = Vec::new();
        for layer in ours.into_iter().chain(theirs) {
            if seen.insert(layer.at) {
                merged.push(Layer {
                    is_sure: our_sure.contains(&layer.at) && their_sure.contains(&layer.at),
                    ..layer
                });
            }
        }
        // Always the same ones, so that a loop comes to an end.
        let unsure = merged.iter().filter(|layer| !layer.is_sure);
        let mut unsure: Vec<Place> = unsure.map(|layer| layer.at).collect();
        if unsure.len() > MAX {
            let (_, &mut last, _) = unsure.select_nth_unstable(MAX - 1);
            merged.retain(|layer| layer.is_sure || layer.at <= last);
        }
        let layers = merged.into_iter().rev();
        layers.fold(0, |others, layer| self.add(layer, others))
    }
}

/// What some code that makes a router already has.
#[derive(Clone, Debug)]
pub struct Chain {
    /// Never empty. There are several for `resource(["/a", "/b"])`, for `a.or(b)` in warp, and
    /// for a function that can give more than one router.
    pub branches: Vec<Branch>,
    /// What it is.
    pub part: RouterPart,
}

/// One address of a router, and what is around it there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Branch {
    /// Has a [`UNKNOWN`] for each part that we do not know. `None` if there is no address.
    pub address: Option<String>,
    /// The layers that are around everything in it.
    pub layers: List,
    /// The methods that it answers, if it says so.
    pub methods: Vec<HttpMethod>,
    /// The input of a function that the router comes from, as `scope` in
    /// `scope.route("/a", load)`. Whoever calls the function can have an address in front.
    pub input: Option<Place>,
}

impl Default for Chain {
    fn default() -> Self {
        Chain {
            branches: vec![Branch::default()],
            part: RouterPart::Other,
        }
    }
}

impl Chain {
    fn with_addresses(addresses: Vec<String>, part: RouterPart) -> Self {
        let one = |address| Branch {
            address: Some(address),
            ..Branch::default()
        };
        match addresses.is_empty() {
            true => Chain {
                part,
                ..Chain::default()
            },
            false => Chain {
                branches: addresses.into_iter().map(one).collect(),
                part,
            },
        }
    }

    /// All branches of some routers, of which only one is used.
    fn one_of<'a>(chains: impl Iterator<Item = &'a Chain>, lists: &mut Lists) -> Self {
        let mut branches = Vec::new();
        let mut part = RouterPart::Other;
        for chain in chains {
            branches.extend(chain.branches.iter().cloned());
            if part == RouterPart::Other {
                part = chain.part;
            }
        }
        Chain { branches, part }.fewer(lists)
    }

    /// Changes each branch.
    fn each(mut self, change: impl Fn(&mut Branch)) -> Self {
        self.branches.iter_mut().for_each(change);
        self
    }

    /// Without branches that are there twice. If there are too many, we do not know the address.
    fn fewer(mut self, lists: &mut Lists) -> Self {
        /// Nobody writes more for one router.
        const MAX: usize = 50;

        let mut found: Vec<Branch> = Vec::new();
        let has_too_many = self.branches.iter().any(|branch| {
            if !found.contains(branch) {
                found.push(branch.clone());
            }
            found.len() > MAX
        });
        if has_too_many {
            let layers = found.iter().map(|branch| branch.layers);
            let layers = layers.reduce(|all, layers| lists.merge(all, layers));
            found = vec![Branch {
                address: Some(UNKNOWN.to_owned()),
                layers: layers.unwrap_or_default(),
                ..Branch::default()
            }];
        }
        self.branches = match found.is_empty() {
            true => vec![Branch::default()],
            false => found,
        };
        self
    }
}

impl Branch {
    /// Puts another one inside of this one.
    pub fn with(&self, inner: &Branch, lists: &mut Lists) -> Branch {
        let mut methods = self.methods.clone();
        methods.extend(&inner.methods);
        Branch {
            address: join(self.address.as_deref(), inner.address.as_deref(), false),
            layers: lists.join(inner.layers, self.layers),
            methods,
            input: self.input,
        }
    }
}

/// Reads chains, each only once.
#[derive(Default)]
pub struct Chains {
    known: HashMap<Place, Rc<Chain>>,
    /// The layers that a variable gets in a line of their own, as in `config.app_data(x);`.
    variables: HashMap<Place, List>,
    /// Whether a file uses a library where a router has no address of its own.
    plain: HashMap<FileId, bool>,
}

impl Chains {
    /// What some code already has.
    pub fn read(&mut self, project: &Project, lists: &mut Lists, at: Place) -> Rc<Chain> {
        let mut started = HashSet::new();
        let mut todo = vec![(at, false)];
        while let Some((at, is_ready)) = todo.pop() {
            if self.known.contains_key(&at) {
                continue;
            }
            let needed = Needed::of(project, at);
            if is_ready || needed.is_empty() {
                let chain = self.put_together(project, lists, at, &needed);
                self.known.insert(at, chain);
            } else if started.insert(at) {
                todo.push((at, true));
                let all = needed.values.into_iter().chain(needed.args);
                todo.extend(all.map(|at| (at, false)));
            }
        }
        self.known.get(&at).cloned().unwrap_or_default()
    }

    fn put_together(
        &mut self,
        project: &Project,
        lists: &mut Lists,
        at: Place,
        needed: &Needed,
    ) -> Rc<Chain> {
        // One that needs itself is not there yet.
        let get = |place: &Place| self.known.get(place).cloned().unwrap_or_default();
        let values: Vec<Rc<Chain>> = needed.values.iter().map(get).collect();
        let args: Vec<Rc<Chain>> = needed.args.iter().map(get).collect();
        let file = project.file(at.file);
        let tree = &file.tree;
        if let Some(function) = needed.function {
            let values = values.iter().map(|chain| &**chain);
            let given = Chain::one_of(values, lists);
            return Rc::new(from_function(project, lists, function, &given, &args));
        }
        match (tree.kind(at.node), &values[..]) {
            (Kind::MethodCall { method, args, .. }, [first, more @ ..]) => {
                let name = tree.text(*method);
                let args: Vec<Place> = args.iter().map(|&node| Place { node, ..at }).collect();
                match (name, more) {
                    _ if library::leaves_the_router(name) => Rc::default(),
                    ("or", [other]) => {
                        Rc::new(Chain::one_of([&**first, &**other].into_iter(), lists))
                    }
                    ("and", [other]) => Rc::new(add_filter(project, lists, first, other, args[0])),
                    _ => Rc::new(add_method(project, lists, first, name, &args)),
                }
            }
            (Kind::Path { .. }, _) => self.variable(project, lists, at, &values),
            (Kind::Call { .. } | Kind::Macro { .. }, []) => {
                let chain = start(project, lists, at);
                match chain.part {
                    RouterPart::Other => Rc::new(self.unknown(project, at)),
                    _ => Rc::new(chain),
                }
            }
            // An own type around a router, as in `App { router: Router::new(), port }`.
            (Kind::New { .. }, all) => {
                let is_known = |chain: &&Chain| chain.part != RouterPart::Other;
                let routers = all.iter().map(|chain| &**chain).filter(is_known);
                Rc::new(Chain::one_of(routers, lists))
            }
            (_, []) => Rc::new(self.unknown(project, at)),
            (_, [only]) => Rc::clone(only),
            (_, all) => Rc::new(Chain::one_of(all.iter().map(|chain| &**chain), lists)),
        }
    }

    fn variable(
        &mut self,
        project: &Project,
        lists: &mut Lists,
        at: Place,
        values: &[Rc<Chain>],
    ) -> Rc<Chain> {
        let file = project.file(at.file);
        let Some(variable) = file.names.variable(at.node) else {
            return Rc::new(self.unknown(project, at));
        };
        // The first version is also there when somebody uses another one.
        let versions = Vec::from_iter(file.names.each_version(variable));
        let variable = versions.last().copied().unwrap_or(variable);
        let created = Place {
            node: file.names.created_at(variable),
            ..at
        };
        let mut starts = values.to_vec();
        starts.extend(param_of(&file.tree, created.node).map(|node| {
            Rc::new(Chain {
                branches: vec![Branch {
                    input: Some(Place { node, ..at }),
                    ..Branch::default()
                }],
                part: part_of_input(file, node),
            })
        }));
        if starts.len() < versions.len() {
            starts.push(Rc::new(self.unknown(project, at)));
        }
        let first = match &starts[..] {
            [only] => Rc::clone(only),
            all => Rc::new(Chain::one_of(all.iter().map(|chain| &**chain), lists)),
        };
        let layers = match self.variables.get(&created) {
            Some(&layers) => layers,
            None => {
                let layers = layers_of(project, lists, at, variable);
                self.variables.insert(created, layers);
                layers
            }
        };
        if layers == 0 {
            return first;
        }
        let mut chain = (*first).clone();
        for branch in &mut chain.branches {
            branch.layers = lists.join(branch.layers, layers);
        }
        Rc::new(chain)
    }

    /// For code that we cannot read, such as a function of a library.
    fn unknown(&mut self, project: &Project, at: Place) -> Chain {
        let tree = &project.file(at.file).tree;
        let name = tree.kind(tree.name_node(at.node)).name();
        // `get(load)`
        if name.is_some_and(|name| library::is_router(tree.text(name))) {
            return Chain::default();
        }
        let ty = project.type_of(at).map(|ty| ty.name);
        // `Routes::new()` most likely gives a `Routes`.
        let ty = ty.or_else(|| match *tree.kind(at.node) {
            Kind::Call { callee, .. } => {
                let names = project.file(at.file).names.globals(callee);
                let name = names.first().map_or("", String::as_str);
                let name = match name {
                    "" => tree.text(tree.node(callee).span),
                    name => name,
                };
                let (owner, _) = name.rsplit_once("::")?;
                let last = owner.rsplit("::").next()?;
                last.starts_with(char::is_uppercase)
                    .then(|| owner.to_owned())
            }
            Kind::List { .. } | Kind::Macro { .. } => Some("std::vec::Vec".to_owned()),
            _ => None,
        });
        Chain::with_addresses(self.in_front(project, at.file, ty), RouterPart::Other)
    }

    /// What is in front of the addresses in a router with this type that we cannot follow. A
    /// `Router` of axum has no address of its own, but a `Scope` of actix has one.
    fn in_front(&mut self, project: &Project, file: FileId, ty: Option<String>) -> Vec<String> {
        let has_some = match ty {
            Some(ty) => library::can_have_an_address(&ty),
            None => !*self.plain.entry(file).or_insert_with(|| {
                let tree = &project.file(file).tree;
                let is_plain = |&name: &Span| library::has_plain_routers(tree.text(name));
                tree.nodes().any(|node| match tree.kind(node) {
                    Kind::Import { path, .. } => path.first().is_some_and(is_plain),
                    _ => false,
                })
            }),
        };
        has_some.then(|| UNKNOWN.to_owned()).into_iter().collect()
    }

    /// The same for an input of a function, if we cannot tell what it gets. That can also have
    /// a layer.
    pub fn unknown_input(&mut self, project: &Project, lists: &mut Lists, input: Place) -> Branch {
        let file = project.file(input.file);
        let ty = match *file.tree.kind(input.node) {
            Kind::Param { ty: Some(ty), .. } => {
                let names = file.names.globals(ty);
                let text = || file.tree.text(file.tree.node(ty).span).to_owned();
                Some(names.first().cloned().unwrap_or_else(text))
            }
            _ => None,
        };
        let address = self.in_front(project, input.file, ty).pop();
        let layer = Layer {
            at: input,
            is_sure: false,
        };
        let layers = match address {
            Some(_) => lists.add(layer, 0),
            None => 0,
        };
        Branch {
            address,
            layers,
            ..Branch::default()
        }
    }
}

/// The code that has to be read before some other code.
#[derive(Default)]
struct Needed {
    /// The code that its value comes from.
    values: Vec<Place>,
    /// The project's own function that is called, if `values` are in there.
    function: Option<Place>,
    /// What that function gets.
    args: Vec<Place>,
}

impl Needed {
    fn is_empty(&self) -> bool {
        self.values.is_empty() && self.args.is_empty()
    }

    fn of(project: &Project, at: Place) -> Self {
        let file = project.file(at.file);
        let tree = &file.tree;
        let here = |nodes: &[NodeId]| Needed {
            values: nodes.iter().map(|&node| Place { node, ..at }).collect(),
            ..Needed::default()
        };
        let name = tree.kind(tree.name_node(at.node)).name();
        let name = name.map_or("", |name| tree.text(name));
        match *tree.kind(at.node) {
            Kind::MethodCall {
                receiver, ref args, ..
            } => match (name, &args[..]) {
                ("and" | "or", &[arg]) => here(&[receiver, arg]),
                _ if library::router_method(name).is_some() => here(&[receiver]),
                _ => {
                    let mut all = vec![receiver];
                    all.extend(args);
                    Self::of_function(project, at, &all).unwrap_or_else(|| here(&[receiver]))
                }
            },
            Kind::Borrow { value, .. }
            | Kind::OrReturn { value }
            | Kind::Await { value }
            | Kind::Cast { value, .. } => here(&[value]),
            Kind::Block { .. } | Kind::If { .. } | Kind::Match { .. } => {
                let mut values = tree.last_values(at.node);
                let is_empty = |node| {
                    node == at.node
                        || is_none(tree, node)
                        || is_nothing(project, Place { node, ..at })
                };
                values.retain(|&value| !is_empty(value));
                here(&values)
            }
            Kind::New {
                ref fields, base, ..
            } => {
                let values = fields.iter().map(|&field| match *tree.kind(field) {
                    Kind::Named { value, .. } => value,
                    _ => field,
                });
                here(&values.chain(base).collect::<Vec<_>>())
            }
            Kind::Path { .. } => {
                let variables = file.names.variable(at.node).into_iter();
                let variables = variables.flat_map(|one| file.names.each_version(one));
                here(&Vec::from_iter(
                    variables.filter_map(|one| first_value(file, one)),
                ))
            }
            Kind::Call { ref args, .. } => match (name, &args[..]) {
                ("Ok" | "Some", &[value]) => here(&[value]),
                _ => Self::of_function(project, at, args).unwrap_or_default(),
            },
            _ => Needed::default(),
        }
    }

    /// For a call of one of the project's own functions.
    fn of_function(project: &Project, at: Place, args: &[NodeId]) -> Option<Self> {
        let [function] = project.calls().named_targets(project, at)[..] else {
            return None;
        };
        // A `None` is no router.
        let tree = &project.file(function.file).tree;
        let mut values = all_values(project, function);
        values.retain(|&value| !is_none(tree, value));
        let there = |node: NodeId| Place { node, ..function };
        (!values.is_empty()).then(|| Needed {
            values: values.into_iter().map(there).collect(),
            function: Some(function),
            args: args.iter().map(|&node| Place { node, ..at }).collect(),
        })
    }
}

/// What a call of an own function gives. `given` is what comes out of the function, and `args`
/// what goes in, which can already be a router with an address.
fn from_function(
    project: &Project,
    lists: &mut Lists,
    function: Place,
    given: &Chain,
    args: &[Rc<Chain>],
) -> Chain {
    let Kind::Function { params, .. } = project.file(function.file).tree.kind(function.node) else {
        return given.clone();
    };
    let mut branches = Vec::new();
    for branch in &given.branches {
        let input = branch.input.filter(|input| input.file == function.file);
        let number = input.and_then(|input| params.iter().position(|&one| one == input.node));
        match number.and_then(|number| args.get(number)) {
            Some(outer) => {
                let outer = outer.branches.iter();
                branches.extend(outer.map(|outer| outer.with(branch, lists)));
            }
            None => branches.push(branch.clone()),
        }
    }
    let part = given.part;
    Chain { branches, part }.fewer(lists)
}

/// The parameter that creates a variable, as in `fn add(scope: Scope)`.
fn param_of(tree: &Tree, created: NodeId) -> Option<NodeId> {
    let parent = tree.node(created).parent?;
    matches!(tree.kind(parent), Kind::Param { .. }).then_some(parent)
}

/// Reads `one.and(other)` of warp, which needs both. `at` is the other one.
fn add_filter(
    project: &Project,
    lists: &mut Lists,
    one: &Chain,
    other: &Chain,
    at: Place,
) -> Chain {
    // `and(warp::body::json())` keeps nobody out, but `and(with_login())` can.
    let file = project.file(at.file);
    let is_warp = |name: &String| name.starts_with("warp::");
    let names = file.names.globals(file.tree.name_node(at.node));
    let is_warp = names.iter().any(is_warp);
    let mut branches = Vec::new();
    for outer in &one.branches {
        for inner in &other.branches {
            let mut both = outer.with(inner, lists);
            if !is_warp
                && inner
                    .address
                    .as_ref()
                    .is_none_or(|address| address == UNKNOWN)
            {
                let layer = Layer { at, is_sure: true };
                both.address.clone_from(&outer.address);
                both.layers = lists.add(layer, both.layers);
            }
            branches.push(both);
        }
    }
    let part = one.part;
    Chain { branches, part }.fewer(lists)
}

/// Reads a method such as `wrap(auth)`.
fn add_method(
    project: &Project,
    lists: &mut Lists,
    chain: &Chain,
    name: &str,
    args: &[Place],
) -> Chain {
    let mut chain = chain.clone();
    let around = match library::router_method(name) {
        Some(RouterMethod::Layer(around)) => Some(around),
        _ => None,
    };
    let is_around = match around {
        Some(Around::All | Around::Sometimes) => true,
        Some(_) => chain.part == RouterPart::Layers,
        None => false,
    };
    // `guard(guard::Get())`
    let guards = match (name, args) {
        ("guard", &[at]) => method_of_guard(project, at),
        // `web::route().method(Method::GET)`
        ("method", &[at]) => HttpMethod::all_in(&project.file(at.file).tree, at.node),
        _ => Vec::new(),
    };
    if !guards.is_empty() {
        chain = chain.each(|branch| branch.methods.clone_from(&guards));
    }
    match (name, args) {
        (_, [layer, ..]) if is_around => {
            let layer = Layer {
                at: *layer,
                is_sure: around != Some(Around::Sometimes),
            };
            for branch in &mut chain.branches {
                branch.layers = lists.add(layer, branch.layers);
            }
        }
        // From salvo.
        ("path", &[at]) if chain.part == RouterPart::Router => {
            let inner = Chain::with_addresses(addresses::read(project, at), chain.part);
            let both = chain.branches.iter().flat_map(|outer| {
                let inner = inner.branches.iter();
                inner
                    .map(|inner| outer.with(inner, lists))
                    .collect::<Vec<_>>()
            });
            chain.branches = both.collect();
        }
        _ => {}
    }
    chain.fewer(lists)
}

/// The method that a guard of actix lets in, as in `guard::Get()`. Empty if it can be more.
fn method_of_guard(project: &Project, at: Place) -> Vec<HttpMethod> {
    let tree = &project.file(at.file).tree;
    let Kind::Call { callee, args } = tree.kind(at.node) else {
        return Vec::new();
    };
    let name = tree.kind(*callee).name().map_or("", |name| tree.text(name));
    match (name, &args[..]) {
        (_, []) => HttpMethod::named(name).into_iter().collect(),
        ("Method", &[method]) => HttpMethod::all_in(tree, method),
        _ => Vec::new(),
    }
}

/// Reads a function that starts a router, such as `web::scope("/a")`.
fn start(project: &Project, lists: &mut Lists, at: Place) -> Chain {
    let file = project.file(at.file);
    let tree = &file.tree;
    let args = match tree.kind(at.node) {
        Kind::Call { args, .. } | Kind::Macro { args, .. } => &args[..],
        _ => &[],
    };
    let path = tree.name_node(at.node);
    let names = file.names.globals(path);
    let parts = names.iter().map(|name| library::router_part(name));
    let part = parts.max_by_key(|&part| part != RouterPart::Other);
    let part = part.unwrap_or_default();
    let name = tree.kind(path).name().map_or("", |name| tree.text(name));
    let place = |node: NodeId| Place { node, ..at };
    let addresses = match (part, name, args) {
        (RouterPart::Filter, "path", _) if matches!(tree.kind(at.node), Kind::Macro { .. }) => {
            vec![warp_path(tree, args)]
        }
        (RouterPart::Filter, "path", &[address]) => {
            let mut all = addresses::read(project, place(address));
            for address in all.iter_mut().filter(|address| *address != UNKNOWN) {
                address.insert(0, '/');
            }
            all
        }
        (RouterPart::Filter, "param", _) => vec!["/{}".to_owned()],
        (RouterPart::Filter, "tail", _) => vec!["/*".to_owned()],
        // Nothing can come after it.
        (RouterPart::Filter, "end", _) => vec![String::new()],
        (RouterPart::Router, "resource" | "scope" | "with_path", &[address, ..]) => {
            addresses::read(project, place(address))
        }
        _ => Vec::new(),
    };
    let chain = Chain::with_addresses(addresses, part);
    match (part, name, args) {
        (RouterPart::Filter | RouterPart::Methods, _, []) => {
            chain.each(|branch| branch.methods = HttpMethod::named(name).into_iter().collect())
        }
        (RouterPart::Router, "with_hoop", &[layer, ..]) => {
            let layer = Layer {
                at: place(layer),
                is_sure: true,
            };
            let layers = lists.add(layer, 0);
            chain.each(|branch| branch.layers = layers)
        }
        _ => chain,
    }
}

/// The address in `warp::path!("users" / u64 / "edit")`.
fn warp_path(tree: &Tree, args: &[NodeId]) -> String {
    let mut found = String::new();
    for id in args.iter().flat_map(|&arg| tree.inside(arg)) {
        match tree.kind(id) {
            Kind::Literal(Literal::Text) => {
                found.push('/');
                found.push_str(tree.text(tree.node(id).span).trim_matches('"'));
            }
            Kind::Path { .. } => found.push_str("/{}"),
            Kind::Binary { .. } => {}
            _ => found.push_str(UNKNOWN),
        }
    }
    found
}

/// What an input such as `config: &mut ServiceConfig` is.
fn part_of_input(file: &File, param: NodeId) -> RouterPart {
    let Kind::Param { ty: Some(ty), .. } = *file.tree.kind(param) else {
        return RouterPart::Other;
    };
    let names = file.names.globals(ty).iter();
    let mut parts = names.map(|name| library::router_part(&format!("{name}::new")));
    let part = parts.find(|&part| part != RouterPart::Other);
    part.unwrap_or_default()
}

/// The layers that a variable gets after it was created, as in `config.app_data(x);` or
/// `router = router.hoop(auth)`. We do not look at the order, so they are not sure.
fn layers_of(project: &Project, lists: &mut Lists, at: Place, variable: VariableId) -> List {
    let file = project.file(at.file);
    let tree = &file.tree;
    let mut found = 0;
    let mut add = |node: NodeId| {
        let layer = Layer {
            at: Place { node, ..at },
            is_sure: false,
        };
        found = lists.add(layer, found);
    };
    for &usage in file.names.uses_of(variable) {
        let mut layers = Vec::new();
        let mut node = usage;
        while let Some(parent) = tree.node(node).parent
            && let Kind::MethodCall {
                receiver,
                method,
                args,
                ..
            } = tree.kind(parent)
            && *receiver == node
        {
            let method = library::router_method(tree.text(*method));
            if let Some(RouterMethod::Layer(Around::All | Around::Sometimes)) = method {
                layers.extend(args.first().copied());
            }
            node = parent;
        }
        let parent = tree.node(node).parent.map(|parent| tree.kind(parent));
        let is_kept = match parent {
            Some(Kind::Block { value, .. }) => *value != Some(node),
            Some(Kind::Assign { value, target, .. }) => {
                let target = file.names.variable(*target);
                let mut all = target
                    .into_iter()
                    .flat_map(|one| file.names.each_version(one));
                *value == node && all.any(|one| one == variable)
            }
            _ => false,
        };
        if is_kept {
            layers.into_iter().for_each(&mut add);
        }
    }
    found
}
