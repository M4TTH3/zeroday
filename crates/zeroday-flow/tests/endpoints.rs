//! Which endpoints a web server has, with their addresses and what is around them.

mod support;

use support::work_time;
use zeroday_ast::{Place, Project};
use zeroday_flow::{Endpoint, find_endpoints};

fn project(files: &[(&str, &str)]) -> Project {
    let read =
        |&(path, code): &(&str, &str)| (path.to_owned(), zeroday_rust::read(code.to_owned()));
    Project::new(
        files.iter().map(read).collect(),
        Vec::new(),
        zeroday_libraries::known(),
    )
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
            // Some macros read the address from a file.
            (
                r#"#[get("ROUTES.users")] async fn all() {} fn main() {}"#,
                &["GET {?} async fn all() {} !"],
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
        &[
            (
                r#"let a = warp::path!("a" / u32).and(warp::get()).and_then(load); let b = warp::path("b").and(warp::post()).and(login()).and(warp::body::bytes()).and_then(save);
                   warp::serve(a.or(b).with(cors)).run(addr).await;"#,
                &["GET /a/{} load [cors]", "POST /b save [login(), cors]"],
            ),
            // Only one of the two answers.
            (
                r#"let app = warp::path("a").and_then(load).map(save); warp::serve(app).run(addr).await;"#,
                &["ANY /a save"],
            ),
        ],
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
            // A constant answers nothing.
            (
                r#"const KEY: u8 = 1; let router = Router::new().get(KEY); Server::new(acceptor).serve(router).await;"#,
                &[],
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
    let choices = "if x { app = app.route(\"/a\", get(load)).layer(auth); }".repeat(1_000);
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
        is_fast(&code, count);
    }
    let code = format!(
        "use actix_web::web; async fn load() {{}} fn add(config: &mut web::ServiceConfig) {{ {config} }} fn main() {{ HttpServer::new(|| App::new().configure(add)); }}"
    );
    is_fast(&code, 2_000);
}

/// Finds this many endpoints in a time that does not grow with the square of the code.
#[track_caller]
fn is_fast(code: &str, count: usize) {
    let time = work_time(|| assert_eq!(found(&[("src/main.rs", code)]).len(), count));
    assert!(time.as_secs() < 15, "{time:?}: {}", &code[80..160]);
}

/// Each address could have all layers that come later. If there are very many, we only keep some
/// of them, and stop to look at which one comes first.
#[test]
fn very_many_layers_that_are_not_sure() {
    let unsure = |count: usize| -> Vec<usize> {
        let choices = "if x { app = app.route(\"/a\", get(load)).layer(auth); }".repeat(count);
        let code = format!(
            "use axum::{{Router, routing::*}}; async fn load() {{}}
             fn main() {{ let mut app = Router::new(); {choices} axum::serve(l, app); }}"
        );
        let found = found(&[("src/main.rs", &code)]);
        assert!(found.iter().all(|one| one.contains("[auth")), "{found:?}");
        found
            .iter()
            .map(|one| one.matches("?auth").count())
            .collect()
    };
    assert_eq!(unsure(4), [3, 2, 1, 0]);
    let many = unsure(300);
    assert_eq!(many.len(), 300);
    assert!(many.iter().all(|&count| count <= 100), "{many:?}");
}

/// Each one goes through all functions that a macro can make.
#[test]
fn many_functions_of_a_macro() {
    let each = |line: fn(usize) -> String| (0..3_000).map(line).collect::<String>();
    let made = each(|n| format!("make!(load{n}); "));
    let lines = each(|n| format!("config.service(web::resource(\"/{n}\").to(load{n})); "));
    let code = format!(
        "use actix_web::web; macro_rules! make {{ ($name:ident) => {{ async fn $name() {{}} }} }} {made}
        fn add(config: &mut web::ServiceConfig) {{ {lines} }} fn main() {{ HttpServer::new(|| App::new().configure(add)); }}"
    );
    is_fast(&code, 3_000);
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

/// What comes from a function's input can already have an address and layers.
#[test]
fn a_router_as_an_input() {
    each_has(
        "use actix_web::{web, App, HttpServer, Scope}; async fn load() {} async fn save() {} ",
        "",
        &[
            (
                r#"fn users(s: Scope) -> Scope { s.route("/list", web::post().to(load)) }
                   fn main() { HttpServer::new(|| App::new().service(users(web::scope("/users"))).service(users(web::scope("/admin").wrap(auth)))); }"#,
                &["POST /admin/list load [auth]", "POST /users/list load"],
            ),
            (
                r#"fn more(s: Scope) -> Scope { s.service(web::resource("/a").to(load)) } fn all(s: Scope) -> Scope { more(s.wrap(log)).service(web::resource("/b").to(save)) }
                   fn main() { HttpServer::new(|| App::new().service(all(web::scope("/api").wrap(auth)))); }"#,
                &["ANY /api/a load [log, auth]", "ANY /api/b save [log, auth]"],
            ),
            (
                r#"fn users(s: Scope) -> Scope { s.route("/list", web::post().to(load)) }
                   fn main() { HttpServer::new(|| App::new().service(users(lib::scope()))); }"#,
                &["POST {?}/list load"],
            ),
            (
                r#"pub fn users(s: Scope) -> Scope { s.route("/list", web::post().to(load)) } fn main() {}"#,
                &["POST {?}/list load [?s: Scope] !"],
            ),
            (
                r#"fn users(s: Scope) -> Scope { web::scope("/out").service(s.route("/list", web::post().to(load))) }
                   fn main() { HttpServer::new(|| App::new().service(users(web::scope("/in")))); }"#,
                &["POST /out/{?}/list load [?s: Scope]"],
            ),
            (
                r#"fn main() { HttpServer::new(|| App::new().service(Some(web::scope("/a")).map(|s| s.route("/b", web::get().to(load))).unwrap())); }"#,
                &["GET /a/b load"],
            ),
            // Here, the address is already there.
            (
                r#"fn more(c: &mut web::ServiceConfig) { c.route("/a", web::get().to(load)); }
                   fn main() { HttpServer::new(|| App::new().service(web::scope("/x").configure(more).configure(|c| { c.route("/b", web::get().to(save)); }))); }"#,
                &["GET /x/a load", "GET /x/b save"],
            ),
        ],
    );
    each_has(
        "use salvo::prelude::*; #[handler] async fn load() {} #[handler] async fn auth() {} ",
        "",
        &[
            (
                r#"fn add(r: Router) -> Router { r.push(Router::with_path("a").post(load)) }
                   fn main() { let router = Router::new().push(add(Router::with_path("api").hoop(auth))).push(add(Router::with_path("open"))); Server::new(x).serve(router).await; }"#,
                &["POST /api/a load [auth]", "POST /open/a load"],
            ),
            (
                r#"fn add(r: &mut Router) { r.push(Router::with_path("a").post(load)); }
                   fn main() { let mut router = Router::with_path("api").hoop(auth); add(&mut router); Server::new(x).serve(router).await; }"#,
                &["POST /api/a load [auth]"],
            ),
        ],
    );
    axum(&[
        (
            r#"fn add(app: Router) -> Router { app.route("/a", get(load)) } pub fn unused(app: Router) -> Router { app.route("/b", get(save)) }
               fn main() { axum::serve(l, Router::new().nest("/api", add(Router::new())).layer(auth)); }"#,
            &["GET /api/a load [auth]", "GET /b save !"],
        ),
        (
            r#"let all = vec![Router::new().route("/a", get(load))]; let app = all.into_iter().fold(Router::new(), |all, one| all.merge(one)).nest("/b", lib::app().route("/c", get(save)));"#,
            &["GET /a load", "GET /b/c save"],
        ),
    ]);
}

#[test]
fn addresses_that_we_do_not_know() {
    each_has(
        "use actix_web::{web, App, HttpServer, Scope}; async fn load() {} async fn save() {} ",
        "HttpServer::new(|| app);",
        &[
            (
                r#"fn base(v2: bool) -> Scope { if v2 { return web::scope("/v2").wrap(auth); } web::scope("/v1") }
                   fn main() { HttpServer::new(|| App::new().service(base(x).service(web::resource("/a").to(load)))); }"#,
                &["ANY /v1/a load", "ANY /v2/a load [auth]"],
            ),
            (
                r#"let app = App::new().service(other::scope_of("/k").route("/b", web::get().to(load))).service(web::scope("/c").service(lib::routes()));"#,
                &["GET {?}/b load", "? /c/{?} lib::routes()?"],
            ),
            (
                r#"let scope = if x { web::scope("/a").wrap(auth) } else { web::scope("/b") }; let app = App::new().service(scope.route("/c", web::get().to(load)));"#,
                &["GET /a/c load [auth]", "GET /b/c load"],
            ),
            (
                r#"let app = App::new().route("/a", web::route().guard(guard::Get()).to(load)).service(web::scope("/b").guard(guard::Post()).default_service(web::to(save)));"#,
                &[
                    "GET /a load [guard::Get()]",
                    "POST /b/* save [guard::Post()]",
                ],
            ),
        ],
    );
    axum(&[
        (
            r#"let app = Router::new().nest("/api", Router::new().typed_post(save)).nest("/v2", Mine::new().add("/x", get(load)).build()).nest("/v3", Router::new().merge(lib::router()));"#,
            &[
                "POST /api/{?} save",
                "GET /v2/{?} load [?Mine::new().add(\"/x\", get(load)).build()]",
                "? /v3/{?} lib::router()?",
            ],
        ),
        (
            r#"let app = Router::new().merge(lib::Routes::new().route("/x", get(load)));"#,
            &["GET {?}/x load"],
        ),
        // Not a router, so it can be at any address in there.
        (
            r#"let app = Router::new().nest("/api", get(load));"#,
            &["GET /api/{?} load"],
        ),
        // An own type around a router has the address of the router.
        (
            r#"let two = Gate::of(Router::new().route("/c", get(save))).route("/b", post(save)); let app = two.router; }
               impl Gate { fn of(router: Router) -> Self { Self { list: Vec::new(), router } } fn route(mut self, path: &str, m: MethodRouter) -> Self { self.router = self.router.route(path, m); self } } fn b() {"#,
            &["GET /c save !", "POST /b save !"],
        ),
        // Who gets no address does not get here.
        (
            r#"let app = Router::new().route(path(x), get(load)).route(other(x), get(save)).route(third(x), get(auth)); }
               fn path(x: Option<u8>) -> &'static str { match x { Some(_) => "/a", None => panic!("no") } }
               fn other(x: Option<u8>) -> &'static str { match x { Some(_) => "/b", None => std::process::exit(1) } }
               fn third(x: Option<u8>) -> &'static str { if x.is_none() { stop() } else { "/c" } } fn stop() -> ! { loop {} } fn b() {"#,
            &["GET /a load !", "GET /b save !", "GET /c auth !"],
        ),
        // One for each build.
        (
            r#"#[cfg(unix)] let p = "/a"; #[cfg(windows)] let p = "/b"; let app = Router::new().route(p, get(load));"#,
            &["GET /a load", "GET /b load"],
        ),
        (
            r#"let app = Router::new().route("/a", get(load)); #[cfg(unix)] let app = app.layer(auth); let app = app.route("/b", get(save));"#,
            &["GET /a load [?auth]", "GET /b save"],
        ),
        (
            r#"let app = Router::new(); #[cfg(unix)] let one = "/a"; #[cfg(unix)] let run = load; #[cfg(windows)] let run = save; #[cfg(windows)] let one = lib::path(); let app = app.route(one, get(run));"#,
            &["GET /a run", "GET {?} run"],
        ),
        // One module has the function of a macro, and the other one does not.
        (
            r#"let app = Router::new().route("/a", get(first::open)).route("/b", get(third::open)); }
               macro_rules! make { ($name:ident) => { pub async fn $name() {} pub async fn all() {} } }
               mod first { make!(open); } mod third { pub fn other() {} } fn b() {"#,
            &["GET /a first::open !", "GET /b third::open? !"],
        ),
        // This `get` sends a request to the router.
        (
            r#"let api = Api { router: Router::new().route("/a", get(load)) }; api.get("/a", id); let app = api.router; }
               struct Api { router: Router } impl Api { fn get(&self, path: &str, id: Uuid) -> Answer { self.router.clone().oneshot(request(path, id)) } } fn b() {"#,
            &["GET /a load !"],
        ),
        (
            r#"let a = Repo { r: Router::new().route("/x", get(load)) }; a.get("7", load); let app = a.r; }
               struct Repo { r: Router } impl Repo { fn get(&self, id: &str, f: F) -> u8 { 1 } } fn b() {"#,
            &["GET /x load !"],
        ),
        (
            r#"let a = Repo { r: Router::new().route("/x", get(load)) }; Repo::get(&a, "7", load); let app = a.r; }
               struct Repo { r: Router } impl Repo { fn get(&self, id: &str, f: F) -> u8 { 1 } } fn b() {"#,
            &["GET /x load !"],
        ),
        // A trait can add such a method to the router of axum.
        (
            r#"let app = Router::new().get("/a", load).get("/b", save).layer(auth); }
               trait Verbs { fn get<H>(self, p: &str, h: H) -> Self; } impl Verbs for Router { fn get<H>(self, p: &str, h: H) -> Self { self.route(p, routing::get(h)) } } fn b() {"#,
            &["GET /a load [auth] !", "GET /b save [auth] !"],
        ),
        (
            r#"let mut app = Router::new(); app.get("/a", load); app.get(other(), save); app.get("/c", 7); }
               struct Router { all: Vec<(String, H)> } impl Router { fn new() -> Self { Self { all: vec![] } } fn get<H>(&mut self, p: &str, h: H) { self.all.push((p.to_owned(), h)); } } fn b() {"#,
            &[r#"GET /a load [?app.get("/a", load)] !"#],
        ),
        // This one adds to it.
        (
            r#"let a = Repo { r: Router::new().route("/x", get(load)) }; let app = a.get("/y", save).r; }
               struct Repo { r: Router } impl Repo { fn get<H>(mut self, n: &str, h: H) -> Self { self.r = self.r.route(n, get(h)); self } } fn b() {"#,
            &["GET /x load !", "GET /y save !"],
        ),
        // What is in a fallback looks at the whole address.
        (
            r#"let files = tower_http::services::ServeDir::new("x").fallback(any(load)); let app = Router::new().fallback_service(files);"#,
            &["ANY /* load"],
        ),
        (
            r#"let app = Router::new().fallback_service(Router::new().route("/b", get(save)));"#,
            &["GET /b save"],
        ),
        // The router was there before.
        (
            r#"let mut s = State::new(); s.private = s.private.route("/q", post(save)); let app = s.private.layer(auth);"#,
            &["POST /q save [auth]"],
        ),
        // The answer in a test has headers.
        (
            r#"let app = Router::new().route("/a", get(load)); let response = app.oneshot(request).await.unwrap(); response.headers().get(header::LOCATION);"#,
            &["GET /a load"],
        ),
    ]);
}

/// A trait can give the router of axum such a method. What it does is in its body.
#[test]
fn own_methods_that_add_a_route() {
    let has = |body: &str, app: &str, wanted: &[&str]| {
        let code = format!(
            "let app = Router::new(){app}; }}
            trait Verbs {{ fn post<H>(self, path: &str, run: H) -> Self; }}
            impl Verbs for Router {{ fn post<H>(self, path: &str, run: H) -> Self {{ {body} }} }} fn b() {{"
        );
        axum(&[(&code, wanted)]);
    };
    let two = r#".post("/a", load).post("/b", save)"#;
    for (body, wanted) in [
        (
            "self.route(path, routing::post(run))",
            ["POST /a load !", "POST /b save !"],
        ),
        (
            r#"self.route(&format!("/api{path}"), routing::post(run))"#,
            ["POST /api/a load !", "POST /api/b save !"],
        ),
        (
            r#"self.nest("/v1", Router::new().route(path, routing::post(run)))"#,
            ["POST /v1/a load !", "POST /v1/b save !"],
        ),
        (
            "self.route(&with_slash(path), routing::post(run))",
            ["POST {?} load !", "POST {?} save !"],
        ),
        // A login in there counts.
        (
            "self.route(path, routing::post(run).layer(auth))",
            ["POST /a load [auth] !", "POST /b save [auth] !"],
        ),
        (
            "self.route(path, routing::post(run.layer(auth)))",
            ["POST /a load [auth] !", "POST /b save [auth] !"],
        ),
        (
            "let one = routing::post(run).layer(auth); self.route(path, one)",
            ["POST /a load [auth] !", "POST /b save [auth] !"],
        ),
        // This one is also around the routes from before.
        (
            "self.route(path, routing::post(run)).layer(auth)",
            ["POST /a load [auth, auth] !", "POST /b save [auth] !"],
        ),
    ] {
        has(body, two, &wanted);
    }
    let layered = "self.route(path, routing::post(run)).layer(auth)";
    has(
        layered,
        r#".route("/x", get(load)).post("/b", save)"#,
        &["GET /x load [auth] !", "POST /b save [auth] !"],
    );
    has(
        layered,
        r#".post("/a", load.layer(log))"#,
        &["POST /a load.layer(log) [log, auth] !"],
    );
    let sometimes = "let one = match open() { true => routing::post(run), false => routing::post(run).layer(auth) }; self.route(path, one)";
    has(
        sometimes,
        r#".post("/a", load)"#,
        &["POST /a load !", "POST /a load [auth] !"],
    );
    // It does not add anything.
    has("self", two, &[]);
    has("self.0.send(path, run); self", two, &[]);
    // This is a client from a library.
    let client = r#"; let c = reqwest::Client::new(); c.post("/a", load); other.post("/b", save)"#;
    let nobody = &["POST {?} run? !"];
    has("self.route(path, routing::post(run))", client, nobody);
    let client = r#"; } fn f(c: reqwest::Client) { c.post("/a", load);"#;
    has("self.route(path, routing::post(run))", client, nobody);
    let typed = r#"; } fn f(r: Router) { axum::serve(l, r.post("/a", load));"#;
    has(
        "self.route(path, routing::post(run))",
        typed,
        &["POST /a load"],
    );
    // We do not know the type of a field, so this says that something was not read.
    let field = r#"; } fn f(s: S) { axum::serve(l, s.r.post("/a", load));"#;
    has(
        "self.route(path, routing::post(run).layer(auth))",
        field,
        &[
            r#"POST {?} load [?s.r.post("/a", load)]"#,
            "POST /a run? [auth]",
        ],
    );
    // We do not know which of the two it is.
    let both = "}
        } trait More { fn post<H>(self, path: &str, run: H) -> Self; }
        impl More for Router { fn post<H>(self, path: &str, run: H) -> Self { self.layer(auth)";
    has(
        both,
        r#".post("/a", load)"#,
        &[r#"POST {?} load [?Router::new().post("/a", load)] !"#],
    );
}

/// A closure that runs the function is what answers. The docs say so.
#[test]
fn own_functions_with_a_closure() {
    axum(&[(
        r#"let app = Router::new().route("/a", read(load)); }
        fn read<H>(run: H) -> MethodRouter { get(move |r| run(r)) } fn b() {"#,
        &["GET /a move |r| run(r) !"],
    )]);
}

/// The same for a name that no library has.
#[test]
fn own_methods_with_any_name() {
    let has = |body: &str, app: &str, wanted: &[&str]| {
        let code = format!(
            "let app = Router::new(){app}; }}
            trait Open {{ fn open<H>(self, path: &str, run: H) -> Self; }}
            impl Open for Router {{ fn open<H>(self, path: &str, run: H) -> Self {{ {body} }} }} fn b() {{"
        );
        axum(&[(&code, wanted)]);
    };
    let plain = "self.route(path, get(run))";
    let two = r#".open("/a", load).open("/b", save)"#;
    has(plain, two, &["GET /a load !", "GET /b save !"]);
    has(
        plain,
        r#".nest("/v1", Router::new().open("/a", load))"#,
        &["GET /v1/a load !"],
    );
    has(
        "self.route(path, get(run).layer(auth))",
        two,
        &["GET /a load [auth] !", "GET /b save [auth] !"],
    );
    has(
        plain,
        r#"; let app = app.open("/a", load); let app = app.route("/b", get(save))"#,
        &["GET /a load !", "GET /b save !"],
    );
    has(
        plain,
        r#"; } fn f(r: Router) { axum::serve(l, r.open("/a", load));"#,
        &["GET /a load"],
    );
    // A file is no router, so nobody calls this one.
    let nobody = &["GET {?} run? !"];
    has(
        plain,
        r#"; let f = lib::File::new(); f.open("/a", load)"#,
        nobody,
    );
    has(
        plain,
        r#"; } fn f(f: lib::File) { f.open("/a", load);"#,
        nobody,
    );
    // This can be a router or not, so the function is not known.
    has(plain, r#"; other.open("/a", load)"#, &["GET /a run? !"]);
    has("self", two, &[]);
}

/// The router can also be an own type.
#[test]
fn own_routers() {
    let code = |body: &str| {
        format!(
            r#"let mut app = Own::new(); app.post("/a", load); app.post("7", save); app.post("/c", 7); }}
            struct Own {{ all: Vec<Route>, by: HashMap<String, H> }} struct Route(String, H);
            impl Own {{ fn new() -> Self {{ Self::default() }} fn post<H>(&mut self, path: &str, run: H) {{ {body} }}
                fn add<H>(&mut self, path: &str, run: H) {{ self.all.push(Route(path.into(), Box::new(run))); }}
                fn send<H>(&self, path: &str, run: H) {{ run(fetch(path)); }} }} fn b() {{"#
        )
    };
    for body in [
        "self.all.push(Route(path.to_owned(), Box::new(run)));",
        "self.by.insert(path.to_owned(), run);",
        "let route = Route(path.to_owned(), run); self.all.push(route);",
        "self.all.push(Route(path.to_owned(), Box::new(move |request| run(request))));",
        "self.add(path, run);",
    ] {
        let wanted = r#"POST /a load [?app.post("/a", load)] !"#;
        axum(&[(&code(body), &[wanted])]);
    }
    // A client gives what it got to the function.
    for body in [
        "self.0.send(path, run);",
        "self.send(path, run);",
        "let answer = fetch(path); run(answer);",
        "self.sent.push(path.to_owned()); run(fetch(path));",
        "",
    ] {
        axum(&[(&code(body), &[])]);
    }
}

#[test]
fn both_sides_of_a_filter() {
    each_has(
        "use warp::Filter; async fn load() {} async fn save() {} fn auth() -> impl Filter { warp::header(\"a\").and_then(check) } fn with_db(db: Db) -> impl Filter { warp::any().map(move || db.clone()) } ",
        "",
        &[
            (
                r#"let one = warp::path("admin").and(auth()).or(warp::path("open")).unify().and(warp::post()).and_then(save); warp::serve(one).run(x).await;"#,
                &["POST /admin save [auth()]", "POST /open save"],
            ),
            (
                r#"fn api(base: BoxedFilter<()>) -> impl Filter { base.clone().and(warp::path("x")).and(warp::get()).and_then(load).or(base.and(warp::path("y")).and(warp::post()).and_then(save)) }
                   fn main() { let base = warp::path("api").and(auth()).boxed(); warp::serve(api(base)).run(x); }"#,
                &["GET /api/x load [auth()]", "POST /api/y save [auth()]"],
            ),
            (
                r#"let gets = warp::get().and(warp::path("a").and_then(load).or(warp::path("b").and_then(save))); warp::serve(gets.or(warp::path::end().map(|| "root")).or(warp::any().map(|| "rest"))).run(x);"#,
                &[
                    "GET /a load",
                    "GET /b save",
                    "ANY / || \"root\"",
                    "ANY {?} || \"rest\"",
                ],
            ),
            (
                r#"let files = warp::path("static").and(auth()).and(warp::fs::dir("public")); let index = warp::path::end().and(warp::fs::file("a.html")); warp::serve(files.or(index).or(warp::fs::dir("x"))).run(x);"#,
                &[
                    "GET /static/* warp::fs::dir(\"public\")? [auth()]",
                    "GET / warp::fs::file(\"a.html\")?",
                    "GET /* warp::fs::dir(\"x\")?",
                ],
            ),
            // A value for the code that answers is no endpoint.
            (
                r#"let base = warp::path("a").and(with_db(db)); let one = base.clone().and(warp::any().map(move || cache.clone())).and_then(save); warp::serve(one).run(x);"#,
                &["ANY /a save [warp::any().map(move || cache.clone()), with_db(db)]"],
            ),
        ],
    );
}

/// A function that only gives its input to `get` is like that `get`.
#[test]
fn own_functions_around_a_verb() {
    let read = "fn read<H: Handler<T, ()>, T: 'static>(run: H) -> MethodRouter { get(run) }";
    let one = r#"Router::new().route("/a/{id}", read(load))"#;
    let two = r#"Router::new().route("/a", read(load)).route("/b", read(save).layer(auth))"#;
    let own = "mod web { pub fn get<H>(run: H) -> MethodRouter { axum::routing::get(run) } }";
    let cases: [(&str, &str, &[&str]); 17] = [
        (read, one, &["GET /a/{id} load"]),
        (read, two, &["GET /a load", "GET /b save [auth]"]),
        (
            read,
            r#"Router::new().route("/a", read(|| async { "x" }))"#,
            &[r#"GET /a || async { "x" }"#],
        ),
        (
            read,
            r#"Router::new().route("/a", read(load.layer(auth))).route("/b", read(other::run))"#,
            &["GET /a load.layer(auth) [auth]", "GET /b other::run?"],
        ),
        // The same name as the one of axum.
        (
            own,
            r#"Router::new().route("/a", web::get(load))"#,
            &["GET /a load"],
        ),
        (
            "mod web { pub fn get<H>(run: H) -> MethodRouter { axum::routing::post(run).layer(crate::auth) } }",
            r#"Router::new().route("/a", web::get(load))"#,
            &["POST /a load [crate::auth]"],
        ),
        // That `get` is only a word for the attribute.
        (
            "use web::get; mod web { pub fn get<H>(run: H) -> MethodRouter { axum::routing::get(run) } }
            #[utoipa::path(get, path = \"/x\")] fn other() {}",
            r#"Router::new().route("/a", get(load))"#,
            &["GET /a load"],
        ),
        // What it puts around the function counts too, and only there.
        (
            "fn read<H>(run: H) -> MethodRouter { get(run).layer(auth) }",
            r#"Router::new().route("/a", read(load)).route("/b", get(save))"#,
            &["GET /a load [auth]", "GET /b save"],
        ),
        (
            "fn read<H>(run: H, open: bool) -> MethodRouter { if open { get(run) } else { get(run).layer(auth) } }",
            r#"Router::new().route("/a", read(load, x))"#,
            &["GET /a load", "GET /a load [auth]"],
        ),
        (
            "fn both<H, G>(one: H, two: G) -> MethodRouter { get(one).post(two) }",
            r#"Router::new().route("/a", both(load, save))"#,
            &["GET /a load", "POST /a save"],
        ),
        // One calls the other one.
        (
            "fn read<H>(run: H) -> MethodRouter { inner(run) } fn inner<H>(run: H) -> MethodRouter { get(run) }",
            r#"Router::new().route("/a", read(load)).route("/b", inner(save))"#,
            &["GET /a load", "GET /b save"],
        ),
        (
            "fn read<H>(run: H) -> MethodRouter { if x() { read(run) } else { get(run) } }",
            r#"Router::new().route("/a", read(load))"#,
            &["GET /a load"],
        ),
        // It remembers something else too.
        (
            "struct Verb { name: &'static str, inner: MethodRouter }
             fn read<H>(run: H) -> Verb { Verb { name: \"GET\", inner: get(run) } }",
            r#"Router::new().route("/a", read(load).inner)"#,
            &["GET /a load"],
        ),
        // A function that adds it to a router.
        (
            "fn add<H>(app: Router, path: &str, run: H) -> Router { app.route(path, post(run)) }",
            r#"add(add(Router::new(), "/a", load), "/b", save)"#,
            &["POST /a load", "POST /b save"],
        ),
        (
            "macro_rules! verb { ($name:ident, $axum:ident) => {
                 fn $name<H>(run: H) -> MethodRouter { axum::routing::$axum(run) } } }
             verb!(read, get); verb!(write, post);",
            r#"Router::new().route("/a", read(load)).route("/b", write(save))"#,
            &["? /a load", "? /b save"],
        ),
        // Nobody knows which one that is.
        (
            read,
            r#"all().map(read).fold(Router::new(), |app, one| app.route("/a", one))"#,
            &["GET /a run?"],
        ),
        // It does nothing with it.
        (
            "fn read<H>(run: H) -> MethodRouter { get(save) }",
            r#"Router::new().route("/a", read(load))"#,
            &["GET /a save"],
        ),
    ];
    for (own, app, wanted) in cases {
        let code = format!(
            "{own} async fn main() {{ let app = {app}; axum::serve(listener, app).await.unwrap(); }}"
        );
        axum(&[(&code, wanted)]);
    }
}

/// Without the type, nobody knows which `close` this is, and only one of them asks for a login.
#[test]
fn own_methods_of_two_types_with_a_router() {
    let code = |own: &str| {
        format!(
            "async fn load() {{}} fn same<T>(x: T) -> T {{ x }}
            struct Two {{ router: Router }}
            impl Two {{ fn close(self) -> Router {{ self.router.layer(auth) }} }}
            struct One {{ router: Router }} impl One {{ {own} }}
            async fn main() {{
                let one = same(One {{ router: Router::new().route(\"/a\", get(load)) }});
                axum::serve(listener, one.close()).await.unwrap(); }}"
        )
    };
    let found = |own: &str| found(&[("src/main.rs", &code(own))]);
    assert_eq!(
        found("fn close(self) -> Router { self.router }"),
        ["GET /a load !"]
    );
    assert_eq!(found(""), ["GET /a load [auth]"]);
}

/// The project has its own types around the routers, and remembers more in there.
#[test]
fn own_verbs_with_a_policy() {
    let has = |verbs: &str, route: &str, routes: &str, wanted: &[&str]| {
        let code = format!(
            "use axum::{{Router, routing::MethodRouter}}; async fn load() {{}} async fn save() {{}}
            struct Verb {{ name: Option<&'static str>, inner: MethodRouter, all: Vec<u8> }}
            impl Verb {{ fn policy(mut self, x: u8) -> Self {{ self.all = vec![x]; self }}
                fn layer<L>(self, layer: L) -> Self {{ Verb {{ name: self.name, inner: self.inner.layer(layer), all: self.all }} }} }}
            impl From<MethodRouter> for Verb {{ fn from(inner: MethodRouter) -> Self {{ Verb {{ name: None, inner, all: Vec::new() }} }} }}
            impl From<u8> for Verb {{ fn from(x: u8) -> Self {{ todo!() }} }}
            {verbs}
            struct Gate {{ router: Router, seen: Vec<u8> }}
            impl Gate {{ fn new() -> Self {{ Self {{ router: Router::new(), seen: Vec::new() }} }}
                fn policy(mut self, x: u8) -> Self {{ self.seen.push(x); self }}
                fn route(mut self, path: &'static str, verb: impl Into<Verb>) -> Self {{ {route} self }}
                fn finish(self) -> (Router, Vec<u8>) {{ (self.router, self.seen) }} }}
            async fn main() {{ let (app, seen) = Gate::new(){routes}.finish(); axum::serve(listener, app).await.unwrap(); }}"
        );
        assert_eq!(found(&[("src/main.rs", &code)]), wanted, "{code}");
    };
    let plain = |name: &str| {
        format!(
            "fn {name}<H>(run: H) -> Verb {{ Verb {{ name: Some(\"x\"), inner: axum::routing::{name}(run), all: Vec::new() }} }}"
        )
    };
    let plain = plain("get") + &plain("post");
    let made = "macro_rules! verb { ($name:ident, $axum:ident, $text:literal) => { fn $name<H>(run: H) -> Verb {
            Verb { name: Some($text), inner: axum::routing::$axum(run), all: Vec::new() } } } }
        verb!(get, get, \"GET\"); verb!(post, post, \"POST\");";
    for verbs in [&plain, made] {
        for route in [
            "self.router = self.router.route(path, verb.into().inner);",
            "let Verb { name, inner, all } = verb.into(); self.router = self.router.route(path, inner);",
        ] {
            has(
                verbs,
                route,
                r#".route("/a", get(load)).route("/b", post(save).policy(1)).policy(2)"#,
                &["GET /a load", "POST /b save"],
            );
            has(
                verbs,
                route,
                r#".route("/a", get(load).policy(1).layer(auth)).route("/b", post(save))"#,
                &["GET /a load [layer]", "POST /b save"],
            );
        }
    }
    // One of the library is still fine.
    has(
        "",
        "self.router = self.router.route(path, verb.into().inner);",
        r#".route("/a", axum::routing::get(load))"#,
        &["GET /a load"],
    );
}
