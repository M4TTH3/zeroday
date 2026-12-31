//! Finds every endpoint of a web server: the code that answers, its address and method, and
//! what is around it.

use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use zeroday_ast::{FileId, Kind, NodeId, Place, Project, Tree};

use crate::addresses::{self, UNKNOWN, join};
use crate::chains::{Branch, Layer, List};
use crate::handlers::{self, HttpMethod, Mark, marks};
use crate::library::{self, RouterMethod, RouterPart};
use crate::outside::{self, Way};
use crate::own_routes::{added_method, input_of, keeps, own_verbs};
use crate::routers::{Arrow, Goal, RouterWalk, argument};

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
#[derive(Clone)]
struct Start {
    /// See [`Endpoint::at`].
    at: Place,
    /// The number of the code whose value has it. `None` if nobody uses it.
    spot: Option<u32>,
    code: Vec<Place>,
    methods: Vec<HttpMethod>,
    /// The address that it has by itself.
    address: Option<String>,
    layers: List,
    /// The input of a function that its router comes from, see [`Branch::input`].
    input: Option<Place>,
    /// Whether it is really about a server. Otherwise it could be `cache.get(load)`.
    is_sure: bool,
    /// Whether it can also be something for the code that answers, as `warp::any().map(|| db)`.
    can_be_data: bool,
    /// The call, if it goes to a function of the project that is named like a verb. What it does is
    /// in its body.
    own_call: Option<Place>,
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
    walk: RouterWalk<'a>,
    starts: Vec<Start>,
    unclear: Vec<Unclear>,
    /// The functions with an attribute such as `#[get("/a")]` that a router gets.
    given: HashSet<Place>,
    /// The calls of own methods that are named like a verb, such as `app.get("/a", load)`, by the
    /// method. What they do is in its body.
    own_calls: BTreeMap<Place, Vec<Place>>,
}

/// Finds all endpoints of a project, sorted by their place.
pub fn find_endpoints(project: &Project) -> Vec<Endpoint> {
    let mut finder = Finder {
        project,
        walk: RouterWalk::new(project),
        starts: Vec::new(),
        unclear: Vec::new(),
        given: HashSet::new(),
        own_calls: BTreeMap::new(),
    };
    for (id, file) in project.files() {
        for node in file.tree.nodes() {
            finder.look_at(id, node);
        }
    }
    finder.add_own_routes();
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
            Kind::Call { args, .. } => {
                self.add_files(at);
                self.add_call(at, None, args);
            }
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

    /// Adds `warp::fs::dir("public")`, which is an endpoint without a function.
    fn add_files(&mut self, call: Place) {
        let file = self.project.file(call.file);
        let names = file.names.globals(file.tree.name_node(call.node)).iter();
        let Some(address) = names.filter_map(|name| library::gives_files(name)).next() else {
            return;
        };
        let spot = Some(self.walk.start(call, false, None));
        self.starts.push(Start {
            at: call,
            spot,
            code: Vec::new(),
            methods: vec![HttpMethod::Get],
            address: address.map(str::to_owned),
            layers: 0,
            input: None,
            is_sure: true,
            can_be_data: false,
            own_call: None,
        });
    }

    /// Adds what a call gives to a router.
    fn add_call(&mut self, call: Place, receiver: Option<NodeId>, args: &[NodeId]) {
        let file = self.project.file(call.file);
        let tree = &file.tree;
        let path = tree.name_node(call.node);
        let name = tree.kind(path).name().map_or("", |name| tree.text(name));
        let names = file.names.globals(path);
        let part = |name: &String| library::router_part(name);
        // The project makes a `get` and a `post` with a macro.
        let is_made = name.starts_with('$') && names.iter().any(|n| part(n) == RouterPart::Methods);
        let method = match is_made {
            true => Some(RouterMethod::Adds),
            false => library::router_method(name),
        };
        let is_verb = library::is_router(name) || library::can_get_a_handler(name);
        let is_warp = library::maps_a_filter(name);
        let Some(&last) = args
            .last()
            .filter(|_| method.is_some() || is_verb || is_warp)
        else {
            return;
        };
        if is_verb && self.keep_own_call(call, receiver) {
            return;
        }
        let place = |node: NodeId| Place { node, ..call };
        let found = handlers::in_call(self.project, call.file, call.node);
        let takes_routers = method.is_some_and(|method| {
            !matches!(
                method,
                RouterMethod::Layer(_) | RouterMethod::Keeps | RouterMethod::Beside
            )
        });
        if found.is_empty() && (!takes_routers || !self.can_answer(place(last)))
            || is_warp && self.is_changed_later(call)
        {
            return;
        }
        let chain = match receiver {
            Some(node) => {
                let lists = &mut self.walk.lists;
                self.walk.chains.read(self.project, lists, place(node))
            }
            None => Rc::default(),
        };
        let has_nothing = |branch: &Branch| branch.address.is_none() && branch.methods.is_empty();
        let can_be_data =
            is_warp && chain.branches.iter().all(has_nothing) && self.has_no_input(last, call);
        let is_of_methods =
            receiver.is_none() && names.iter().any(|name| part(name) == RouterPart::Methods);
        let is_sure = !can_be_data
            && (is_of_methods || !matches!(chain.part, RouterPart::Other | RouterPart::Layers));
        let has_address = matches!(method, Some(RouterMethod::Route | RouterMethod::Nest));
        // `router.at(path)` of `matchit` looks for a route.
        if has_address && args.len() < 2 && chain.part != RouterPart::Router {
            return;
        }
        // An own method with this name can put something around it.
        let around = match own_verbs(self.project, call).is_empty() {
            true => 0,
            false => self.walk.lists.add(unread(call), 0),
        };
        let own = self.own_addresses(name, args, call, chain.part);
        let mut starts = Vec::new();
        for branch in &chain.branches {
            for address in &own {
                let inner = Branch {
                    address: address.clone(),
                    ..Branch::default()
                };
                let both = branch.with(&inner, &mut self.walk.lists);
                starts.push(Start {
                    at: call,
                    spot: None,
                    code: Vec::new(),
                    methods: methods_of(tree, name, args, &branch.methods, is_sure),
                    address: both.address,
                    layers: self.walk.lists.join(around, both.layers),
                    input: branch.input,
                    is_sure,
                    can_be_data,
                    own_call: None,
                });
            }
        }
        let is_rest = method == Some(RouterMethod::Rest);
        for start in &starts {
            for handler in &found {
                self.add_handler(start, call, handler, is_rest);
            }
        }
        if !found.is_empty() {
            return;
        }
        match method {
            Some(RouterMethod::Adds) if library::is_router(name) || is_made => {
                self.add_unknown_code(starts, call, place(last));
            }
            _ => self.add_routers(&starts, call, args, method),
        }
    }

    /// Adds what a verb such as `get` gets, if we do not know the function behind it.
    fn add_unknown_code(&mut self, starts: Vec<Start>, call: Place, at: Place) {
        if self.is_constant(at) {
            return;
        }
        // `get(run.layer(auth))`
        let handler = handlers::read(self.project, at);
        for start in starts.into_iter().filter(|start| start.is_sure) {
            let layers = match &handler {
                Some(handler) => self.with_layers(handler, start.layers),
                None => start.layers,
            };
            let spot = Some(self.walk.start(call, false, start.input));
            self.starts.push(Start {
                at,
                spot,
                layers,
                own_call: self.own_verb(call),
                ..start
            });
        }
    }

    /// Keeps the call of an own method until [`Finder::add_own_routes`] reads that method. `false`
    /// if this is no such call.
    fn keep_own_call(&mut self, call: Place, receiver: Option<NodeId>) -> bool {
        let functions = self.own_methods(call, receiver);
        for &function in &functions {
            self.own_calls.entry(function).or_default().push(call);
        }
        !functions.is_empty()
    }

    /// The methods of the project that a call goes to. An own type with a router in it can have a
    /// `get(id)` that sends a request.
    fn own_methods(&mut self, call: Place, receiver: Option<NodeId>) -> Vec<Place> {
        let mut targets = self.project.calls().named_targets(self.project, call);
        // A `client.post("/a", done)` of a library has nothing to do with it.
        if targets.is_empty()
            && let Some(node) = receiver
            && let Some(added) = added_method(self.project, call)
        {
            let on = Place { node, ..call };
            let lists = &mut self.walk.lists;
            let chain = self.walk.chains.read(self.project, lists, on);
            let is_router = chain.part == RouterPart::Router;
            let is_it = is_router || !self.project.full_names(call).is_empty();
            targets.extend(is_it.then_some(added));
        }
        let is_method = |at: &Place| self.project.file(at.file).tree.is_method(at.node);
        if !targets.iter().all(is_method) {
            return Vec::new();
        }
        targets
    }

    /// Adds the routes that an own function or method makes from its inputs, with what each call
    /// gives to it. What the function puts around a route counts for that call too.
    fn add_own_routes(&mut self) {
        /// How many functions can pass on the code that answers.
        const MAX_DEPTH: usize = 5;
        /// How many routes to add. No real project has so many.
        const MAX_ROUTES: usize = 100_000;

        let mut have_a_route = HashSet::new();
        let mut done = HashSet::new();
        let starts = std::mem::take(&mut self.starts).into_iter();
        // Each with the calls that lead to it, from the inside to the outside.
        let mut todo: Vec<(Start, Vec<Place>)> = starts.rev().map(|one| (one, vec![])).collect();
        while let Some((start, inner)) = todo.pop() {
            let input = input_of(self.project, start.at).filter(|_| start.code.is_empty());
            let is_too_much = inner.len() == MAX_DEPTH || self.starts.len() > MAX_ROUTES;
            let calls = input.filter(|_| !is_too_much).map(|(function, number)| {
                let own = self.own_calls.get(&function).cloned();
                (function, number, own)
            });
            let calls = calls.map(|(function, number, own)| {
                let calls = own.unwrap_or_else(|| self.walk.calls_of(function));
                (function, number, calls)
            });
            let Some((function, number, calls)) = calls.filter(|(.., calls)| !calls.is_empty())
            else {
                self.add_for(start, &inner);
                continue;
            };
            have_a_route.insert(function);
            for call in calls {
                done.insert(call);
                // Functions that call each other.
                if inner.contains(&call) {
                    continue;
                }
                let mut inner = inner.clone();
                inner.push(call);
                match self.project.file(call.file).tree.kind(call.node) {
                    // Such as `all.map(read)`.
                    Kind::Path { .. } => self.add_for(start.clone(), &inner),
                    _ => todo.extend(
                        self.given_by(&start, call, number)
                            .map(|start| (start, inner)),
                    ),
                }
            }
        }
        // Their names say that they are a `get`, but we know better what they do.
        self.starts
            .retain(|start| start.own_call.is_none_or(|call| !done.contains(&call)));
        for (function, calls) in std::mem::take(&mut self.own_calls) {
            if !have_a_route.contains(&function) {
                for call in calls {
                    self.add_kept(function, call);
                }
            }
        }
    }

    /// Adds something for only these calls, from the inside to the outside.
    fn add_for(&mut self, start: Start, calls: &[Place]) {
        let outer: Vec<Place> = calls.iter().rev().copied().collect();
        let spot = start.spot.map(|spot| self.walk.start_for(spot, &outer));
        self.starts.push(Start { spot, ..start });
    }

    /// The same start with what a call gives to an input. `None` if that answers nothing.
    fn given_by(&mut self, start: &Start, call: Place, number: usize) -> Option<Start> {
        let tree = &self.project.file(call.file).tree;
        let node = argument(tree, call.node, number)?;
        let at = Place { node, ..call };
        let handler = handlers::read(self.project, at)?;
        let layers = self.with_layers(&handler, start.layers);
        // If a macro made the function, its name says more.
        let name = tree.kind(tree.name_node(call.node)).name();
        let named = name.and_then(|name| HttpMethod::named(tree.text(name)));
        let methods = match (named, &start.methods[..]) {
            (Some(method), [HttpMethod::Unknown]) => vec![method],
            _ => start.methods.clone(),
        };
        Some(Start {
            at,
            code: handler.code,
            methods,
            layers,
            ..start.clone()
        })
    }

    /// Adds `app.get("/a", load)` for a router of your own that keeps `load` in a list. We do not
    /// know what else it does with it. In `users.get("7", load)`, there is no address.
    fn add_kept(&mut self, function: Place, call: Place) {
        let tree = &self.project.file(call.file).tree;
        let Kind::MethodCall { args, method, .. } = tree.kind(call.node) else {
            return;
        };
        let [address, others @ ..] = &args[..] else {
            return;
        };
        let place = |node: NodeId| Place { node, ..call };
        let found = addresses::read(self.project, place(*address));
        if !found.iter().all(|address| address.starts_with('/')) {
            return;
        }
        for (number, &node) in others.iter().enumerate() {
            let Some(handler) = handlers::read(self.project, place(node)) else {
                continue;
            };
            let is_function = |at: &Place| {
                let kind = self.project.file(at.file).tree.kind(at.node);
                matches!(kind, Kind::Function { .. })
            };
            // The first two inputs are `self` and the address.
            let is_kept = || keeps(self.project, function, number + 2);
            if !handler.code.iter().any(is_function) || !is_kept() {
                continue;
            }
            let unknown = self.walk.lists.add(unread(call), 0);
            let layers = self.with_layers(&handler, unknown);
            let spot = Some(self.walk.start(call, false, None));
            let methods = methods_of(tree, tree.text(*method), args, &[], true);
            self.starts.extend(found.iter().map(|address| Start {
                at: place(node),
                spot,
                code: handler.code.clone(),
                methods: methods.clone(),
                address: Some(address.clone()),
                layers,
                input: None,
                is_sure: true,
                can_be_data: false,
                own_call: None,
            }));
        }
    }

    /// Puts the layers of the code that answers inside of others.
    fn with_layers(&mut self, handler: &handlers::Handler, others: List) -> List {
        let layers = handler.layers.iter().rev();
        layers.fold(others, |all, &at| {
            self.walk.lists.add(Layer { at, is_sure: true }, all)
        })
    }

    /// The addresses that a method gives to what it adds, as in `route("/a", get(load))`.
    fn own_addresses(
        &self,
        name: &str,
        args: &[NodeId],
        call: Place,
        part: RouterPart,
    ) -> Vec<Option<String>> {
        let read = || {
            let node = args[0];
            addresses::read(self.project, Place { node, ..call })
        };
        let all = match library::router_method(name) {
            Some(RouterMethod::Route) if args.len() > 1 => read(),
            Some(RouterMethod::Nest) if args.len() > 1 => {
                let mut all = read();
                all.iter_mut().for_each(add_all_below);
                all
            }
            Some(RouterMethod::Rest) if part != RouterPart::Methods => vec!["/*".to_owned()],
            // The type of the first input has the address.
            _ if name.starts_with("typed_") => vec![UNKNOWN.to_owned()],
            _ => return vec![None],
        };
        all.into_iter().map(Some).collect()
    }

    fn add_handler(
        &mut self,
        start: &Start,
        call: Place,
        handler: &handlers::Handler,
        is_rest: bool,
    ) {
        let layers = self.with_layers(handler, start.layers);
        let is_sure = start.is_sure
            || handler.warp.is_some() && !start.can_be_data
            || self.is_own_verb(call, handler);
        self.starts.push(Start {
            at: Place {
                node: handler.at,
                ..call
            },
            spot: Some(self.walk.start(call, is_rest, start.input)),
            code: handler.code.clone(),
            layers,
            is_sure,
            own_call: self.own_verb(call),
            ..start.clone()
        });
    }

    /// The call, if it goes to a function of the project.
    fn own_verb(&self, call: Place) -> Option<Place> {
        let own = self.project.calls().named_targets(self.project, call);
        (!own.is_empty()).then_some(call)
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
    fn add_routers(
        &mut self,
        starts: &[Start],
        call: Place,
        args: &[NodeId],
        method: Option<RouterMethod>,
    ) {
        let tree = &self.project.file(call.file).tree;
        let has_address = matches!(method, Some(RouterMethod::Route | RouterMethod::Nest));
        // `get_service(x)` has only one address.
        let name = tree.kind(tree.name_node(call.node)).name();
        let name = name.map_or("", |name| tree.text(name));
        let has_others = method == Some(RouterMethod::Adds)
            && (name == "add_service" || !name.ends_with("_service"));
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
                if !self.can_answer(given) {
                    continue;
                }
                let mut own = self.address_of(given);
                // Its addresses are in the library.
                if own.is_empty() && has_others {
                    own.push(UNKNOWN.to_owned());
                }
                let mut all: Vec<Option<String>> = own.into_iter().map(Some).collect();
                if all.is_empty() {
                    all.push(None);
                }
                for start in starts.iter().filter(|start| start.is_sure) {
                    let is_rest = method == Some(RouterMethod::Rest);
                    let spot = Some(self.walk.start(call, is_rest, start.input));
                    let starts = all.iter().map(|own| Start {
                        at: given,
                        spot,
                        methods: vec![HttpMethod::Unknown],
                        address: join(start.address.as_deref(), own.as_deref(), false),
                        ..start.clone()
                    });
                    let unclear = starts.map(|start| Unclear { given, start });
                    self.unclear.extend(unclear);
                }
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
        all.iter_mut().filter(|_| is_open).for_each(add_all_below);
        all
    }

    /// Adds functions with an attribute such as `#[get("/a")]`. With `is_list`, the others
    /// are added too, because a macro such as `routes![a, b]` has nothing else.
    fn add_marked(&mut self, file: FileId, args: &[NodeId], is_list: bool) -> bool {
        let mut has_some = false;
        for &node in args {
            let at = Place { file, node };
            let is_path = matches!(self.project.file(file).tree.kind(node), Kind::Path { .. });
            let code = match handlers::read(self.project, at) {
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
                    let spot = Some(self.walk.start(at, false, None));
                    self.add_mark(function, at, spot, &mark);
                }
            }
            if !has_mark && is_list {
                let spot = Some(self.walk.start(at, false, None));
                self.starts.push(Start {
                    at,
                    spot,
                    code,
                    methods: vec![HttpMethod::Unknown],
                    address: Some(UNKNOWN.to_owned()),
                    layers: 0,
                    input: None,
                    is_sure: true,
                    can_be_data: false,
                    own_call: None,
                });
            }
            has_some |= has_mark;
        }
        has_some
    }

    /// Adds a function for each address in an attribute of it.
    fn add_mark(&mut self, function: Place, at: Place, spot: Option<u32>, mark: &Mark) {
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
            None => vec![UNKNOWN.to_owned()],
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
        self.starts.extend(found.into_iter().map(|address| Start {
            at,
            spot,
            code: vec![function],
            methods: mark.methods.clone(),
            address: Some(address),
            layers,
            input: None,
            is_sure: true,
            can_be_data: false,
            own_call: None,
        }));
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
                    self.add_mark(at, at, None, mark);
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

    /// Whether some code is a constant such as `header::LOCATION`, and no function.
    fn is_constant(&self, at: Place) -> bool {
        let tree = &self.project.file(at.file).tree;
        let name = tree.kind(at.node).name().map_or("", |name| tree.text(name));
        matches!(tree.kind(at.node), Kind::Path { .. })
            && !name.contains(char::is_lowercase)
            && name.contains(char::is_uppercase)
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
                method if library::maps_a_filter(method) => return true,
                "or" => return false,
                _ => node = parent,
            }
        }
        false
    }

    /// Whether some code of warp only gives a value to the code that answers, as `with_db()`
    /// does in `warp::path("a").and(with_db()).and_then(load)`.
    fn is_data(&self, spot: u32, arrows: &[Vec<Arrow>]) -> bool {
        /// How many places to look at. Most values go to the next line.
        const MAX: usize = 200;

        let (mut is_used, mut is_lost) = (false, false);
        let mut seen = HashSet::from([spot]);
        let mut todo = vec![spot];
        while let Some(spot) = todo.pop() {
            let at = self.walk.place(spot);
            let tree = &self.project.file(at.file).tree;
            let parent = tree.node(at.node).parent.map(|parent| tree.kind(parent));
            if let Some(Kind::MethodCall {
                receiver, method, ..
            }) = parent
            {
                match tree.text(*method) {
                    "or" => return false,
                    method if library::maps_a_filter(method) && *receiver == at.node => {
                        is_used = true;
                        continue;
                    }
                    _ => {}
                }
            }
            for arrow in &arrows[spot as usize] {
                match arrow.to {
                    Goal::Spot(next) if seen.insert(next) => todo.push(next),
                    Goal::Spot(_) => {}
                    Goal::Server(_) => return false,
                    Goal::Lost(_) | Goal::Tests(_) => is_lost = true,
                }
            }
            if seen.len() > MAX {
                return false;
            }
        }
        is_used || !is_lost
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
                methods: Vec::new(),
                end: Goal::Lost(start.at),
            }];
            let is_data = |spot| start.can_be_data && self.is_data(spot, &arrows);
            if start.spot.is_some_and(is_data) {
                continue;
            }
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
        let is_address = |address: &Option<String>| {
            let address = address.as_deref().unwrap_or_default();
            !matches!(address, "" | "/*" | "{?}" | "{?}/*")
        };
        let has_address = is_address(&way.address) || is_address(&start.address);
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
        let own = match &start.address {
            Some(address) => Some(&**address),
            // `nest("/api", x)` answers more than `/api`.
            None if way.drops_slash => Some(UNKNOWN),
            None => None,
        };
        let path = join(way.address.as_deref(), own, way.drops_slash);
        let mut path = path.unwrap_or_else(|| UNKNOWN.to_owned());
        if !path.starts_with('/') && !path.starts_with(UNKNOWN) {
            path.insert(0, '/');
        }
        let methods = match start.methods[..] {
            // `warp::get().and(routes)`
            [HttpMethod::Any | HttpMethod::Unknown] if !way.methods.is_empty() => &way.methods,
            _ => &start.methods,
        };
        for &method in methods {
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

/// Stands for what an own method does with a route, if we do not know that.
fn unread(call: Place) -> Layer {
    Layer {
        at: call,
        is_sure: false,
    }
}

/// Makes `/a/*` of the address `/a`.
fn add_all_below(address: &mut String) {
    address.truncate(address.trim_end_matches('/').len());
    address.push_str("/*");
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
        _ if name.starts_with('$') => vec![HttpMethod::Unknown],
        _ => vec![HttpMethod::Any],
    }
}
