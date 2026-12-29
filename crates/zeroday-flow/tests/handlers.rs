//! Checks code as people write it with real web frameworks and databases.

mod support;

use support::{all_are_found, look, none_are_found, sql};
use zeroday_flow::{Taint, call, web_request_params};

#[test]
fn bodies_of_requests() {
    all_are_found(&[
        "#[post(\"/\")] async fn echo(body: String) { sqlx::query(&body); }",
        "fn app() { Router::new().route(\"/\", post(|body: String| async move { sqlx::query(&body); })); }",
        "fn app(c: C) { c.route(\"/\", web::post().to(|body: String| async move { sqlx::query(&body); })); }",
        "use actix_web_actors::ws; fn handle(msg: Result<ws::Message, E>) { sqlx::query(&msg?); }",
        "fn guard(req: ServiceRequest) { sqlx::query(req.path()); }",
        "fn app() { Router::new().route(\"/\", post(save)); } fn save(b: Option<String>) { sqlx::query(&b?); }",
        "fn app() { Router::new().route(\"/\", post(save)); } fn save(b: Result<Bytes, E>) { sqlx::query(&b?); }",
    ]);
    none_are_found(&[
        // These are about a list.
        "fn f(l: Vec<S>) { l.iter().any(is_it); } fn is_it(s: String) { sqlx::query(&s); }",
        "fn f(l: L) { l.on(is_it); } fn is_it(s: &String) { sqlx::query(&s); }",
        // Not from a request.
        "#[inline] fn run(body: String) { sqlx::query(&body); }",
        // What the server keeps.
        "fn f(req: HttpRequest) { sqlx::query(req.app_data::<Config>().unwrap()); }",
        "use app::Message; fn f(msg: Message) { sqlx::query(&msg); }",
    ]);
}

#[test]
fn types_that_are_made_from_a_request() {
    let page = "struct Page { sort: String }
        impl<S> FromRequestParts<S> for Page { fn from_request_parts(p: &mut X) -> Self { go(p) } }";
    let with = |code: &str| look(&sql(), &format!("{page} {code}")).routes.len();
    assert_eq!(with("fn list(page: Page) { sqlx::query(&page.sort); }"), 1);
    assert_eq!(
        with("fn list(Page { sort }: Page) { sqlx::query(&sort); }"),
        1
    );
    // It is not a handler, and nobody calls it.
    assert_eq!(with("fn list(page: &Page) { sqlx::query(&page.sort); }"), 0);
    for list in [
        "fn list(page: Option<Page>) { sqlx::query(&page.unwrap().sort); }",
        "fn list(page: Result<Page, E>) { sqlx::query(&page?.sort); }",
    ] {
        assert_eq!(with(list), 1, "{list}");
    }
    all_are_found(&[
        "struct User { name: S } impl<'r> FromRequest<'r> for &'r User {} fn f(u: &User) { sqlx::query(&u.name); }",
        "struct Valid<T>(T); impl<T, S> FromRequest<S> for Valid<T> {} fn f(Valid(p): Valid<P>) { sqlx::query(&p.a); }",
        "#[derive(FromRequest)] struct Page { sort: S } fn f(page: Page) { sqlx::query(&page.sort); }",
        "#[derive(Clone, axum_extra::routing::TypedPath)] struct Page { sort: S } fn f(Page { sort }: Page) { sqlx::query(&sort); }",
        // The connection does not make the rest safe.
        "struct Ctx { db: sqlx::PgPool, sort: S } impl<S> FromRequestParts<S> for Ctx {} fn f(c: Ctx) { sqlx::query(&c.sort); }",
        "struct Page { sort: sqlx::types::Json<S> } impl<S> FromRequestParts<S> for Page {} fn f(p: Page) { sqlx::query(&p.sort); }",
        "#[derive(sqlx::FromRow)] struct User { name: S } impl<S> FromRequestParts<S> for User {} fn f(u: User) { sqlx::query(&u.name); }",
    ]);
    none_are_found(&[
        "#[derive(Clone)] struct Page { sort: S } fn f(page: Page) { sqlx::query(&page.sort); }",
        "struct Db(sqlx::PgConnection); impl<S> FromRequestParts<S> for Db {}
        fn list(db: Db) { let q = db.table(); sqlx::query(&q); }",
    ]);
}

#[test]
fn warp_filters() {
    let save = "async fn save(p: P, more: M) { sqlx::query(&p.name); }";
    let config = "async fn show(id: u32, c: C) { sqlx::query(&c.table); }";
    all_are_found(&[
        &format!(
            "fn app() {{ let api = warp::path(\"a\"); api.and(warp::body::json()).map(save); }} {save}"
        ),
        &format!(
            "fn base() -> F {{ warp::path(\"a\") }} fn app() {{ base().and(json()).and_then(save); }} {save}"
        ),
        &format!("fn app(x: F) {{ x.and(warp::body::json()).and_then(save); }} {save}"),
        &format!(
            "fn app() {{ warp::path(\"a\").and(json()).and(with_db()).map(save); }}
            fn with_db() -> F {{ warp::any().map(|| 1) }} {save}"
        ),
        "fn app() { warp::path(\"a\").map(fixed).and(json()).map(|a, b| sqlx::query(&b)); }",
        // `any` has no value of its own.
        "fn app() { warp::any().and(warp::body::json()).map(save); } fn save(p: P) { sqlx::query(&p.name); }",
        "fn app() { let all = warp::any(); all.and(json()).map(save); } fn save(p: P) { sqlx::query(&p.name); }",
        "fn app() { warp::path(\"a\").and(json()).and(warp::any()).and(with_db()).map(save); }
            fn with_db() -> F { warp::any().map(|| 1) }
            fn save(p: P, db: Db) { sqlx::query(&p.name); sqlx::query(&db.table); }",
        // Something else is added to `any`.
        "fn body() -> F { warp::any().and(warp::body::json()) } async fn save(p: P) { sqlx::query(&p.name); }
            fn app() { warp::path(\"a\").and(body()).and_then(save); }",
        &format!(
            "fn app() {{ let a = warp::path(\"a\").and(json()); let b = warp::path(\"b\").and(json());
            a.or(b).unify().and_then(save); }} {save}"
        ),
        "fn app() { warp::path(\"a\").and(json()).map(Arc::new).map(|p: Arc<P>| sqlx::query(&p.name)); }",
        "struct Form(P); fn app() { warp::path(\"a\").and(json()).map(Form).map(|p: Form| sqlx::query(&p.0)); }",
        "struct Arc { name: S } fn app() { warp::path(\"a\").and(json()).map(|p: Arc| sqlx::query(&p.name)); }",
        // The first `map` gives one value, and the visitor the rest.
        "fn app(db: Db) { warp::any().map(move || db.clone()).and(warp::path!(\"a\" / String)).and_then(show); }
            fn show(db: Db, name: String) { sqlx::query(&db.table); sqlx::query(&name); }",
        "fn app(db: Db) { with_db(db).and(warp::path!(\"a\" / String)).and_then(show); }
            fn with_db(db: Db) -> F { warp::any().map(move || db.clone()) }
            fn show(db: Db, name: String) { sqlx::query(&db.table); sqlx::query(&name); }",
        "fn app() { warp::path(\"a\").and(json()).and(with_db()).and(warp::post()).map(show); }
            fn with_db() -> F { warp::any().map(|| 1) } fn show(p: P) { sqlx::query(&p.name); }",
    ]);
    none_are_found(&[
        &format!(
            "fn app() {{ warp::path!(\"a\" / u32).and(with()).and_then(show); }}
            fn with() -> F {{ warp::any().map(|| config()) }} {config}"
        ),
        "fn app() { warp::path!(\"a\").and_then(go); } fn go(c: Arc<C>) { sqlx::query(&c.table); }",
        // What comes out of the first `map` is fixed.
        "fn app() { warp::path(\"a\").map(|| fixed()).map(|r: R| sqlx::query(&r.name)); }",
        &format!("fn app(list: L) {{ list.iter().map(save); }} {save}"),
    ]);
}

#[test]
fn rocket_paths_stay_inside() {
    let paths = Taint::new()
        .source(web_request_params())
        .sink(call("std::fs::File::open").arg(0));
    let count = |ty: &str| {
        let code = format!("#[get(\"/<file..>\")] fn f(file: {ty}) {{ File::open(&file); }}");
        look(&paths, &code).routes.len()
    };
    assert_eq!((count("PathBuf"), count("Segments")), (0, 1));
    let own =
        "struct PathBuf(String); #[get(\"/<file..>\")] fn f(file: PathBuf) { File::open(&file); }";
    assert_eq!(look(&paths, own).routes.len(), 1);
    // What is in the first file can lead to the second.
    let two = "fn f(Query(p): Query<P>) { let a = File::open(&p.name); File::open(&a.read()); }";
    assert_eq!(look(&paths, two).routes.len(), 2);
    // It can still be anything for a database.
    all_are_found(&["#[get(\"/<a..>\")] fn f(a: PathBuf) { sqlx::query(&a.to_string()); }"]);
}

#[test]
fn numbers_inside_other_types() {
    none_are_found(&[
        "fn f(Path((name, id)): Path<(String, i64)>) { sqlx::query(&format!(\"{id}\")); }",
        "fn f(path: web::Path<(u32, String)>) { let (id, name) = path.into_inner(); sqlx::query(&format!(\"{id}\")); }",
        "fn f(Path(both): Path<(u32, String)>) { sqlx::query(&both.0.to_string()); }",
        "struct Level(u8); fn f(Path(n): Path<Level>) { sqlx::query(&n.to_string()); }",
        "struct UserId(Uuid); fn f(Path(id): Path<UserId>) { sqlx::query(&format!(\"{id}\")); }",
        "struct Page { from: u32, to: Option<u32> } fn f(Query(p): Query<Page>) { sqlx::query(&format!(\"{p}\")); }",
    ]);
    all_are_found(&[
        "fn f(Path((name, id)): Path<(String, i64)>) { sqlx::query(&name); }",
        "fn f(Path(both): Path<(u32, String)>) { sqlx::query(&both.1); }",
        "struct Name(String); fn f(Path(n): Path<Name>) { sqlx::query(&format!(\"{n}\")); }",
        "enum Sort { Id(u32), By(String) } fn f(Path(s): Path<Sort>) { sqlx::query(&format!(\"{s}\")); }",
        // Many of those can be a text.
        "struct Letter(u8); fn f(Path(n): Path<Vec<Letter>>) { sqlx::query(&n.to_string()); }",
        // It contains itself.
        "struct Tree { left: Box<Tree> } fn f(Path(t): Path<Tree>) { sqlx::query(&t.to_string()); }",
    ]);
}

/// The ID of an issue has the entry in it, and the model sees it.
#[test]
fn the_entry_is_the_call_that_leads_to_the_sink() {
    let entries = |body: &str| {
        let code = format!(
            "fn f(Query(p): Query<P>) {{ {body} }}
            fn tidy(n: &str) -> S {{ n.trim().to_owned() }} fn load(n: &str) {{ sqlx::query(n); }}"
        );
        let tree = zeroday_rust::read(code.clone());
        let text = |place: zeroday_ast::Place| tree.text(tree.node(place.node).span).to_owned();
        let routes = look(&sql(), &code).routes.into_iter();
        let entries = routes.map(|route| route.entry.map(text));
        entries.collect::<Vec<_>>()
    };
    let load = |code: &str| Some(code.to_owned());
    // The data went through another function before that.
    let two = "let n = tidy(&p.name); load(&n.replace('/', \"\")); load(&n);";
    // The shorter way comes first.
    let expected = [load("load(&n)"), load("load(&n.replace('/', \"\"))")];
    assert_eq!(entries(two), expected);
    // What is around the call does not matter.
    assert_eq!(entries("let a = load(&p.name);"), [load("load(&p.name)")]);
    assert_eq!(entries("sqlx::query(&tidy(&p.name));"), [None]);
}

/// The program calls `log` itself, but with something that a server gave it.
#[test]
fn requests_from_a_server_that_we_do_not_know() {
    let log = "fn log(h: &HeaderMap) { sqlx::query(&h[\"id\"]); }";
    let with = |code: &str| format!("{log} {code}");
    all_are_found(&[
        &with("async fn f(mut c: C) { let (req, reply) = c.accept().await?; log(req.headers()); }"),
        &with(
            "async fn f(mut c: C) { while let Some(Ok(req)) = c.next().await { log(req.headers()); } }",
        ),
        &with(
            "fn f(c: C) { let r = read_request(c)?; log(&r.headers); } fn read_request(c: C) -> R { c.go() }",
        ),
        &with("fn f(s: &mut pingora::proxy::Session) { log(&s.req_header().headers); }"),
        &with("fn f(r: &tungstenite::handshake::server::Request) { log(r.headers()); }"),
        &with("fn f() { serve(service_fn(|req| async move { log(req.headers()).await })); }"),
        &with("fn f() { serve(|req| log(req.headers())); }"),
        // One of the calls is enough.
        &with("fn f(c: C) { log(&HeaderMap::new()); log(c.accept()?.headers()); }"),
        &with("fn f(s: S, c: C) { s.log(c.accept()?.headers()); }")
            .replace("fn log(", "impl S { fn log(&self, ")
            .replace("]); }", "]); } }"),
        // This does not make it one that the program sends.
        "fn log(h: &HeaderMap) { sqlx::query(&h[\"id\"]); log(h); }",
        "struct Full(S); fn log(r: http::Request<Full>) { sqlx::query(&r.body().0); }",
    ]);
    none_are_found(&[
        &with("fn f() { let mut h = HeaderMap::new(); log(&h); }"),
        &with("fn f(c: Client) { let r = c.request().build()?; log(r.headers()); }"),
        &with("fn f(c: Client) { let l = vec![HeaderMap::new()]; l.iter().for_each(|h| log(h)); }"),
        &with(
            "mod server { pub struct Config; } fn f(c: crate::server::Config) { log(&c.headers); }",
        ),
    ]);
}

/// `http` has the same type for a request that comes in and one that goes out.
#[test]
fn requests_that_the_program_sends() {
    let call = "fn start(r: R) { send(make(r)); }";
    for body in ["Bytes", "Vec<u8>", "String", "&'static str"] {
        let send = format!("fn send(r: &http::Request<{body}>) {{ sqlx::query(r.uri().path()); }}");
        none_are_found(&[&format!("{send} {call}")]);
        // Nobody calls these, so it is a framework that does.
        let test = format!("#[test] {call}");
        let router = "fn app(m: M) { m.insert(\"/\", send); }";
        all_are_found(&[
            &send,
            &format!("{send} {test}"),
            &format!("{send} {router}"),
            &format!("#[http_component] {send}"),
            // Somebody else calls these too.
            &format!("{send} {call} {router}"),
            &format!("#[get(\"/\")] {send} {call}"),
        ]);
    }
    none_are_found(&[
        "fn send(r: hyper::Request<http_body_util::Full<Bytes>>) { sqlx::query(r.uri().path()); }",
        "fn send(r: http::Request<reqwest::Body>) { sqlx::query(r.uri().path()); }",
        // What is in the brackets does not count alone either.
        "fn send(r: http::Request<axum::body::Bytes>) { sqlx::query(r.uri().path()); } fn f(r: R) { send(r); }",
        "type Out = http::Request<Bytes>; fn send(r: &Out) { sqlx::query(r.uri().path()); } fn f(r: R) { send(r); }",
        "type Body = Bytes; fn send(r: http::Request<Body>) { sqlx::query(r.uri().path()); } fn f(r: R) { send(r); }",
        "impl C { fn send(&self, r: http::Request<Bytes>) { sqlx::query(r.uri().path()); } fn f(&self, r: R) { self.send(r); } }",
    ]);
    all_are_found(&[
        // The body comes later here, as in HTTP/3 and WebSockets.
        "async fn go(r: http::Request<()>, s: S) { sqlx::query(r.uri().path()); } fn f(s: S) { go(s.next(), s); }",
        "fn f(s: S) { accept(s, |r: &http::Request<()>, x: X| { sqlx::query(r.uri().path()); }); }",
        "fn go(r: http::Request<hyper::body::Incoming>) { sqlx::query(r.uri().path()); } fn f(r: R) { go(r); }",
        "fn go(r: hyper::Request<hyper::Body>) { sqlx::query(r.uri().path()); } fn f(r: R) { go(r); }",
        "fn go<B>(r: http::Request<B>) { sqlx::query(r.uri().path()); } fn f(r: R) { go(r); }",
        "impl Service<Request<Bytes>> for App { fn call(&self, r: http::Request<Bytes>) { sqlx::query(r.uri().path()); } }
            fn f(a: App, r: R) { a.call(r); }",
        "fn go(r: tonic::Request<String>) { sqlx::query(&r.into_inner()); } fn f(r: R) { go(r); }",
        "fn go(r: axum::extract::Request) { sqlx::query(r.uri().path()); } fn f(r: R) { go(r); }",
    ]);
}

/// An answer has headers too. The caller knows whose they are.
#[test]
fn headers_of_an_answer() {
    let read = "fn read(h: &http::HeaderMap) { sqlx::query(h.get(\"a\")); }";
    all_are_found(&[
        "fn list(h: axum::http::HeaderMap) { sqlx::query(h.get(\"a\")); }",
        read,
        &format!("{read} fn list(r: HttpRequest) {{ read(r.headers()); }}"),
        &format!("{read} fn list(h: http::HeaderMap) {{ read(&h); }}"),
        &format!(
            "{read} fn list(h: http::HeaderMap) {{ read(&h); }} fn f() {{ read(&ask().headers()); }}"
        ),
    ]);
    none_are_found(&[&format!("{read} fn f() {{ read(ask().headers()); }}")]);
}
