//! Who makes a router, and who starts a server with it.

async fn load() {}

pub fn routers() {
    axum::serve(listener, lib::ApiRouter::new().route("/api", get(load))); // serves: GET /api
    axum::serve(listener, lib::App::new().route("/app", get(load))); // serves: GET /app
    axum::serve(listener, lib::OpenApiRouter::new().route("/open_api", get(load))); // serves: GET /open_api
    axum::serve(listener, lib::Resource::new().route("/resource", get(load))); // serves: GET /resource
    axum::serve(listener, lib::Rocket::build().route("/rocket", get(load))); // serves: GET /rocket
    axum::serve(listener, lib::Route::new().route("/route", get(load))); // serves: GET /route
    axum::serve(listener, lib::Router::new().route("/router", get(load))); // serves: GET /router
    axum::serve(listener, lib::Scope::new().route("/scope", get(load))); // serves: GET /scope
    axum::serve(listener, lib::ServiceConfig::new().route("/config", get(load))); // serves: GET /config
    axum::serve(listener, rocket::build().route("/build", get(load))); // serves: GET /build
    axum::serve(listener, rocket::custom(figment).route("/custom", get(load))); // serves: GET /custom
    axum::serve(listener, rocket::ignite().route("/ignite", get(load))); // serves: GET /ignite
    axum::serve(listener, web::resource("/web_resource").route("/a", get(load))); // serves: GET /web_resource/a
    axum::serve(listener, web::scope("/web_scope").route("/a", get(load))); // serves: GET /web_scope/a
    axum::serve(listener, utoipa_actix_web::scope("/docs").route("/a", get(load))); // serves: GET /docs/a
    let layers = lib::ServiceBuilder::new().layer(log);
    axum::serve(listener, layers.service(Router::new().route("/layers", get(load)))); // serves: GET /layers [log]
}

/// Nobody starts a server with these, but they are routers for sure.
pub fn unused() {
    lib::ApiRouter::new().any(load); // serves: ANY {?} unserved
    lib::App::new().any(load); // serves: ANY {?} unserved
    lib::OpenApiRouter::new().any(load); // serves: ANY {?} unserved
    lib::Resource::new().any(load); // serves: ANY {?} unserved
    lib::Rocket::new().any(load); // serves: ANY {?} unserved
    lib::Route::new().any(load); // serves: ANY {?} unserved
    lib::Router::new().any(load); // serves: ANY {?} unserved
    lib::Scope::new().any(load); // serves: ANY {?} unserved
    lib::ServiceConfig::new().any(load); // serves: ANY {?} unserved
}

/// Somebody else makes these. Only some of them can have an address of their own.
pub fn inputs(
    a: actix_web::Scope,
    b: Resource,
    c: Router,
    d: Routes,
    e: Scope,
    f: aide::Api,
    g: alloc::Box,
    h: axum::Api,
    i: axum_extra::Api,
    j: core::Any,
    k: poem::Api,
    l: rocket::Api,
    m: std::Box,
    n: tower::Any,
    o: tower_http::Any,
    p: lib::App,
    q: lib::Rocket,
    r: lib::Route,
    s: lib::ServiceConfig,
) {
    axum::serve(listener, a.route("/a", get(load))); // serves: GET {?}/a [?a: actix_web::Scope]
    axum::serve(listener, b.route("/b", get(load))); // serves: GET {?}/b [?b: Resource]
    axum::serve(listener, c.route("/c", get(load))); // serves: GET {?}/c [?c: Router]
    axum::serve(listener, d.route("/d", get(load))); // serves: GET {?}/d [?d: Routes]
    axum::serve(listener, e.route("/e", get(load))); // serves: GET {?}/e [?e: Scope]
    axum::serve(listener, f.route("/f", get(load))); // serves: GET /f
    axum::serve(listener, g.route("/g", get(load))); // serves: GET /g
    axum::serve(listener, h.route("/h", get(load))); // serves: GET /h
    axum::serve(listener, i.route("/i", get(load))); // serves: GET /i
    axum::serve(listener, j.route("/j", get(load))); // serves: GET /j
    axum::serve(listener, k.route("/k", get(load))); // serves: GET /k
    axum::serve(listener, l.route("/l", get(load))); // serves: GET /l
    axum::serve(listener, m.route("/m", get(load))); // serves: GET /m
    axum::serve(listener, n.route("/n", get(load))); // serves: GET /n
    axum::serve(listener, o.route("/o", get(load))); // serves: GET /o
    axum::serve(listener, p.route("/p", get(load))); // serves: GET /p
    axum::serve(listener, q.route("/q", get(load))); // serves: GET /q
    axum::serve(listener, r.route("/r", get(load))); // serves: GET /r
    axum::serve(listener, s.route("/s", get(load))); // serves: GET /s
}

pub fn servers() {
    lib::launch(Router::new().route("/launch", get(load))); // serves: GET /launch
    lib::run(Router::new().route("/run", get(load))); // serves: GET /run
    lib::run_with_graceful_shutdown(Router::new().route("/run_with_graceful_shutdown", get(load))); // serves: GET /run_with_graceful_shutdown
    lib::serve(Router::new().route("/serve", get(load))); // serves: GET /serve
    lib::serve_connection(Router::new().route("/serve_connection", get(load))); // serves: GET /serve_connection
    lib::serve_with_incoming(Router::new().route("/serve_with_incoming", get(load))); // serves: GET /serve_with_incoming
    lib::serve_with_incoming_shutdown(Router::new().route("/serve_with_incoming_shutdown", get(load))); // serves: GET /serve_with_incoming_shutdown
    lib::serve_with_shutdown(Router::new().route("/serve_with_shutdown", get(load))); // serves: GET /serve_with_shutdown
    lib::try_serve(Router::new().route("/try_serve", get(load))); // serves: GET /try_serve
    lib::keep(Router::new().route("/keep", get(load))); // serves: GET /keep [?lib::keep(Router::new().route("/keep", get(load)))] unserved
}

#[main]
async fn by_main() -> Router {
    Router::new().route("/main", get(load)) // serves: GET /main
}

#[launch]
fn by_launch() -> Router {
    Router::new().route("/launched", get(load)) // serves: GET /launched
}

/// Pages that a library makes.
pub fn pages() {
    let all = App::new()
        .service(Files::new("/files", "public")) // serves: ? /files/*
        .service(SwaggerUi::new("/swagger")) // serves: ? /swagger/*
        .service(Redirect::new("/from", "/to")) // serves: ? /from
        .service(web::redirect("/old", "/new")) // serves: ? /old
        .service(RapiDoc::new("/rapidoc")) // serves: ? /rapidoc
        .service(Redoc::with_url("/redoc", api)) // serves: ? /redoc
        .service(Scalar::with_url("/scalar", api)); // serves: ? /scalar
    axum::serve(listener, all);
}

#[get("/one")]
fn one() {}

#[get("/two")]
fn two() {}

#[get("/three")]
fn three() {}

#[get("/four")]
fn four() {}

#[get("/five")]
fn five() {}

pub fn lists() {
    let all = rocket::build()
        .mount("/", openapi_get_routes![one]) // serves: GET /one
        .mount("/", openapi_get_routes_spec![two]) // serves: GET /two
        .mount("/", openapi_routes![three]) // serves: GET /three
        .mount("/", routes![four]) // serves: GET /four
        .mount("/", services![five]); // serves: GET /five
    axum::serve(listener, all);
}
