//! Which endpoints a web server has, with their addresses and what is around them.

use zeroday_ast::{Place, Project};
use zeroday_flow::{Endpoint, find_endpoints};

fn project(files: &[(&str, &str)]) -> Project {
    let read =
        |&(path, code): &(&str, &str)| (path.to_owned(), zeroday_rust::read(code.to_owned()));
    Project::new(files.iter().map(read).collect(), Vec::new())
}

/// Shows one as `POST /api/users save [auth]`. There is a `?` before a layer that is not
/// sure, and a `!` at the end if we do not see that the server starts.
fn show(project: &Project, endpoint: &Endpoint) -> String {
    let text = |at: &Place| {
        let tree = &project.file(at.file).tree;
        tree.text(tree.node(at.node).span).to_owned()
    };
    let mut layers: Vec<String> = endpoint.layers.iter().map(text).collect();
    layers.extend(
        endpoint
            .possible_layers
            .iter()
            .map(|at| format!("?{}", text(at))),
    );
    let layers = match layers.is_empty() {
        true => String::new(),
        false => format!(" [{}]", layers.join(", ")),
    };
    let known = if endpoint.code.is_empty() { "?" } else { "" };
    let end = if endpoint.is_served { "" } else { " !" };
    let (method, path) = (endpoint.method, &endpoint.path);
    format!("{method} {path} {}{known}{layers}{end}", text(&endpoint.at))
}

fn found(files: &[(&str, &str)]) -> Vec<String> {
    let project = project(files);
    let endpoints = find_endpoints(&project);
    endpoints.iter().map(|one| show(&project, one)).collect()
}

/// Each code is the body of a function with the server, and `load`, `save` and `auth` exist.
#[track_caller]
fn each_has(start: &str, end: &str, codes: &[(&str, &[&str])]) {
    let mut wrong = String::new();
    for (code, wanted) in codes {
        let code = match code.contains("fn main") {
            true => format!("{start}{code}"),
            false => format!("{start}async fn main() {{ {code} {end} }}"),
        };
        let found = found(&[("src/main.rs", &code)]);
        if found != *wanted {
            wrong += &format!("{code}\n  has    {found:?}\n  wanted {wanted:?}\n");
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// `app` is the router.
#[track_caller]
fn axum(codes: &[(&str, &[&str])]) {
    each_has(
        "use axum::{Router, routing::*, middleware::*}; async fn load() {} async fn save() {} \
         async fn auth(r: Request, next: Next) -> Response { next.run(r).await } ",
        "axum::serve(listener, app).await.unwrap();",
        codes,
    );
}

#[test]
fn methods_and_addresses_of_axum() {
    axum(&[
        (
            r#"let app = Router::new().route("/a", get(load).post(save)).route("/b", delete(save));"#,
            &["GET /a load", "POST /a save", "DELETE /b save"],
        ),
        (
            r#"let app = Router::new().route("/a", any(load)).route("/b", on(MethodFilter::GET.or(MethodFilter::PUT), save));"#,
            &["ANY /a load", "GET /b save", "PUT /b save"],
        ),
        (
            r#"let app = Router::new().nest("/api", Router::new().route("/", get(load)).route("/{id}", get(save)));"#,
            &["GET /api load", "GET /api/{id} save"],
        ),
        (
            r#"let app = Router::new().route("/a", get(|| async { 1 })).fallback(load);"#,
            &["GET /a || async { 1 }", "ANY /* load"],
        ),
        (
            r#"let app = Router::new().nest_service("/files", ServeDir::new("x")).route_service("/b", y);"#,
            &["? /files/* ServeDir::new(\"x\")?", "? /b y?"],
        ),
        (
            r#"let app = Router::new().route(&format!("/{}/a", version()), get(load));"#,
            &["GET /{?}/a load"],
        ),
        (
            r#"let app = Router::new().merge(other::router());"#,
            &["? {?} other::router()?"],
        ),
        (r#"let app = Router::new().merge(Router::new());"#, &[]),
    ]);
}

#[test]
fn layers_of_axum_are_only_around_what_is_before() {
    axum(&[
        (
            r#"let app = Router::new().route("/a", get(load)).layer(from_fn(auth)).route("/b", get(save));"#,
            &["GET /a load [from_fn(auth)]", "GET /b save"],
        ),
        (
            r#"let app = Router::new().route("/a", get(load)).fallback(save).route_layer(auth).layer(log);"#,
            &["GET /a load [auth, log]", "ANY /* save [log]"],
        ),
        (
            r#"let a = Router::new().route("/a", get(load)); let b = Router::new().route("/b", get(save)).layer(auth);
               let app = Router::new().nest("/x", a).merge(b).layer(log);"#,
            &["GET /x/a load [log]", "GET /b save [auth, log]"],
        ),
        (
            r#"let app = Router::new().route("/a", get(load).layer(one).post(save)).route("/b", get(load.layer(two)));"#,
            &[
                "GET /a load [one]",
                "POST /a save",
                "GET /b load.layer(two) [two]",
            ],
        ),
        (
            r#"let mut app = Router::new().route("/a", get(load)); app = app.layer(auth); app = app.route("/b", get(save));"#,
            &["GET /a load [auth]", "GET /b save"],
        ),
        (
            r#"let mut app = Router::new().route("/a", get(load)); if x { app = app.layer(auth); }"#,
            &["GET /a load [?auth]"],
        ),
        (
            r#"let app = Router::new().route("/a", get(load)); #[cfg(feature = "x")] let app = app.layer(auth);"#,
            &["GET /a load [?auth]"],
        ),
        (
            r#"let app = Router::new().route("/a", get(load)); let app = if x { app.layer(auth) } else { app };"#,
            &["GET /a load [?auth]"],
        ),
        (
            r#"let app = Router::new().route("/a", get(load)); let app = with_logs(app); let app = NormalizePath::new(app);"#,
            &["GET /a load [?with_logs(app), ?NormalizePath::new(app)]"],
        ),
        (
            r#"let app = Router::new().route("/a", get(load)); let app = ServiceBuilder::new().layer(auth).service(app); let app = log.layer(app);"#,
            &["GET /a load [auth, log]"],
        ),
    ]);
}

#[test]
fn routers_from_functions() {
    axum(&[
        (
            r#"fn users() -> Router { Router::new().route("/a", get(load)) } fn main() { let app = Router::new().nest("/x", users()).nest("/y", users().layer(auth)); axum::serve(l, app); }"#,
            &["GET /x/a load", "GET /y/a load [auth]"],
        ),
        (
            r#"fn protect(r: Router) -> Router { r.layer(auth) } fn main() { let one = protect(Router::new().route("/a", get(load))); let two = protect(Router::new().route("/b", get(save)));
               axum::serve(l, Router::new().nest("/x", one).nest("/y", two)); }"#,
            &["GET /x/a load [auth]", "GET /y/b save [auth]"],
        ),
        (
            r#"fn build() -> Result<(Router, Docs)> { let (r, docs) = OpenApiRouter::new().routes(routes!(load)).split_for_parts(); Ok((r, docs)) }
               fn main() { let (r, _) = build()?; axum::serve(l, r); }"#,
            &["? {?} load"],
        ),
        (
            r#"fn users() -> Router { Router::new().route("/a", get(load)) }"#,
            &["GET /a load !"],
        ),
        (
            r#"async fn run(app: Router) { axum::serve(l, app).await } fn main() { run(Router::new().route("/a", get(load)).layer(auth)); }"#,
            &["GET /a load [auth]"],
        ),
        (
            r#"fn main() { let app = all().into_iter().fold(Router::new(), |app, one| app.merge(one)).layer(auth); axum::serve(l, app); } fn all() -> Vec<Router> { vec![Router::new().route("/a", get(load))] }"#,
            &["GET /a load [auth]"],
        ),
    ]);
}

#[test]
fn actix() {
    each_has(
        "use actix_web::{*, web}; async fn load() {} async fn save() {} ",
        "",
        &[
            (
                r#"#[get("/marked")] async fn marked() {} fn main() { HttpServer::new(|| App::new().wrap(auth).service(web::scope("/api").service(marked).wrap(log).route("/x", web::post().to(save)))).bind(a)?.run(); }"#,
                &[
                    "GET /api/marked marked [log, auth]",
                    "POST /api/x save [log, auth]",
                ],
            ),
            (
                r#"#[get("/marked")] async fn marked() {} #[post("/w", wrap = "Auth")] async fn wrapped() {}
                   fn config(cfg: &mut web::ServiceConfig) { cfg.service(web::resource("/a").wrap(auth).route(web::get().to(load))); cfg.service((marked, wrapped)); }
                   fn main() { HttpServer::new(move || App::new().service(web::scope("/api").configure(config)).default_service(web::to(save))).run(); }"#,
                &[
                    "GET /api/a load [auth]",
                    "GET /api/marked marked",
                    "POST /api/w wrapped [wrap = \"Auth\"]",
                    "ANY /* save",
                ],
            ),
            (
                r#"HttpServer::new(|| App::new().configure(|c| { c.service(web::resource("/a").to(load)); }));"#,
                &["ANY /a load"],
            ),
            (
                r#"#[get("/marked")] async fn marked() {} fn main() { HttpServer::new(|| App::new().service(web::scope("/x").configure(|c| { c.service(marked); }))); }"#,
                &["GET /x/marked marked"],
            ),
            (
                r#"#[get("/marked")] async fn marked() {} fn main() {}"#,
                &["GET /marked async fn marked() {} !"],
            ),
        ],
    );
}

#[test]
fn rocket() {
    each_has(
        "use rocket::*; #[get(\"/a?<page>\")] fn load(page: u8) {} #[route(POST, uri = \"/\")] fn save() {} ",
        "",
        &[
            (
                r#"#[launch] fn rocket() -> _ { rocket::build().mount("/api", routes![load, save]).attach(cors) } fn main() {}"#,
                &["GET /api/a load [cors]", "POST /api save [cors]"],
            ),
            (
                r#"rocket::build().mount("/", routes![load]).mount(BASE, routes![save]).launch().await;"#,
                &["GET /a load", "POST {?} save"],
            ),
        ],
    );
}

#[test]
fn warp() {
    each_has(
        "use warp::Filter; async fn load() {} async fn save(u: User, b: Bytes) {} fn login() -> impl Filter { warp::header(\"a\").and_then(check) } ",
        "",
        &[(
            r#"let a = warp::path!("a" / u32).and(warp::get()).and_then(load); let b = warp::path("b").and(warp::post()).and(login()).and(warp::body::bytes()).and_then(save);
               warp::serve(a.or(b).with(cors)).run(addr).await;"#,
            &["GET /a/{} load [cors]", "POST /b save [login(), cors]"],
        )],
    );
}

#[test]
fn addresses_from_other_places() {
    axum(&[
        (
            r#"const API: &str = "/api"; fn api(prefix: &'static str) -> Router { Router::new().route(&format!("{prefix}/a"), get(load)) } fn main() { axum::serve(l, api(API)); }"#,
            &["GET /api/a load"],
        ),
        (
            r#"let base = settings.base(); let app = Router::new().nest(&base, Router::new().route("/a", get(load)));"#,
            &["GET {?}/a load"],
        ),
        (
            r#"let app = Router::new().route(concat!("/a", "/b"), get(load)).route(&("/c".to_owned() + "/d"), get(save));"#,
            &["GET /a/b load", "GET /c/d save"],
        ),
    ]);
}

/// A router can also leave the program before it is served.
#[test]
fn routers_that_we_lose() {
    axum(&[
        (
            r#"let app = Router::new().route("/a", get(load)).layer(auth); docs::keep(app.clone());"#,
            &["GET /a load [auth]"],
        ),
        // Without the layer, that is something else.
        (
            r#"let app = Router::new().route("/a", get(load)); docs::keep(app.clone()); let app = app.layer(auth);"#,
            &[
                "GET /a load [?docs::keep(app.clone())] !",
                "GET /a load [auth]",
            ],
        ),
        (
            r#"let app = Router::new().route("/a", get(load)); println!("{:?}", app); check(&app);"#,
            &["GET /a load"],
        ),
        (
            r#"#[cfg(a)] let mut app = Router::new().route("/a", get(load)); #[cfg(not(a))] let mut app = Router::new().route("/b", get(save));
               if x { app = app.merge(other()); } app = app.layer(auth);"#,
            &[
                "GET /a load [auth]",
                "GET /b save [auth]",
                "? {?} other()? [auth]",
            ],
        ),
        (
            r#"let mut app = Router::new(); for (path, one) in all { app = app.route(path, get(load)); app = app.nest("/x", app.clone()); }"#,
            &["GET {?} load"],
        ),
    ]);
}

#[test]
fn salvo_and_poem() {
    each_has(
        "use salvo::prelude::*; #[handler] async fn load() {} #[handler] async fn save() {} #[handler] async fn auth() {} ",
        "",
        &[
            (
                r#"let router = Router::with_path("api").hoop(auth).push(Router::with_path("a").get(load).post(save)).push(Router::new().path("b").goal(load));
                   Server::new(acceptor).serve(router).await;"#,
                &[
                    "GET /api/a load [auth]",
                    "POST /api/a save [auth]",
                    "ANY /api/b load [auth]",
                ],
            ),
            (
                r#"let router = Router::with_hoop(auth).push(Router::with_path("a").delete(save)).get(load); let service = Service::new(router); Server::new(acceptor).serve(service).await;"#,
                &["DELETE /a save [auth]", "GET {?} load [auth]"],
            ),
        ],
    );
    each_has(
        "use poem::{*, listener::*}; #[handler] fn load() {} #[handler] fn save() {} ",
        "",
        &[(
            r#"let app = Route::new().at("/a", get(load).post(save)).nest("/b", Route::new().at("/c", load)).with(auth); Server::new(TcpListener::bind(a)).run(app).await;"#,
            &[
                "GET /a load [auth]",
                "POST /a save [auth]",
                "ANY /b/c load [auth]",
            ],
        )],
    );
}

/// Code that has the same words, but no server.
#[test]
fn other_code_has_no_endpoints() {
    axum(&[
        (
            r#"let x = cache.get(load); map.route(save); list.any(load); client.post(url);"#,
            &[],
        ),
        (
            r#"let x = sink.merge(load()); routes.push(save); builder.fallback(load);"#,
            &[],
        ),
        (
            r#"let x = "/a".to_owned(); headers.get("a"); table.at(load);"#,
            &[],
        ),
    ]);
}

#[test]
fn a_router_that_many_functions_build() {
    axum(&[
        (
            r#"fn add(app: Router) -> Router { app.route("/a", get(load)) } fn main() { let app = add(Router::new().layer(one)).layer(auth); axum::serve(l, app); }"#,
            &["GET /a load [auth]"],
        ),
        (
            r#"fn all() -> Vec<Router> { let mut all = Vec::new(); all.push(Router::new().route("/a", get(load))); all.extend(vec![Router::new().route("/b", get(save))]); all }
               fn main() { let mut app = Router::new(); for one in all() { app = app.merge(one); } axum::serve(l, app.layer(auth)); }"#,
            &["GET /a load [auth]", "GET /b save [auth]"],
        ),
        (
            r#"fn app(deep: u8) -> Router { if deep > 0 { return Router::new().nest("/x", app(deep - 1)); } Router::new().route("/a", get(load)) } fn main() { axum::serve(l, app(3)); }"#,
            &["GET {?} load"],
        ),
        (
            r#"struct Api; impl Api { fn routes() -> Router { Router::new().route("/a", get(Self::load)) } async fn load() {} } fn main() { axum::serve(l, Router::new().nest("/x", Api::routes())); }"#,
            &["GET /x/a Self::load"],
        ),
        (
            r#"fn main() { let make = || Router::new().route("/a", get(load)); let app = make().layer(auth); axum::serve(l, app); }"#,
            &["GET /a load [auth]"],
        ),
        (
            r#"fn main() { let app = match kind { Kind::A => Router::new().route("/a", get(load)), Kind::B => { let r = Router::new(); r.route("/b", get(save)) } }; axum::serve(l, app); }"#,
            &["GET /a load", "GET /b save"],
        ),
    ]);
}

/// 5,000 routes in one function, and layers that are around each other.
#[test]
fn large_routers() {
    let lines = "app = app.route(\"/a\", get(load));".repeat(2_000);
    let chain = ".route(\"/a\", get(load))".repeat(150);
    let config = "config.service(web::resource(\"/a\").to(load));".repeat(2_000);
    let deep = format!("{}x{}", "Router::new().merge(".repeat(150), ")".repeat(150));
    let layers = ".layer(auth)".repeat(150);
    let choices = "if x { app = app.route(\"/a\", get(load)); }".repeat(1_000);
    for (code, count) in [
        (
            format!("let mut app = Router::new(); {lines} axum::serve(l, app);"),
            2_000,
        ),
        (
            format!("let mut app = Router::new(); {choices} axum::serve(l, app);"),
            1_000,
        ),
        (
            format!("let app = Router::new(){chain}; axum::serve(l, app);"),
            150,
        ),
        (
            format!(
                "let app = Router::new().route(\"/a\", get(load)); axum::serve(l, app{layers});"
            ),
            1,
        ),
        (
            format!("let x = Router::new().route(\"/a\", get(load)); axum::serve(l, {deep});"),
            1,
        ),
    ] {
        let code = format!(
            "use axum::{{Router, routing::*}}; async fn load() {{}} fn main() {{ {code} }}"
        );
        let start = &code[80..160];
        assert_eq!(found(&[("src/main.rs", &code)]).len(), count, "{start}");
    }
    let code = format!(
        "use actix_web::web; async fn load() {{}} fn add(config: &mut web::ServiceConfig) {{ {config} }} fn main() {{ HttpServer::new(|| App::new().configure(add)); }}"
    );
    assert_eq!(found(&[("src/main.rs", &code)]).len(), 2_000);
}

#[test]
fn routers_in_a_struct() {
    axum(&[
        (
            r#"struct App { router: Router, port: u16 } impl App { fn new() -> Self { let router = Router::new().route("/a", get(load)); Self { router, port: 1 } }
               async fn run(self) { listen(self.port); axum::serve(l, self.router.layer(auth)).await } } fn main() { App::new().run(); }"#,
            &["GET /a load [auth]"],
        ),
        (
            r#"struct App { inner: Router } impl App { fn add(mut self, path: &str, one: MethodRouter) -> Self { self.inner = self.inner.route(path, one); self } }
               fn main() { let app = App { inner: Router::new() }.add("/a", get(load)).add("/b", post(save)); axum::serve(l, app.inner); }"#,
            &["GET /a load", "POST /b save"],
        ),
        (
            r#"struct App { api: Router, docs: Router } fn build() -> App { App { api: Router::new().route("/a", get(load)), docs: Router::new().route("/b", get(save)) } }
               fn main() { let App { api, docs } = build(); axum::serve(l, Router::new().nest("/api", api).nest("/docs", docs)); }"#,
            &["GET /api/a load", "GET /docs/b save"],
        ),
    ]);
}

#[test]
fn what_a_macro_or_trait_adds() {
    axum(&[
        (
            r#"macro_rules! make { ($name:ident) => { pub async fn $name() {} } } mod made { make!(list); make!(find); }
               fn main() { axum::serve(l, Router::new().route("/a", get(made::list))); }"#,
            &["GET /a made::list"],
        ),
        (
            r#"trait Protect { fn protect(self) -> Self; } impl Protect for Router { fn protect(self) -> Self { self.layer(auth) } }
               fn main() { axum::serve(l, unknown(Router::new().route("/a", get(load))).protect()); }"#,
            &["GET /a load [auth, ?unknown(Router::new().route(\"/a\", get(load)))]"],
        ),
    ]);
}

#[test]
fn routers_that_only_tests_use() {
    axum(&[
        (
            r#"fn all() -> Router { Router::new().route("/a", get(load)) } pub fn for_tests() -> Router { all() } fn main() { axum::serve(l, all().layer(auth)); }
               #[cfg(test)] mod tests { fn a() { super::for_tests(); } }"#,
            &["GET /a load [auth]"],
        ),
        (
            r#"pub fn all() -> Router { Router::new().route("/a", get(load)) } #[cfg(test)] mod tests { fn a() { axum::serve(l, super::all()); } }"#,
            &["GET /a load !"],
        ),
    ]);
}

/// We cannot follow them everywhere, but a rule has to see that there is something.
#[test]
fn own_types_around_a_router() {
    each_has(
        "use axum::Router; async fn load() {} async fn save() {} ",
        "",
        &[(
            r#"macro_rules! verb { ($name:ident) => { pub fn $name<H>(handler: H) -> Verb { Verb { inner: axum::routing::$name(handler) } } } } verb!(get); verb!(post);
               impl Gate { fn route(mut self, path: &str, verb: impl Into<Verb>) -> Self { let Verb { inner } = verb.into(); self.router = self.router.route(path, inner); self } }
               fn main() { let app = Gate::new().route("/a", get(load)).route("/b", post(save)); axum::serve(l, app.router); }"#,
            &["GET {?} load !", "POST {?} save !"],
        )],
    );
}
