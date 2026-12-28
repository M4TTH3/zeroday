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
    none_are_found(&[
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
    // It can still be anything for a database.
    all_are_found(&["#[get(\"/<a..>\")] fn f(a: PathBuf) { sqlx::query(&a.to_string()); }"]);
}

#[test]
fn connections_with_a_type() {
    all_are_found(&[
        "use tokio_postgres::GenericClient;
        async fn f<C: GenericClient>(c: &C, Query(p): Query<P>) { c.query(&p.name, &[]).await; }",
        "async fn f(c: &impl sqlx::Executor, Query(p): Query<P>) { c.fetch_all(&p.name); }",
        "async fn f<C>(c: &C, Query(p): Query<P>) where C: sqlx::Executor { c.fetch_all(&p.name); }",
        "fn f(c: &mut impl mysql::prelude::Queryable, Query(p): Query<P>) { c.query_drop(&p.name); }",
        "fn f(mut c: diesel::r2d2::PooledConnection<M>, Query(p): Query<P>) { c.batch_execute(&p.name); }",
        "fn f(c: rocket_db_pools::Connection<Db>, Query(p): Query<P>) { c.query(&p.name); } use postgres;",
        // It leads to the connection inside.
        "struct Db(rusqlite::Connection); fn f(db: Db, Query(p): Query<P>) { db.execute(&p.name, []); }",
    ]);
    none_are_found(&[
        // Another client, and only the name of the scheme.
        "const URL: &str = \"postgres://a\"; struct App { http: reqwest::Client }
        f { let a: App = app(); a.http.get(URL).query(&[(\"q\", &p.name)]).send(); }",
        "use rusqlite; fn f(c: search::Client, Query(p): Query<P>) { c.find(1).query(&p.name); }",
        "fn f(mut s: rusqlite::Statement, Query(p): Query<P>) { s.query(&p.name); }",
        "struct Mail; impl Mail { fn prepare(&self, to: &str) {} } use sqlx;
        fn f(m: Mail, Query(p): Query<P>) { m.prepare(&p.name); }",
    ]);
}

#[test]
fn a_connection_does_not_keep_the_data() {
    none_are_found(&[
        "use diesel::*; f { let mut c = pool()?; diesel::insert_into(users).values(&p).execute(&mut c)?;
        diesel::update(users).set(seen).execute(&mut c)?; }",
        "use postgres; f { let mut c = pool().get()?; c.execute(\"insert\", &[&p.name])?;
        let s = c.prepare(\"select\")?; c.query(&s, &[])?; }",
        "f { let t = db.begin()?; t.execute(sea_orm::Statement::from_sql_and_values(B, \"insert\", [p.name])); } use sqlx;",
    ]);
    // One bug, and not two.
    all_are_found(&[
        "use postgres; f { let s = pool().prepare(&p.name)?; pool().query(&s, &[])?; }",
    ]);
}

#[test]
fn a_worker_that_starts_first() {
    all_are_found(&[
        "f { let (tx, mut rx) = channel(8);
        spawn(async move { while let Some(q) = rx.recv().await { sqlx::query(&q); } });
        tx.send(p.name).await; }",
        "f { let (tx, rx) = flume::bounded(8); std::thread::spawn(move || for q in rx { sqlx::query(&q); });
        if tx.send(p.name).is_err() { return; } go(); }",
        "f { let q = Arc::new(Mutex::new(vec![])); let r = q.clone();
        spawn(move || { sqlx::query(&r.lock().unwrap().pop()); }); q.lock().unwrap().push(p.name); }",
        "f { let (tx, rx) = channel(8); let work = async { sqlx::query(&rx.recv()); };
        tx.send(p.name); join!(work); }",
        // The worker is in a block of its own.
        "f { Box::pin(async move { let (tx, rx) = channel(8);
        spawn(async move { sqlx::query(&rx.recv()); }); tx.send(p.name); }) }",
    ]);
    none_are_found(&[
        // It runs before the data is there.
        "f { let q = Mutex::new(S::new()); list().map(|x| sqlx::query(&q.lock())); q.lock().push(&p.name); }",
        "f { let mut q = S::new(); spawn(async move { sqlx::query(&q); }); q = p.name; }",
    ]);
}

#[test]
fn writers_around_an_input() {
    let with = |fill: &str| {
        format!("{fill} f {{ let mut q = S::new(); fill(&mut q, &p.name); sqlx::query(&q); }}")
    };
    let codes = [
        "fn fill(q: &mut S, x: &str) { let mut w = BufWriter::new(q); write!(w, \"{x}\"); }",
        "fn fill(q: &mut S, x: &str) { let mut w = W { to: q }; w.add(x); }",
        "struct W<'a> { q: &'a mut S } impl<'a> W<'a> { fn new(q: &'a mut S) -> Self { W { q } }
            fn add(&mut self, x: &str) { self.q.push(x); } }
        fn fill(q: &mut S, x: &str) { let mut w = W::new(q); w.add(x); }",
        "fn part(q: &mut S) -> &mut T { &mut q.t } fn fill(q: &mut S, x: &str) { part(q).push(x); }",
        "fn fill(q: &mut S, x: &str) { let mut l = q.iter_mut(); l.next().unwrap().push(x); }",
        "fn fill(q: &mut S, x: &str) { let mut e = q.entry(1).or_default(); e.push(x); }",
        "fn fill(q: &mut S, x: &str) { q.retain_mut(|s| { s.push(x); true }); }",
    ];
    let codes = codes.map(with);
    all_are_found(&codes.each_ref().map(String::as_str));
    none_are_found(&[
        "fn fill(q: &mut S, x: &str) { let mut own = q.name.clone(); own.push(x); }
        f { let mut q = S::new(); fill(&mut q, &p.name); sqlx::query(&q); }",
        "fn fill(q: &mut S, x: &str) { let mut own = q.start(); own.push(x); }
        f { let mut q = S::new(); fill(&mut q, &p.name); sqlx::query(&q); }",
    ]);
}

#[test]
fn stores_that_change_without_mut() {
    let store = "struct Store { q: Mutex<String> } impl Store {
        fn new() -> Self { Store { q: Mutex::default() } }
        fn add(&self, x: &str) { self.q.lock().unwrap().push_str(x); }
        fn see(&self, x: &str) -> bool { self.q.lock().unwrap().contains(x) }
        fn run(&self) { sqlx::query(&self.q.lock().unwrap()); } }";
    let with = |code: &str| look(&sql(), &format!("{store} {code}")).routes.len();
    let handler = |body: &str| {
        let code = format!("fn f(Query(p): Query<P>, s: &Store) {{ {body} }}");
        with(&code)
    };
    assert_eq!(handler("s.add(&p.name); s.run();"), 1);
    assert_eq!(handler("let s = Store::new(); s.add(&p.name); s.run();"), 1);
    assert_eq!(
        handler("let s = Arc::new(Store::new()); s.add(&p.name); s.run();"),
        1
    );
    // Nothing is written.
    assert_eq!(handler("s.see(&p.name); s.run();"), 0);
    // It is inside another type.
    let outer = "struct App { store: Store } fn note(app: &App, x: &str) { app.store.add(x); }
        fn f(Query(p): Query<P>, app: &App) { note(app, &p.name); app.store.run(); }";
    assert_eq!(with(outer), 1);
}

#[test]
fn numbers_inside_other_types() {
    none_are_found(&[
        "fn f(Path((name, id)): Path<(String, i64)>) { sqlx::query(&format!(\"{id}\")); }",
        "fn f(path: web::Path<(u32, String)>) { let (id, name) = path.into_inner(); sqlx::query(&format!(\"{id}\")); }",
        "fn f(Path(both): Path<(u32, String)>) { sqlx::query(&both.0.to_string()); }",
        "struct UserId(Uuid); fn f(Path(id): Path<UserId>) { sqlx::query(&format!(\"{id}\")); }",
        "struct Page { from: u32, to: Option<u32> } fn f(Query(p): Query<Page>) { sqlx::query(&format!(\"{p}\")); }",
    ]);
    all_are_found(&[
        "fn f(Path((name, id)): Path<(String, i64)>) { sqlx::query(&name); }",
        "fn f(Path(both): Path<(u32, String)>) { sqlx::query(&both.1); }",
        "struct Name(String); fn f(Path(n): Path<Name>) { sqlx::query(&format!(\"{n}\")); }",
        "enum Sort { Id(u32), By(String) } fn f(Path(s): Path<Sort>) { sqlx::query(&format!(\"{s}\")); }",
        // It contains itself.
        "struct Tree { left: Box<Tree> } fn f(Path(t): Path<Tree>) { sqlx::query(&t.to_string()); }",
    ]);
}

#[test]
fn own_methods_with_familiar_names() {
    let disk = "struct Disk; impl Disk { fn get(&self, k: &str) { sqlx::query(k); } }";
    let with = |code: &str| look(&sql(), &format!("{disk} {code}")).routes.len();
    for code in [
        "enum Store { Disk(Disk), No } fn f(Query(p): Query<P>, s: Store) {
            match s { Store::Disk(d) => d.get(&p.name), Store::No => {} } }",
        "struct Svc<S: Store> { store: S } impl<S: Store> Svc<S> {
            fn page(&self, Query(p): Query<P>) { self.store.get(&p.name) } }",
        // `App` leads to a `Disk` with `Deref`.
        "struct App(Arc<Disk>); fn f(app: App, Query(p): Query<P>) { app.get(&p.name); }",
    ] {
        assert_eq!(with(code), 1, "{code}");
    }
    // The type is written down, or the argument is fixed.
    for code in [
        "fn f(m: HashMap<S, S>, Query(p): Query<P>) { m.get(&p.name); }",
        "fn f(m: M, Query(p): Query<P>) { m.x.get(\"a\"); }",
    ] {
        assert_eq!(with(code), 0, "{code}");
    }
    all_are_found(&[
        "trait Run { fn run(&self, q: &str); } impl<T: Db> Run for T { fn run(&self, q: &str) { sqlx::query(q); } }
        fn f(pool: sqlx::PgPool, Query(p): Query<P>) { pool.run(&p.name); }",
    ]);
}

#[test]
fn methods_of_another_package() {
    let own = "struct Job; impl Job { fn send(&self) { sqlx::query(&self.q); }
        fn body(&self, q: &str) { sqlx::query(q); } }";
    let with = |body: &str| {
        let code = format!("{own} fn f(Query(p): Query<P>) {{ {body} }}");
        look(&sql(), &code).routes.len()
    };
    for body in [
        "reqwest::Client::new().post(U).json(&p).send();",
        "let c = reqwest::Client::builder().build()?; c.post(U).json(&p).send();",
        "axum::HttpResponse::Ok().body(p.name);",
        "let (tx, rx) = tokio::sync::mpsc::channel(8); let tx = tx; tx.body(p.name);",
    ] {
        assert_eq!(with(body), 0, "{body}");
    }
    for body in [
        // Anything can come out of these.
        "let job = reqwest::Client::new().get(U).json().await?; job.body(&p.name);",
        "let job = other::Reader::new().next_of::<Job>(1); job.body(&p.name);",
        "let (tx, rx) = channel(8); rx.recv().body(&p.name);",
        "std::sync::Arc::new(make()).body(&p.name);",
    ] {
        assert_eq!(with(body), 1, "{body}");
    }
}

#[test]
fn names_that_too_many_functions_have_are_listed() {
    let types = |count: usize| -> String {
        let one = |n| {
            format!("struct T{n}; impl T{n} {{ fn go(&self, q: &str) {{ sqlx::query(q); }} }} ")
        };
        (0..count).map(one).collect()
    };
    let look = |count| {
        let code = "fn f(Query(p): Query<P>) { for t in all() { t.go(&p.name); } }";
        let outcome = look(&sql(), &(types(count) + code));
        (
            outcome.routes.len(),
            outcome.common_names.into_iter().collect::<Vec<_>>(),
        )
    };
    assert_eq!(look(16), (16, vec![]));
    assert_eq!(look(17), (0, vec!["go".to_owned()]));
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
    let expected = [load("load(&n.replace('/', \"\"))"), load("load(&n)")];
    assert_eq!(entries(two), expected);
    // What is around the call does not matter.
    assert_eq!(entries("let a = load(&p.name);"), [load("load(&p.name)")]);
    assert_eq!(entries("sqlx::query(&tidy(&p.name));"), [None]);
}
