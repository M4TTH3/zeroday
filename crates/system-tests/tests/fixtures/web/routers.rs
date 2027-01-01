//! The methods of all routers in one place. No real router has all of them.

use axum::Router;
use axum::routing::{connect, delete, get, get_service, head, options, patch, post, put, trace};

async fn load() {}

async fn rest() {}

pub fn verbs() {
    let all = Router::new()
        .route("/", connect(load)) // serves: CONNECT /
        .route("/", delete(load)) // serves: DELETE /
        .route("/", get(load)) // serves: GET /
        .route("/", head(load)) // serves: HEAD /
        .route("/", options(load)) // serves: OPTIONS /
        .route("/", patch(load)) // serves: PATCH /
        .route("/", post(load)) // serves: POST /
        .route("/", put(load)) // serves: PUT /
        .route("/", trace(load)) // serves: TRACE /
        .route("/", get_with(load, docs)) // serves: GET /
        .route("/", get_service(load)) // serves: ? /
        .typed_post(load); // serves: POST {?}
    axum::serve(listener, all);
}

pub fn addresses() {
    let all = Router::new()
        .api_route("/api_route", get(load)) // serves: GET /api_route
        .at("/at", get(load)) // serves: GET /at
        .route("/route", get(load)) // serves: GET /route
        .route_service("/route_service", get(load)) // serves: GET /route_service
        .route_with_tsr("/route_with_tsr", get(load)) // serves: GET /route_with_tsr
        .mount("/mount", Router::new().route("/a", get(load))) // serves: GET /mount/a
        .nest("/nest", Router::new().route("/a", get(load))) // serves: GET /nest/a
        .nest_api_service("/nest_api_service", Router::new().route("/a", get(load))) // serves: GET /nest_api_service/a
        .nest_service("/nest_service", Router::new().route("/a", get(load))) // serves: GET /nest_service/a
        .nest("/default_service", Router::new().default_service(load)) // serves: ? /default_service/*
        .nest("/fallback", Router::new().fallback(load)) // serves: ANY /fallback/*
        .nest("/fallback_service", Router::new().fallback_service(load)) // serves: ? /fallback_service/*
        .nest("/method_not_allowed_fallback", Router::new().method_not_allowed_fallback(load)); // serves: ANY /method_not_allowed_fallback/*
    axum::serve(listener, all);
}

pub fn parts() {
    let all = Router::new()
        .route("/first", get(load)) // serves: GET /first
        .add_service(Router::new().route("/add_service", get(load))) // serves: GET /add_service
        .append(Router::new().route("/append", get(load))) // serves: GET /append
        .chain(Router::new().route("/chain", get(load))) // serves: GET /chain
        .configure(Router::new().route("/configure", get(load))) // serves: GET /configure
        .extend(Router::new().route("/extend", get(load))) // serves: GET /extend
        .merge(Router::new().route("/merge", get(load))) // serves: GET /merge
        .push(Router::new().route("/push", get(load))) // serves: GET /push
        .register(Router::new().route("/register", get(load))) // serves: GET /register
        .routes(Router::new().route("/routes", get(load))) // serves: GET /routes
        .service(Router::new().route("/service", get(load))) // serves: GET /service
        .services(Router::new().route("/services", get(load))) // serves: GET /services
        .unshift(Router::new().route("/unshift", get(load))); // serves: GET /unshift
    axum::serve(listener, all);
}

/// Most layers are around what was there before, and some are around everything.
pub fn layers() {
    let all = Router::new()
        .merge(Router::new().route("/add_extension", get(load)).add_extension(log)) // serves: GET /add_extension [log]
        .merge(Router::new().route("/after", get(load)).after(log)) // serves: GET /after [log]
        .merge(Router::new().route("/around", get(load)).around(log)) // serves: GET /around [log]
        .merge(Router::new().route("/before", get(load)).before(log)) // serves: GET /before [log]
        .merge(Router::new().route("/data", get(load)).data(log)) // serves: GET /data [log]
        .merge(Router::new().route("/layer", get(load)).layer(log)) // serves: GET /layer [log]
        .merge(Router::new().route("/with", get(load)).with(log)) // serves: GET /with [log]
        .merge(Router::new().route("/with_state", get(load)).with_state(log)) // serves: GET /with_state [log]
        .merge(Router::new().app_data(log).route("/app_data", get(load))) // serves: GET /app_data [log]
        .merge(Router::new().attach(log).route("/attach", get(load))) // serves: GET /attach [log]
        .merge(Router::new().guard(log).route("/guard", get(load))) // serves: GET /guard [log]
        .merge(Router::new().hoop(log).route("/hoop", get(load))) // serves: GET /hoop [log]
        .merge(Router::new().manage(log).route("/manage", get(load))) // serves: GET /manage [log]
        .merge(Router::new().wrap(log).route("/wrap", get(load))) // serves: GET /wrap [log]
        .merge(Router::new().wrap_fn(log).route("/wrap_fn", get(load))); // serves: GET /wrap_fn [log]
    axum::serve(listener, all);
}

/// Each of these gives the same router.
pub fn nothing_new() {
    let all = Router::new()
        .route("/same", get(load)) // serves: GET /same
        .as_mut()
        .as_ref()
        .boxed()
        .boxed_clone()
        .by_ref()
        .clone()
        .cloned()
        .collect()
        .context()
        .drain()
        .expect()
        .finish()
        .finish_api()
        .finish_api_with()
        .flatten()
        .ignite()
        .insert()
        .inspect_err()
        .into()
        .into_boxed()
        .into_app()
        .into_endpoint()
        .into_inner()
        .into_iter()
        .into_make_service()
        .into_make_service_with_connect_info()
        .into_router()
        .into_service()
        .into_utoipa_app()
        .iter()
        .map_err()
        .name()
        .ok()
        .ok_or()
        .ok_or_else()
        .openapi()
        .path()
        .recover()
        .split_for_parts()
        .to_owned()
        .to_vec()
        .unify()
        .unwrap()
        .unwrap_or()
        .unwrap_or_default()
        .unwrap_or_else()
        .with_context();
    axum::serve(listener, all);
}

/// The router is the first of the two.
pub fn with_docs() {
    let (app, docs) = Router::new()
        .route("/parts", get(load)) // serves: GET /parts [log]
        .split_for_parts();
    axum::serve(listener, app.layer(log));
}

/// This fallback is for the other methods of an address, and not for what is below it.
pub fn other_methods() {
    let all = Router::new()
        .route("/one", axum::routing::get(load).fallback(rest)) // serves: GET /one; ANY /one
        .route("/two", axum::routing::method_routing::get(load).fallback(rest)) // serves: GET /two; ANY /two
        .route("/three", aide::axum::get(load).fallback(rest)); // serves: GET /three; ANY /three
    axum::serve(listener, all);
}

/// Each of these gives it to a closure.
pub fn closures() {
    let all = Router::new()
        .merge(Some(Router::new().route("/and_then", get(load))).and_then(|one| one.layer(log))) // serves: GET /and_then [log]
        .merge(Some(Router::new().route("/flat_map", get(load))).flat_map(|one| one.layer(log))) // serves: GET /flat_map [log]
        .merge(Some(Router::new().route("/map", get(load))).map(|one| one.layer(log))) // serves: GET /map [log]
        .merge(Some(Router::new().route("/map_or", get(load))).map_or(|one| one.layer(log))) // serves: GET /map_or [log]
        .merge(Some(Router::new().route("/map_or_else", get(load))).map_or_else(|one| one.layer(log))) // serves: GET /map_or_else [log]
        .merge(Some(Router::new().route("/pipe", get(load))).pipe(|one| one.layer(log))) // serves: GET /pipe [log]
        .merge(Some(Router::new().route("/then", get(load))).then(|one| one.layer(log))); // serves: GET /then [log]
    axum::serve(listener, all);
}

pub fn many() {
    let parts = vec![Router::new().route("/fold", get(load))]; // serves: GET /fold
    let all = parts.into_iter().fold(Router::new(), |all, one| all.merge(one));
    axum::serve(listener, all);
}

/// Each of these gives something else, so that is not behind the layer.
pub fn answers() {
    Router::new().wrap(log).body().route("/body", get(load)); // serves: GET /body unserved
    Router::new().wrap(log).call().route("/call", get(load)); // serves: GET /call unserved
    Router::new().wrap(log).dispatch().route("/dispatch", get(load)); // serves: GET /dispatch unserved
    Router::new().wrap(log).extensions().route("/extensions", get(load)); // serves: GET /extensions unserved
    Router::new().wrap(log).headers().route("/headers", get(load)); // serves: GET /headers unserved
    Router::new().wrap(log).into_body().route("/into_body", get(load)); // serves: GET /into_body unserved
    Router::new().wrap(log).oneshot().route("/oneshot", get(load)); // serves: GET /oneshot unserved
    Router::new().wrap(log).poll_ready().route("/poll_ready", get(load)); // serves: GET /poll_ready unserved
    Router::new().wrap(log).ready_oneshot().route("/ready_oneshot", get(load)); // serves: GET /ready_oneshot unserved
    Router::new().wrap(log).status().route("/status", get(load)); // serves: GET /status unserved
}
