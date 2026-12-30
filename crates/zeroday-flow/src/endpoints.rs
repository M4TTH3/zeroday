//! Finds every endpoint of a web server: the code that answers, its address and method, and
//! what is around it.

use std::collections::HashSet;
use std::rc::Rc;

use zeroday_ast::{FileId, Kind, NodeId, Place, Project, Tree};

use crate::addresses::{self, UNKNOWN, add_addresses, join};
use crate::chains::{Layer, List};
use crate::handlers::{self, HttpMethod, Made, Mark, marks};
use crate::library::{self, RouterMethod, RouterPart};
use crate::outside::{self, Way};
use crate::routers::{Goal, Walk};
use crate::values::{last_value, value_of};

/// Something that answers the requests with one method at one address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    /// Where it is given to the router, such as `load` in `get(load)`. It is the function
    /// itself if we do not know who does that.
    pub at: Place,
    /// The functions and closures that can answer. Empty if we do not know.
    pub code: Vec<Place>,
    /// The method.
    pub method: HttpMethod,
    /// The whole address, with `{?}` for each part that we do not know.
    pub path: String,
    /// What is around it for sure, from the inside to the outside.
    pub layers: Vec<Place>,
    /// What is only sometimes around it, or what we do not know enough about.
    pub possible_layers: Vec<Place>,
    /// Where its server starts, or the last place that we know of.
    pub server: Place,
    /// Whether `server` is where the server starts.
    pub is_served: bool,
}

/// Something that is given to a router, without what is around the router.
struct Start {
    /// See [`Endpoint::at`].
    at: Place,
    /// The number of the code whose value has it. `None` if nobody uses it.
    spot: Option<u32>,
    code: Vec<Place>,
    methods: Vec<HttpMethod>,
    /// The addresses that it has by itself.
    addresses: Vec<String>,
    layers: List,
    /// Whether it is really about a server. Otherwise it could be `cache.get(load)`.
    is_sure: bool,
}

/// Something with a name that fits, which can also be a router with endpoints that we know.
struct Unclear {
    /// The router, such as `docs()` in `nest("/docs", docs())`.
    given: Place,
    start: Start,
}

/// Finds the starts.
struct Finder<'a> {
    project: &'a Project,
    made: Made<'a>,
    walk: Walk<'a>,
    starts: Vec<Start>,
    unclear: Vec<Unclear>,
    /// The functions with an attribute such as `#[get("/a")]` that a router gets.
    given: HashSet<Place>,
}

/// Finds all endpoints of a project, sorted by their place.
pub fn find_endpoints(project: &Project) -> Vec<Endpoint> {
    let mut finder = Finder {
        project,
        made: Made::of(project),
        walk: Walk::new(project),
        starts: Vec::new(),
        unclear: Vec::new(),
        given: HashSet::new(),
    };
    for (id, file) in project.files() {
        for node in file.tree.nodes() {
            finder.look_at(id, node);
        }
    }
    finder.add_unused();
    finder.walk.run();
    for Unclear { given, start } in std::mem::take(&mut finder.unclear) {
        if !finder.walk.was_at(given) && !finder.is_empty_router(given) {
            finder.starts.push(start);
        }
    }
    finder.finish()
}

impl Finder<'_> {
    fn look_at(&mut self, id: FileId, node: NodeId) {
        let file = self.project.file(id);
        let at = Place { file: id, node };
        match file.tree.kind(node) {
            Kind::Call { args, .. } => self.add_call(at, None, args),
            Kind::MethodCall { receiver, args, .. } => self.add_call(at, Some(*receiver), args),
            Kind::Macro { path, args } => {
                let name = file.tree.kind(*path).name();
                let name = name.map_or("", |name| file.tree.text(name));
                if library::lists_routes(name) {
                    self.add_marked(id, args, true);
                }
            }
            _ => {}
        }
    }

    /// Adds what a call gives to a router.
    fn add_call(&mut self, call: Place, receiver: Option<NodeId>, args: &[NodeId]) {
        let file = self.project.file(call.file);
        let tree = &file.tree;
        let path = tree.name_node(call.node);
        let name = tree.kind(path).name().map_or("", |name| tree.text(name));
        let method = library::router_method(name);
        let is_verb = library::is_router(name) || library::can_get_a_handler(name);
        let is_warp = matches!(name, "and_then" | "map" | "then");
        let Some(&last) = args
            .last()
            .filter(|_| method.is_some() || is_verb || is_warp)
        else {
            return;
        };
        let place = |node: NodeId| Place { node, ..call };
        let found = handlers::in_call(self.project, &self.made, call.file, call.node);
        if found.is_empty() && is_warp {
            return;
        }
        let chain = match receiver {
            Some(node) => {
                let lists = &mut self.walk.lists;
                self.walk.chains.read(self.project, lists, place(node))
            }
            None => Rc::default(),
        };
        // `warp::any().map(move || db.clone())` gives something to the code that answers.
        if is_warp
            && (self.is_changed_later(call)
                || chain.addresses.is_empty()
                    && chain.methods.is_empty()
                    && self.has_no_input(last, call))
        {
            return;
        }
        let names = file.names.globals(path);
        let part = names.iter().map(|name| library::router_part(name));
        let is_of_methods =
            receiver.is_none() && part.into_iter().any(|p| p == RouterPart::Methods);
        let is_sure =
            is_of_methods || !matches!(chain.part, RouterPart::Other | RouterPart::Layers);
        let mut start = Start {
            at: call,
            spot: None,
            code: Vec::new(),
            methods: methods_of(tree, name, args, &chain.methods, is_sure),
            addresses: chain.addresses.clone(),
            layers: chain.layers,
            is_sure,
        };
        let is_rest = method == Some(RouterMethod::Rest);
        let has_address = matches!(method, Some(RouterMethod::Route | RouterMethod::Nest));
        // `router.at(path)` of `matchit` looks for a route.
        if has_address && args.len() < 2 && chain.part != RouterPart::Router {
            return;
        }
        let own = match method {
            Some(RouterMethod::Route) if args.len() > 1 => {
                addresses::read(self.project, place(args[0]))
            }
            Some(RouterMethod::Nest) if args.len() > 1 => {
                let mut all = addresses::read(self.project, place(args[0]));
                for address in &mut all {
                    address.truncate(address.trim_end_matches('/').len());
                    address.push_str("/*");
                }
                all
            }
            Some(RouterMethod::Rest) if chain.part != RouterPart::Methods => vec!["/*".to_owned()],
            _ => Vec::new(),
        };
        add_addresses(&mut start.addresses, &own);
        for handler in &found {
            self.add_handler(&start, call, handler, is_rest);
        }
        if !found.is_empty() || !self.can_answer(place(last)) {
            return;
        }
        match method {
            Some(RouterMethod::Adds) if library::is_router(name) => {
                if is_sure {
                    start.at = place(last);
                    start.spot = Some(self.walk.start(call, false));
                    self.starts.push(start);
                }
            }
            Some(RouterMethod::Layer(_) | RouterMethod::Keeps | RouterMethod::Beside) | None => {}
            _ => self.add_routers(start, call, args, is_rest),
        }
    }

    fn add_handler(
        &mut self,
        start: &Start,
        call: Place,
        handler: &handlers::Handler,
        is_rest: bool,
    ) {
        let mut layers = start.layers;
        for &at in handler.layers.iter().rev() {
            layers = self.walk.lists.add(Layer { at, is_sure: true }, layers);
        }
        let spot = Some(self.walk.start(call, is_rest));
        self.starts.push(Start {
            at: Place {
                node: handler.at,
                ..call
            },
            spot,
            code: handler.code.clone(),
            methods: start.methods.clone(),
            addresses: start.addresses.clone(),
            layers,
            is_sure: start.is_sure || handler.warp.is_some() || self.is_own_verb(call, handler),
        });
    }

    /// Whether a project calls its own `get(load)`, which can give `load` to the `get` of axum.
    fn is_own_verb(&self, call: Place, handler: &handlers::Handler) -> bool {
        let tree = &self.project.file(call.file).tree;
        let name = tree.kind(tree.name_node(call.node)).name();
        let name = name.map_or("", |name| tree.text(name));
        let is_function = |at: &Place| {
            let kind = self.project.file(at.file).tree.kind(at.node);
            matches!(kind, Kind::Function { .. })
        };
        matches!(tree.kind(call.node), Kind::Call { .. })
            && matches!(name, "delete" | "get" | "patch" | "post" | "put")
            && handler.code.iter().all(is_function)
    }

    /// Adds what `merge(x)`, `service(x)` and the like get. If it is no function with an
    /// attribute, it can be a router of a library, or one with routes that we find.
    fn add_routers(&mut self, start: Start, call: Place, args: &[NodeId], is_rest: bool) {
        let tree = &self.project.file(call.file).tree;
        let has_address = !start.addresses.is_empty();
        for &arg in args.iter().skip(usize::from(has_address && args.len() > 1)) {
            let items = match tree.kind(arg) {
                Kind::List { items } => &items[..],
                _ => std::slice::from_ref(&arg),
            };
            for &item in items {
                if self.add_marked(call.file, &[item], false) {
                    continue;
                }
                let given = Place { node: item, ..call };
                if !start.is_sure || !self.can_answer(given) {
                    continue;
                }
                let spot = Some(self.walk.start(call, is_rest));
                let mut own = start.addresses.clone();
                add_addresses(&mut own, &self.address_of(given));
                self.unclear.push(Unclear {
                    given,
                    start: Start {
                        at: given,
                        spot,
                        code: Vec::new(),
                        methods: vec![HttpMethod::Unknown],
                        addresses: own,
                        ..start
                    },
                });
            }
        }
    }

    /// The address that something from a library has itself, such as `Files::new("/a", folder)`.
    fn address_of(&self, at: Place) -> Vec<String> {
        let file = self.project.file(at.file);
        let mut node = at.node;
        while let Kind::MethodCall { receiver, .. } = *file.tree.kind(node) {
            node = receiver;
        }
        let Kind::Call { callee, args } = file.tree.kind(node) else {
            return Vec::new();
        };
        let names = file.names.globals(*callee).iter();
        let is_open = names
            .filter_map(|name| library::has_an_address(name))
            .next();
        let (Some(is_open), Some(&node)) = (is_open, args.first()) else {
            return Vec::new();
        };
        let mut all = addresses::read(self.project, Place { node, ..at });
        for address in all.iter_mut().filter(|_| is_open) {
            address.truncate(address.trim_end_matches('/').len());
            address.push_str("/*");
        }
        all
    }

    /// Adds functions with an attribute such as `#[get("/a")]`. With `is_list`, the others
    /// are added too, because a macro such as `routes![a, b]` has nothing else.
    fn add_marked(&mut self, file: FileId, args: &[NodeId], is_list: bool) -> bool {
        let mut has_some = false;
        for &node in args {
            let at = Place { file, node };
            let is_path = matches!(self.project.file(file).tree.kind(node), Kind::Path { .. });
            let code = match handlers::read(self.project, &self.made, at) {
                Some(handler) if is_path => handler.code,
                _ => continue,
            };
            let mut has_mark = false;
            for &function in &code {
                let marks = marks(self.project.file(function.file), function.node);
                for mark in marks {
                    if mark.only_describes && !is_list {
                        continue;
                    }
                    has_mark = true;
                    self.given.insert(function);
                    let spot = Some(self.walk.start(at, false));
                    let start = self.marked(function, at, spot, &mark);
                    self.starts.push(start);
                }
            }
            if !has_mark && is_list {
                let spot = Some(self.walk.start(at, false));
                self.starts.push(Start {
                    at,
                    spot,
                    code,
                    methods: vec![HttpMethod::Unknown],
                    addresses: Vec::new(),
                    layers: 0,
                    is_sure: true,
                });
            }
            has_some |= has_mark;
        }
        has_some
    }

    fn marked(&mut self, function: Place, at: Place, spot: Option<u32>, mark: &Mark) -> Start {
        let place = |node: NodeId| Place { node, ..function };
        let mut layers = 0;
        for &layer in mark.layers.iter().rev() {
            let layer = Layer {
                at: place(layer),
                is_sure: true,
            };
            layers = self.walk.lists.add(layer, layers);
        }
        let mut found = match mark.address {
            Some(node) => addresses::read(self.project, place(node)),
            None => Vec::new(),
        };
        for address in &mut found {
            // Rocket has the names of the query in it, as in `/users?<page>`.
            if let Some(end) = address.find("?<") {
                address.truncate(end);
            }
            // An own macro can have code in it, as in `path = "ROUTES.users"`.
            let is_code = address.starts_with(char::is_uppercase) && address.contains('.');
            if is_code || address.contains(['(', ']']) || address.contains("::") {
                *address = UNKNOWN.to_owned();
            }
        }
        Start {
            at,
            spot,
            code: vec![function],
            methods: mark.methods.clone(),
            addresses: found,
            layers,
            is_sure: true,
        }
    }

    /// Adds the functions with an attribute that we did not see in any router.
    fn add_unused(&mut self) {
        for (id, file) in self.project.files() {
            for node in file.tree.nodes() {
                let Kind::Function { body: Some(_), .. } = file.tree.kind(node) else {
                    continue;
                };
                let at = Place { file: id, node };
                if self.given.contains(&at) {
                    continue;
                }
                for mark in marks(file, node).iter().filter(|mark| !mark.only_describes) {
                    let start = self.marked(at, at, None, mark);
                    self.starts.push(start);
                }
            }
        }
    }

    /// Whether some code can be a handler or a router, and not a text, a filter such as
    /// `MethodFilter::GET`, or a list.
    fn can_answer(&self, at: Place) -> bool {
        let tree = &self.project.file(at.file).tree;
        !matches!(tree.kind(at.node), Kind::Literal(_) | Kind::Macro { .. })
    }

    fn has_no_input(&self, node: NodeId, call: Place) -> bool {
        let tree = &self.project.file(call.file).tree;
        matches!(tree.kind(node), Kind::Closure { params, .. } if params.is_empty())
    }

    /// In `warp::path("a").map(read).and_then(save)`, only the last one answers.
    fn is_changed_later(&self, call: Place) -> bool {
        let tree = &self.project.file(call.file).tree;
        let mut node = call.node;
        while let Some(parent) = tree.node(node).parent
            && let Kind::MethodCall {
                receiver, method, ..
            } = tree.kind(parent)
            && *receiver == node
        {
            match tree.text(*method) {
                "and_then" | "map" | "then" => return true,
                "or" => return false,
                _ => node = parent,
            }
        }
        false
    }

    /// Whether some code is a router that has nothing in it, such as `Router::new()`.
    fn is_empty_router(&mut self, at: Place) -> bool {
        let lists = &mut self.walk.lists;
        let chain = self.walk.chains.read(self.project, lists, at);
        chain.part != RouterPart::Other
    }

    /// Puts what is around each start around it.
    fn finish(mut self) -> Vec<Endpoint> {
        let arrows = self.walk.run().to_vec();
        let ways = outside::ways(&arrows, &mut self.walk.lists);
        let mut found = Vec::new();
        for start in &std::mem::take(&mut self.starts) {
            let nowhere = [Way {
                address: None,
                drops_slash: false,
                layers: 0,
                end: Goal::Lost(start.at),
            }];
            let ways = start.spot.map_or(&nowhere[..], |spot| &ways[spot as usize]);
            let ways = if ways.is_empty() { &nowhere } else { ways };
            for (number, way) in ways.iter().enumerate() {
                if !self.is_known_already(way, number, ways) {
                    self.add_way(start, way, &mut found);
                }
            }
        }
        found.sort_by(|a: &Endpoint, b| {
            (a.at, &a.path, a.method, a.server).cmp(&(b.at, &b.path, b.method, b.server))
        });
        found.dedup();
        found
    }

    /// Whether we lost a router that is used in another place too, and that says nothing new.
    /// An example is a function that only tests use, or `keep(app.clone())` before the server
    /// starts.
    fn is_known_already(&self, way: &Way, number: usize, ways: &[Way]) -> bool {
        let sure = |way: &Way| -> HashSet<Place> {
            let layers = self.walk.lists.read(way.layers).into_iter();
            layers
                .filter(|layer| layer.is_sure)
                .map(|layer| layer.at)
                .collect()
        };
        if matches!(way.end, Goal::Tests(_)) {
            return ways
                .iter()
                .any(|other| !matches!(other.end, Goal::Tests(_)));
        }
        matches!(way.end, Goal::Lost(_))
            && ways.iter().enumerate().any(|(other_number, other)| {
                let is_better = match other.end {
                    Goal::Server(_) => true,
                    _ => other_number < number && other.layers == way.layers,
                };
                is_better && other.address == way.address && sure(other).is_subset(&sure(way))
            })
    }

    fn add_way(&mut self, start: &Start, way: &Way, found: &mut Vec<Endpoint>) {
        let (server, is_served) = match way.end {
            Goal::Server(place) => (place, true),
            Goal::Lost(place) | Goal::Tests(place) => (place, false),
            Goal::Spot(_) => (start.at, false),
        };
        // `builder.fallback(load)` can be about anything.
        let has_own = start.addresses.iter().any(|address| address != "/*");
        let has_address = way.address.is_some() || has_own;
        if !start.is_sure && !has_address && !is_served {
            return;
        }
        let list = self.walk.lists.join(start.layers, way.layers);
        let (sure, possible): (Vec<Layer>, Vec<Layer>) = self
            .walk
            .lists
            .read(list)
            .into_iter()
            .partition(|layer| layer.is_sure);
        let places = |layers: Vec<Layer>| -> Vec<Place> {
            layers.into_iter().map(|layer| layer.at).collect()
        };
        let (layers, possible_layers) = (places(sure), places(possible));
        let own: Vec<Option<&str>> = match &start.addresses[..] {
            [] => vec![None],
            all => all.iter().map(|address| Some(&**address)).collect(),
        };
        for own in own {
            let path = join(way.address.as_deref(), own, way.drops_slash);
            let mut path = path.unwrap_or_else(|| UNKNOWN.to_owned());
            if !path.starts_with('/') && !path.starts_with(UNKNOWN) {
                path.insert(0, '/');
            }
            for &method in &start.methods {
                found.push(Endpoint {
                    at: start.at,
                    code: start.code.clone(),
                    method,
                    path: path.clone(),
                    layers: layers.clone(),
                    possible_layers: possible_layers.clone(),
                    server,
                    is_served,
                });
            }
        }
    }
}

/// The methods that a function such as `post` or `on` is for. `before` are those that the
/// code before it says, as in `web::post().to(save)`.
fn methods_of(
    tree: &Tree,
    name: &str,
    args: &[NodeId],
    before: &[HttpMethod],
    is_sure: bool,
) -> Vec<HttpMethod> {
    let short = name.strip_prefix("typed_").unwrap_or(name);
    let short = short.strip_suffix("_with").unwrap_or(short);
    let short = short.strip_suffix("_service").unwrap_or(short);
    if let Some(method) = HttpMethod::named(short) {
        return vec![method];
    }
    match (short, args) {
        ("on", &[filter, _, ..]) => HttpMethod::all_in(tree, filter),
        _ if !before.is_empty() => before.to_vec(),
        ("to", _) if !is_sure => vec![HttpMethod::Unknown],
        _ => vec![HttpMethod::Any],
    }
}

/// Whether a layer surely contains something with this name, such as `require_login` in
/// `from_fn(require_login)`. Also looks into variables and the project's own functions.
pub fn is_behind(project: &Project, layer: Place, wanted: &str) -> bool {
    /// How much code to look at.
    const MAX: usize = 200;

    let mut todo = vec![layer];
    for _ in 0..MAX {
        let Some(at) = todo.pop() else {
            return false;
        };
        let file = project.file(at.file);
        let tree = &file.tree;
        let place = |node: NodeId| Place { node, ..at };
        match tree.kind(at.node) {
            Kind::Path { .. } => {
                if is_or_makes(project, at, wanted) {
                    return true;
                }
                todo.extend(value_of(file, at.node).map(place));
            }
            Kind::Call { callee, args } => {
                if is_or_makes(project, at, wanted) || types_are(project, place(*callee), wanted) {
                    return true;
                }
                match project.calls().sure_targets(project, at)[..] {
                    [] if !is_only_sometimes(tree, at.node) => {
                        todo.extend(args.iter().map(|&node| place(node)));
                    }
                    [function] => {
                        let value = last_value(project, function);
                        todo.extend(value.map(|node| Place { node, ..function }));
                    }
                    _ => {}
                }
            }
            Kind::MethodCall { receiver, args, .. } => {
                if project.is_surely_named(at, wanted) {
                    return true;
                }
                if !is_only_sometimes(tree, at.node) {
                    todo.push(place(*receiver));
                    todo.extend(args.iter().map(|&node| place(node)));
                }
            }
            Kind::New { .. } if is_or_makes(project, at, wanted) => return true,
            Kind::List { items } => todo.extend(items.iter().map(|&node| place(node))),
            Kind::Borrow { value, .. }
            | Kind::Await { value }
            | Kind::OrReturn { value }
            | Kind::Block {
                value: Some(value), ..
            } => todo.push(place(*value)),
            // `from_fn(|request, next| require_login(request, next))`
            Kind::Closure { body, .. } | Kind::Async { body } => todo.push(place(*body)),
            // `#[get("/a", wrap = "Auth")]`
            Kind::Named { value, .. } => {
                let text = tree.text(tree.node(*value).span).trim_matches('"');
                let last = |name: &str| name.rsplit("::").next().map(str::to_owned);
                if last(text) == last(wanted) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Whether a name is the wanted one, or belongs to it, as `Auth::new` does to `Auth`.
fn is_or_makes(project: &Project, at: Place, wanted: &str) -> bool {
    if project.is_surely_named(at, wanted) {
        return true;
    }
    let owners = project.full_names(at);
    let mut owners = owners.iter().filter_map(|name| name.rsplit_once("::"));
    owners.any(|(owner, _)| project.is_surely(owner, wanted))
}

/// Whether `from_extractor::<RequireLogin>()` has the wanted type.
fn types_are(project: &Project, path: Place, wanted: &str) -> bool {
    match project.file(path.file).tree.kind(path.node) {
        Kind::Path { types, .. } => types
            .iter()
            .any(|&node| project.is_surely_named(Place { node, ..path }, wanted)),
        _ => false,
    }
}

/// Whether a call such as `option_layer(auth)` only uses what it gets under some condition.
fn is_only_sometimes(tree: &Tree, call: NodeId) -> bool {
    let path = tree.name_node(call);
    let text = tree.text(tree.node(path).span);
    let name = tree.kind(path).name().map_or("", |name| tree.text(name));
    text.contains("Condition")
        || matches!(
            name,
            "and_then"
                | "either"
                | "filter"
                | "map"
                | "option_layer"
                | "or"
                | "or_else"
                | "then"
                | "then_some"
        )
}
