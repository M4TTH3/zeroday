//! What the names in web frameworks mean.
//!
//! Most frameworks use the same words for the same things, such as `get` and `layer`, so there is
//! one list for all of them.

use zeroday_ast::{Gives, gives};

/// Whether a function by its full name takes the code for one address, as in `get(load)`. What
/// that answers goes to the visitor, and not to the `save` in `get(load).post(save)`.
pub fn takes_a_handler(function: &str) -> bool {
    let (module, name) = function.rsplit_once("::").unwrap_or(("", function));
    let is_method = matches!(
        name,
        "any"
            | "connect"
            | "delete"
            | "get"
            | "head"
            | "on"
            | "options"
            | "patch"
            | "post"
            | "put"
            | "trace"
    );
    // In a `macro_rules`, as in `axum::routing::$verb(load)`.
    let is_verb = is_method || name.starts_with('$');
    is_verb && matches!(module, "actix_web::web" | "axum::routing")
}

/// Attributes that make a function answer a request, by their last name.
pub fn is_route(attribute: &str) -> bool {
    matches!(
        attribute,
        "connect" | "delete" | "get" | "head" | "options" | "patch" | "post" | "put" | "route"
    )
}

/// Whether an attribute says that somebody else calls a function to answer requests.
pub fn answers_requests(attribute: &str) -> bool {
    is_route(attribute)
        || matches!(
            attribute,
            "endpoint" | "handler" | "http_component" | "routes"
        )
}

/// Whether an attribute makes the methods of an `impl` answer requests to a GraphQL API.
pub fn is_for_graphql(attribute: &str) -> bool {
    matches!(
        attribute,
        "ComplexObject" | "Object" | "Subscription" | "graphql_object" | "graphql_subscription"
    )
}

/// Functions and methods that get another one to answer requests with, such as
/// `axum::routing::get`.
pub fn is_router(name: &str) -> bool {
    is_route(name)
        || name.strip_suffix("_with").is_some_and(is_route)
        || name.strip_prefix("typed_").is_some_and(is_route)
        || matches!(
            name,
            "any" | "fallback" | "method_not_allowed_fallback" | "on" | "to" | "trace"
        )
}

/// The same for methods that many other types have too. They only count for a function with
/// an attribute such as `#[handler]`.
pub fn can_get_a_handler(name: &str) -> bool {
    matches!(name, "at" | "goal" | "handle")
}

/// Whether a method of a filter of warp gets the code that answers, as in
/// `warp::path("a").map(load)`.
pub fn maps_a_filter(method: &str) -> bool {
    matches!(method, "and_then" | "map" | "then")
}

/// Whether a type around an input only passes on what it has. Nobody can send that, and somebody
/// has to put it there first, as a layer does for an `Extension`. Anybody can send a
/// `Json<User>`.
pub fn only_holds_an_input(ty: &str) -> bool {
    matches!(ty, "Arc" | "Box" | "Extension" | "Rc" | "ReqData")
}

/// What a method does with the router that it is called on, or with one that it gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouterMethod {
    /// `route("/a", x)` puts something at an address.
    Route,
    /// `nest("/a", x)` puts something below an address. There, `/` is the address itself.
    Nest,
    /// `fallback_service(x)` puts something at all addresses that are left.
    Rest,
    /// `merge(x)` adds something, and changes no address.
    Adds,
    /// `one.or(other)` has both, and neither is in the other.
    Beside,
    /// `layer(x)` puts something around the router.
    Layer(Around),
    /// `clone()` gives the same router.
    Keeps,
}

/// What is inside of a layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Around {
    /// What was added before it.
    Before,
    /// The same, but not what answers all addresses that are left.
    Routes,
    /// Everything in the router, also what comes after it.
    All,
    /// The same, but only sometimes.
    Sometimes,
}

/// Knows the methods of all web frameworks together, by their name. `None` for others.
pub fn router_method(name: &str) -> Option<RouterMethod> {
    Some(match name {
        "api_route" | "at" | "route" | "route_service" | "route_with_tsr" => RouterMethod::Route,
        "mount" | "nest" | "nest_api_service" | "nest_no_strip" | "nest_service" => {
            RouterMethod::Nest
        }
        "default_service" | "fallback" | "fallback_service" | "method_not_allowed_fallback" => {
            RouterMethod::Rest
        }
        "add_service" | "append" | "chain" | "configure" | "extend" | "merge" | "push"
        | "register" | "routes" | "service" | "services" | "unshift" => RouterMethod::Adds,
        _ if is_router(name) || name.strip_suffix("_service").is_some_and(is_router) => {
            RouterMethod::Adds
        }
        "or" => RouterMethod::Beside,
        "add_extension" | "after" | "and" | "around" | "before" | "data" | "layer" | "with"
        | "with_state" => RouterMethod::Layer(Around::Before),
        "route_layer" => RouterMethod::Layer(Around::Routes),
        "app_data" | "attach" | "guard" | "hoop" | "manage" | "wrap" | "wrap_fn" => {
            RouterMethod::Layer(Around::All)
        }
        "hoop_when" => RouterMethod::Layer(Around::Sometimes),
        "as_mut"
        | "as_ref"
        | "boxed"
        | "boxed_clone"
        | "by_ref"
        | "clone"
        | "cloned"
        | "collect"
        | "context"
        | "drain"
        | "expect"
        | "finish"
        | "finish_api"
        | "finish_api_with"
        | "flatten"
        | "ignite"
        | "insert"
        | "inspect_err"
        | "into"
        | "into_boxed"
        | "into_app"
        | "into_endpoint"
        | "into_inner"
        | "into_iter"
        | "into_make_service"
        | "into_make_service_with_connect_info"
        | "into_router"
        | "into_service"
        | "into_utoipa_app"
        | "iter"
        | "map_err"
        | "name"
        | "ok"
        | "ok_or"
        | "ok_or_else"
        | "openapi"
        | "path"
        | "recover"
        | "split_for_parts"
        | "to_owned"
        | "to_vec"
        | "unify"
        | "unwrap"
        | "unwrap_or"
        | "unwrap_or_default"
        | "unwrap_or_else"
        | "with_context" => RouterMethod::Keeps,
        _ => return None,
    })
}

/// What some code makes that a router is built from, by the full name of a function.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RouterPart {
    /// Something else.
    #[default]
    Other,
    /// A router, or a part of one.
    Router,
    /// What answers the methods of one address, as `get(load)` does in axum.
    Methods,
    /// Only layers, as `ServiceBuilder::new()`.
    Layers,
    /// A filter of `warp`.
    Filter,
}

/// Knows the functions that make routers.
pub fn router_part(function: &str) -> RouterPart {
    let mut parts = function.rsplit("::");
    let name = parts.next().unwrap_or_default();
    let owner = parts.next().unwrap_or_default();
    let is_routing =
        matches!(owner, "method_routing" | "routing" | "web") || function.starts_with("aide::axum");
    match (owner, name) {
        _ if function.starts_with("warp::") => RouterPart::Filter,
        ("ServiceBuilder", _) => RouterPart::Layers,
        (
            "ApiRouter" | "App" | "OpenApiRouter" | "Resource" | "Rocket" | "Route" | "Router"
            | "Scope" | "ServiceConfig",
            _,
        )
        | ("rocket", "build" | "custom" | "ignite")
        | ("web" | "utoipa_actix_web", "resource" | "scope") => RouterPart::Router,
        // A `macro_rules` can get the name, as in `axum::routing::$verb(load)`.
        (_, name) if is_routing && (router_method(name).is_some() || name.starts_with('$')) => {
            RouterPart::Methods
        }
        _ => RouterPart::Other,
    }
}

/// Whether the routers of a library have no address of their own, so that only `nest` or
/// `mount` gives them one.
pub fn has_plain_routers(package: &str) -> bool {
    package.contains("axum") || matches!(package, "aide" | "poem" | "rocket")
}

/// Whether a router with this type can have an address of its own, as a `Scope` of actix has.
/// Also for a type that we do not know.
pub fn can_have_an_address(ty: &str) -> bool {
    let package = ty.split("::").next().unwrap_or_default();
    let last = ty.rsplit("::").next().unwrap_or(ty);
    let has_none = ["alloc", "core", "std", "tower", "tower_http"].contains(&package);
    match has_plain_routers(package) || has_none {
        true => false,
        // The standard library has no package here.
        false if package == last => matches!(last, "Resource" | "Router" | "Routes" | "Scope"),
        false => !matches!(last, "App" | "Rocket" | "Route" | "ServiceConfig"),
    }
}

/// The address of `warp::fs::dir("public")`, by the full name of the function. `Some(None)` if
/// it answers all addresses with the same file.
pub fn gives_files(function: &str) -> Option<Option<&'static str>> {
    match function {
        "warp::fs::dir" => Some(Some("/*")),
        "warp::fs::file" => Some(None),
        _ => None,
    }
}

/// Whether a method of a router gives something else, as the answer in `app.oneshot(request)`.
pub fn leaves_the_router(method: &str) -> bool {
    matches!(
        method,
        "body"
            | "call"
            | "dispatch"
            | "extensions"
            | "headers"
            | "into_body"
            | "oneshot"
            | "poll_ready"
            | "ready_oneshot"
            | "status"
    )
}

/// Whether a router only keeps what this method gets for the code that answers. That keeps
/// nobody out.
pub fn router_gets_data(method: &str) -> bool {
    matches!(
        method,
        "add_extension" | "app_data" | "data" | "manage" | "with_state"
    )
}

/// Whether a method gives the same layer that it is called on.
pub fn gives_the_same_layer(method: &str) -> bool {
    let gives = gives(method);
    matches!(method, "build" | "finish") || gives.is_some_and(|gives| gives != Gives::InsideOr)
}

/// Which arguments of a function every request goes through, if the function makes a layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PassesOn {
    All,
    AllButTheFirst,
    Nothing,
}

/// For a function by its name in the code and how many arguments it gets. For one that we do
/// not know, only a single argument counts, because `Unless::new("/open", auth)` has a rule in
/// the others.
pub fn passes_on(function: &str, args: usize) -> PassesOn {
    let name = function.rsplit("::").next().unwrap_or_default();
    if name.ends_with("_with_state") {
        return PassesOn::AllButTheFirst;
    }
    let is_known = matches!(name, "from_fn" | "map_request") || function.ends_with("Stack::new");
    let is_data = has_word(function, &["data", "extension", "state"]);
    match is_known || args == 1 && !is_data && !can_leave_out(function) {
        true => PassesOn::All,
        false => PassesOn::Nothing,
    }
}

/// Whether the name of a function says that it does not always use what it gets, as in
/// `option_layer(auth)` and `Auth::optional()`.
pub fn can_leave_out(function: &str) -> bool {
    has_word(
        function,
        &[
            "allow",
            "condition",
            "conditional",
            "either",
            "except",
            "filter",
            "if",
            "ignore",
            "maybe",
            "option",
            "optional",
            "or",
            "public",
            "skip",
            "sometimes",
            "then",
            "unless",
            "when",
        ],
    )
}

/// Whether one of the words in a name such as `AddExtensionLayer::new` is one of these.
fn has_word(name: &str, wanted: &[&str]) -> bool {
    let is_start = |(at, letter): (usize, char)| {
        (letter.is_uppercase() || !letter.is_alphanumeric()).then_some(at)
    };
    let mut starts: Vec<usize> = name.char_indices().filter_map(is_start).collect();
    starts.push(name.len());
    let mut from = 0;
    starts.into_iter().any(|to| {
        let word = name[from..to].trim_matches(|letter: char| !letter.is_alphanumeric());
        from = to;
        wanted
            .iter()
            .any(|wanted| wanted.eq_ignore_ascii_case(word))
    })
}

/// Whether a method gives what it is called on to a closure, and has the answer of that.
pub fn gives_to_a_closure(method: &str) -> bool {
    matches!(
        method,
        "and_then" | "flat_map" | "fold" | "map" | "map_or" | "map_or_else" | "pipe" | "then"
    )
}

/// The address that a value of a library has by itself, if its first argument says so. By the
/// full name of the function that makes it. It also answers everything below that with `true`.
pub fn has_an_address(function: &str) -> Option<bool> {
    let mut parts = function.rsplit("::");
    let name = parts.next()?;
    match (parts.next()?, name) {
        ("Files" | "SwaggerUi", "new") => Some(true),
        ("Redirect", "new") | ("web", "redirect") | ("RapiDoc" | "Redoc" | "Scalar", _) => {
            Some(false)
        }
        _ => None,
    }
}

/// Whether a function or method starts a server with the router that it gets.
pub fn starts_a_server(name: &str) -> bool {
    matches!(
        name,
        "launch"
            | "run"
            | "run_with_graceful_shutdown"
            | "serve"
            | "serve_connection"
            | "serve_with_incoming"
            | "serve_with_incoming_shutdown"
            | "serve_with_shutdown"
            | "try_serve"
    )
}

/// Whether an attribute makes a function that gives the router to a server.
pub fn gives_to_a_server(attribute: &str) -> bool {
    matches!(attribute, "launch" | "main")
}

/// Macros that list functions with an attribute such as `#[get("/a")]`.
pub fn lists_routes(name: &str) -> bool {
    matches!(
        name,
        "openapi_get_routes" | "openapi_get_routes_spec" | "openapi_routes" | "routes" | "services"
    )
}

/// Types that hold what a visitor sent if they are an input of a function that
/// answers requests. Its other inputs can be anything.
pub fn is_a_body(name: &str) -> bool {
    matches!(
        name,
        "Body" | "Bytes" | "HashMap" | "PathBuf" | "String" | "Vec"
    )
}

/// Traits of types that are made from a request.
pub fn reads_a_request(name: &str) -> bool {
    matches!(
        name,
        "ApiRequest"
            | "ExclusiveExtractor"
            | "Extractible"
            | "FromConn"
            | "FromData"
            | "FromRequest"
            | "FromRequestParts"
            | "Multipart"
            | "OptionalFromRequest"
            | "OptionalFromRequestParts"
            | "SharedExtractor"
            | "ToParameters"
            | "TryFromConn"
            | "TypedPath"
    )
}

/// Whether a method makes a value from a request, by its name in one of those traits.
pub fn makes_a_value(method: &str) -> bool {
    matches!(method, "from_data" | "from_request" | "from_request_parts")
}
