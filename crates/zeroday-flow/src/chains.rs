//! Reads what is already in a router when something is added to it.
//!
//! In `web::scope("/a").wrap(auth).service(load)` that is the address `/a` and the layer
//! `auth`. In actix, rocket and salvo a layer is around the whole router, no matter if it comes
//! before or after a route. In axum, `layer` is only around what comes before it, so `routers`
//! finds those.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use zeroday_ast::{File, Kind, Literal, NodeId, Place, Project, Tree, VariableId};

use crate::addresses::{self, UNKNOWN, add_addresses};
use crate::handlers::HttpMethod;
use crate::library::{self, Around, RouterMethod, RouterPart};
use crate::values::{last_value, value_of};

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
        let layers = merged.into_iter().rev();
        layers.fold(0, |others, layer| self.add(layer, others))
    }
}

/// What some code that makes a router already has.
#[derive(Clone, Default)]
pub struct Chain {
    /// Its address, if it has one. There can be several, as in `resource(["/a", "/b"])`.
    pub addresses: Vec<String>,
    /// The layers that are around everything in it.
    pub layers: List,
    /// The methods that it answers, if it says so.
    pub methods: Vec<HttpMethod>,
    /// What it is.
    pub part: RouterPart,
}

/// Reads chains, each only once.
#[derive(Default)]
pub struct Chains {
    known: HashMap<Place, Rc<Chain>>,
    /// The layers that a variable gets in a line of their own, as in `config.app_data(x);`.
    variables: HashMap<Place, List>,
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
            let needed = needed(project, at);
            if is_ready || needed.is_empty() {
                let chain = self.put_together(project, lists, at, &needed);
                self.known.insert(at, chain);
            } else if started.insert(at) {
                todo.push((at, true));
                todo.extend(needed.into_iter().map(|at| (at, false)));
            }
        }
        self.known.get(&at).cloned().unwrap_or_default()
    }

    fn put_together(
        &mut self,
        project: &Project,
        lists: &mut Lists,
        at: Place,
        needed: &[Place],
    ) -> Rc<Chain> {
        let file = project.file(at.file);
        let tree = &file.tree;
        // One that needs itself is not there yet.
        let get = |place: &Place| self.known.get(place).cloned().unwrap_or_default();
        let mut inner = needed.iter().map(get);
        let first = inner.next().unwrap_or_default();
        match tree.kind(at.node) {
            Kind::MethodCall { method, args, .. } => {
                let more = inner.next();
                let name = tree.text(*method);
                let args = args.iter().map(|&node| Place { node, ..at }).collect();
                Rc::new(add_method(project, lists, &first, name, args, more))
            }
            Kind::Call { .. } | Kind::Macro { .. } if needed.is_empty() => {
                Rc::new(start(project, lists, at))
            }
            Kind::Path { .. } => {
                let Some(variable) = file.names.variable(at.node) else {
                    return first;
                };
                let first = match needed {
                    [] => Rc::new(Chain {
                        part: part_of_input(file, variable),
                        ..Chain::default()
                    }),
                    _ => first,
                };
                let created = Place {
                    node: file.names.created_at(variable),
                    ..at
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
                Rc::new(Chain {
                    layers: lists.join(first.layers, layers),
                    ..(*first).clone()
                })
            }
            _ => first,
        }
    }
}

/// The code that has to be read before some other code.
fn needed(project: &Project, at: Place) -> Vec<Place> {
    let file = project.file(at.file);
    let here = |node: NodeId| vec![Place { node, ..at }];
    match *file.tree.kind(at.node) {
        Kind::MethodCall {
            receiver,
            method,
            ref args,
            ..
        } => {
            let mut all = here(receiver);
            if file.tree.text(method) == "and" {
                all.extend(args.iter().map(|&node| Place { node, ..at }));
            }
            all
        }
        Kind::Borrow { value, .. }
        | Kind::OrReturn { value }
        | Kind::Await { value }
        | Kind::Block {
            value: Some(value), ..
        } => here(value),
        Kind::Path { .. } => match value_of(file, at.node).or_else(|| first_value(file, at.node)) {
            Some(value) => here(value),
            None => Vec::new(),
        },
        Kind::Call { .. } => match project.calls().sure_targets(project, at)[..] {
            [function] => {
                let value = last_value(project, function);
                let value = value.map(|node| Place { node, ..function });
                value.into_iter().collect()
            }
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// What a variable got with `let`, also if it gets something else later.
fn first_value(file: &File, path: NodeId) -> Option<NodeId> {
    let created = file.names.created_at(file.names.variable(path)?);
    match *file.tree.kind(file.tree.node(created).parent?) {
        Kind::Let { pattern, value, .. } if pattern == created => value,
        _ => None,
    }
}

/// Reads a method such as `wrap(auth)`. `more` is what the first argument of `and` has.
fn add_method(
    project: &Project,
    lists: &mut Lists,
    chain: &Chain,
    name: &str,
    args: Vec<Place>,
    more: Option<Rc<Chain>>,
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
    match (name, &args[..]) {
        (_, [layer, ..]) if is_around => {
            let layer = Layer {
                at: *layer,
                is_sure: around != Some(Around::Sometimes),
            };
            chain.layers = lists.add(layer, chain.layers);
        }
        // `web::route().method(Method::GET)`
        ("method", &[at]) => {
            chain.methods = HttpMethod::all_in(&project.file(at.file).tree, at.node);
        }
        // From salvo.
        ("path", &[at]) if chain.part == RouterPart::Router => {
            add_addresses(&mut chain.addresses, &addresses::read(project, at));
        }
        ("and", &[at]) => {
            let more = more.unwrap_or_default();
            add_addresses(&mut chain.addresses, &more.addresses);
            chain.methods.extend(&more.methods);
            chain.layers = lists.join(more.layers, chain.layers);
            // `and(warp::body::json())` keeps nobody out, but `and(with_login())` can.
            let file = project.file(at.file);
            let is_warp = |name: &String| name.starts_with("warp::");
            let names = file.names.globals(file.tree.name_node(at.node));
            if !names.iter().any(is_warp) && more.addresses.is_empty() {
                let layer = Layer { at, is_sure: true };
                chain.layers = lists.add(layer, chain.layers);
            }
        }
        _ => {}
    }
    chain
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
    let mut chain = Chain {
        part: part.unwrap_or_default(),
        ..Chain::default()
    };
    let name = tree.kind(path).name().map_or("", |name| tree.text(name));
    let place = |node: NodeId| Place { node, ..at };
    match (chain.part, name, args) {
        (RouterPart::Filter, "path", _) if matches!(tree.kind(at.node), Kind::Macro { .. }) => {
            chain.addresses = vec![warp_path(tree, args)];
        }
        (RouterPart::Filter, "path", &[address]) => {
            chain.addresses = addresses::read(project, place(address));
            for address in &mut chain.addresses {
                address.insert(0, '/');
            }
        }
        (RouterPart::Filter, "param", _) => chain.addresses = vec!["/{}".to_owned()],
        (RouterPart::Filter, "tail", _) => chain.addresses = vec!["/*".to_owned()],
        (RouterPart::Filter | RouterPart::Methods, _, []) => {
            chain.methods = HttpMethod::named(name).into_iter().collect();
        }
        (RouterPart::Router, "resource" | "scope" | "with_path", &[address, ..]) => {
            chain.addresses = addresses::read(project, place(address));
        }
        (RouterPart::Router, "with_hoop", &[layer, ..]) => {
            let layer = Layer {
                at: place(layer),
                is_sure: true,
            };
            chain.layers = lists.add(layer, chain.layers);
        }
        _ => {}
    }
    chain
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
fn part_of_input(file: &File, variable: VariableId) -> RouterPart {
    let created = file.names.created_at(variable);
    let parent = file.tree.node(created).parent;
    let Some(&Kind::Param { ty: Some(ty), .. }) = parent.map(|parent| file.tree.kind(parent))
    else {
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
    let created = file.names.created_at(variable);
    // Whoever calls this function can already have something around the router.
    if let Some(&Kind::Param {
        ty: Some(ty),
        mutable: false,
        ..
    }) = tree.node(created).parent.map(|parent| tree.kind(parent))
        && file
            .names
            .globals(ty)
            .iter()
            .any(|ty| library::has_no_order(ty))
    {
        add(created);
    }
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
                *value == node && file.names.variable(*target) == Some(variable)
            }
            _ => false,
        };
        if is_kept {
            layers.into_iter().for_each(&mut add);
        }
    }
    found
}
