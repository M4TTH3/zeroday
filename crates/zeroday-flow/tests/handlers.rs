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
        "fn f() { axum::Router::new().route_layer(|r: Request| sqlx::query(r.uri())); }",
        "fn f() { let all = my::Router::new().each(|r: Request| r.uri()); sqlx::query(all); }",
        "struct Service<T> { body: T } fn f(s: Service<Request<Body>>) { sqlx::query(s.body.uri()); }",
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
        // What somebody sends does not come out of the router.
        "fn f() { let app = axum::Router::new().route_layer(|r: Request| r.uri()); sqlx::query(app.name()); }",
        "use tower_http::trace::TraceLayer; fn f() {
            let layer = TraceLayer::new_for_http().make_span_with(|r: &Request<Body>| span(r.uri())); sqlx::query(layer); }",
        "fn f() { let app = axum::Router::new().route(\"/\", get(load)); sqlx::query(app.name()); }
            async fn load(Query(p): Query<P>) -> S { p.name }",
        "fn set(c: &mut actix_web::web::ServiceConfig) { c.service(other).service(load); sqlx::query(c.name()); }
            #[get(\"/\")] async fn load(p: Query<P>) -> S { p.name }",
        // The answer is not what the visitor sent.
        "async fn f(s: S, r: Request<Body>) { let answer = s.oneshot(r).await?; sqlx::query(&answer.text()); }",
        "async fn f(s: S, r: Request<Body>) { let answer = s.inner.call(r).await?; sqlx::query(&answer.text()); }",
        "fn f() { let s = service_fn(|r: Request<Body>| async { r.uri() }); let done = http.serve_connection(io, s); sqlx::query(&done.x); }",
        // It answers requests, and is none.
        "fn run<S>(app: S) where S: tower::Service<http::Request<Body>> { sqlx::query(app.name()); }",
        "fn run(app: Box<dyn Service<Request<Body>>>) { sqlx::query(app.name()); }",
    ]);
}

/// A request also leads to what the server itself keeps.
#[test]
fn state_of_the_server_is_not_from_the_visitor() {
    let conn = |body: &str| {
        format!(
            "use rocket::request::{{FromRequest, Outcome, Request}};
            struct Conn(Db); #[rocket::async_trait] impl<'r> FromRequest<'r> for Conn {{ type Error = ();
                async fn from_request(request: &'r Request<'_>) -> Outcome<Self, ()> {{ {body} }} }}
            #[get(\"/\")] async fn f(conn: Conn) {{ sqlx::query(conn.0.name()); }}"
        )
    };
    let depot = |code: &str| {
        format!(
            "use salvo::prelude::*; #[handler] async fn f(req: &mut Request, depot: &mut Depot) {{ {code} }}"
        )
    };
    let none = [
        conn("match request.rocket().state::<Pool>() { Some(pool) => Outcome::Success(Conn(pool.get())), None => Outcome::Forward(S) }"),
        conn("let pool = request.rocket().state::<Pool>().unwrap(); Outcome::Success(Conn(pool.get().await))"),
        conn("let all = request.rocket(); let name = all.config().name.clone(); Outcome::Success(Conn(name))"),
        depot("let c = depot.obtain::<Config>().unwrap(); sqlx::query(&c.name);"),
        "fn f(req: HttpRequest) { let c = req.app_data::<web::Data<Config>>().unwrap(); sqlx::query(&c.name); }".to_owned(),
        "async fn f(req: Request<Body>) { let c = req.extensions().get::<Config>().unwrap(); sqlx::query(&c.name); }".to_owned(),
    ];
    none_are_found(&none.each_ref().map(String::as_str));
    // The rest of the request is still from the visitor.
    let all = [
        conn("Outcome::Success(Conn(request.uri()))"),
        conn("let _ = request.rocket().state::<Pool>(); Outcome::Success(Conn(request.headers().get_one(\"a\")))"),
        depot("let c = depot.obtain::<Config>().unwrap(); c.log(); sqlx::query(req.uri());"),
        // Your own methods can give what they want.
        "struct Page { name: S } impl Page { fn rocket(&self) -> &S { &self.name } fn obtain(&self) -> &S { &self.name } }
            fn f(Json(p): Json<Page>) { sqlx::query(p.rocket()); }".to_owned(),
        "struct Page { name: S } impl Page { fn obtain(&self) -> &S { &self.name } }
            fn f(Json(p): Json<Page>) { sqlx::query(p.obtain()); }".to_owned(),
    ];
    all_are_found(&all.each_ref().map(String::as_str));
}

/// One extractor can ask another one, which a macro can make.
#[test]
fn what_another_extractor_gives_is_followed() {
    let made = "macro_rules! made { ($x:ident) => { pub struct Conn { $x: Db } } } made!(db);";
    for conn in ["struct Conn(Db);", made] {
        for call in [
            "match Conn::from_request(request).await { Outcome::Success(c) => c, _ => return Outcome::Forward(S) }",
            "Conn::from_request(request).await.unwrap()",
            "request.guard::<Conn>().await.unwrap()",
        ] {
            let with = |state: &str| {
                format!(
                    "use rocket::request::{{FromRequest, Outcome, Request}}; {conn}
                    #[rocket::async_trait] impl<'r> FromRequest<'r> for Conn {{ type Error = ();
                        async fn from_request(request: &'r Request<'_>) -> Outcome<Self, ()> {{
                            match {state} {{ Some(p) => Outcome::Success(p.get().await), None => Outcome::Forward(S) }} }} }}
                    struct User {{ name: String }}
                    #[rocket::async_trait] impl<'r> FromRequest<'r> for User {{ type Error = ();
                        async fn from_request(request: &'r Request<'_>) -> Outcome<Self, ()> {{
                            let conn = {call}; Outcome::Success(User {{ name: conn.find() }}) }} }}
                    #[get(\"/\")] async fn f(user: User) {{ sqlx::query(&user.name); }}"
                )
            };
            none_are_found(&[&with("request.rocket().state::<Pool>()")]);
            all_are_found(&[&with("request.headers().get_one(\"a\")")]);
        }
    }
}

/// What a macro runs with a connection does not end up in it.
#[test]
fn a_macro_does_not_put_everything_into_a_connection() {
    let own = "macro_rules! with { ($c:ident : $($db:ident $body:block)+) => { $(#[cfg($db)] { let $c = $c.of(); $body })+ } }
        async fn save(e: &Event, conn: &mut Conn) { with! { conn: { diesel::insert_into(t).values(e).execute(conn).map_err(no) } } }
        async fn load(conn: &mut Conn) -> S { with! { conn: sqlite { t::table.first::<S>(conn).ok() } other { 1 } } }";
    let several = own.replace("conn: { diesel", "conn: sqlite { diesel");
    let several = several.replace("map_err(no) }", "map_err(no) } other { 1 }");
    none_are_found(&[&format!("{several}
        async fn f(Json(e): Json<Event>, conn: &mut Conn) {{ save(&e, conn).await; sqlx::query(&load(conn).await); }}")]);
    none_are_found(&[&format!("{own}
        async fn f(Json(e): Json<Event>, conn: &mut Conn) {{ save(&e, conn).await; sqlx::query(&load(conn).await); }}")]);
    all_are_found(&[
        &format!("{own}
            async fn f(Json(e): Json<Event>, conn: &mut Conn) {{ let e = with!(conn: sqlite {{ e.name }}); sqlx::query(&e); }}"),
        "macro_rules! with { ($c:ident : $body:block) => { $body } }
            fn f(Json(e): Json<Event>) { let mut all = vec![]; with!(all: { all.push(e.name) }); sqlx::query(&all[0]); }",
        "macro_rules! set { ($to:ident, $from:expr) => { $to = $from } }
            fn f(Json(e): Json<Event>) { let mut to = S::new(); set!(to, e.name); sqlx::query(&to); }",
        // Nobody can read all of `merge`, so it can do more than what we see.
        "macro_rules! made { ($($name:ident),*) => { pub struct Made { $($name: S),* }
                impl Made { fn merge(&self, o: &Made) -> Made { let mut b = Made::new(); $( if let v @ Some(_) = &o.$name { b.$name = v.clone(); } )* b } } } }
            made!(a, b); fn f(Json(o): Json<Made>, m: Made) { let all = m.merge(&o); sqlx::query(&all.a); }",
    ]);
}

/// A macro that gets a variable and a block can put what the block gives into the variable.
#[test]
fn a_macro_can_put_a_block_into_a_variable() {
    let with = |own: &str, call: &str| {
        format!(
            "{own} fn f(Json(page): Json<Page>) {{
                let mut sql = String::new(); {call} sqlx::query(&sql); }}"
        )
    };
    let puts = [
        "while $x.is_empty() { $x = $b; }",
        "let new = $b; $x = new;",
        "$x += $b;",
        "$x.0[1] = $b;",
        "$x.push_str(&$b);",
        "let new = $b; $x.push_str(&new);",
        "$x.lock().unwrap().push_str(&$b);",
        "$x.write_str(&$b);",
        "write!($x, \"{}\", $b);",
        "fill(&mut $x, $b);",
        "inner!($x, $b);",
    ];
    let only_runs = [
        "$b;",
        "{ let $x = $x.get(); $b; }",
        "if $x == 1 { $b; }",
        "$x.run(|x| { $b; });",
        "let old = $x.name.clone(); match $x { Some(y) => $b, _ => {} }",
        "shown!($x, $b);",
    ];
    let own = |code: &str| {
        format!(
            "macro_rules! inner {{ ($x:ident, $b:expr) => {{ last!($x, $b) }} }}
            macro_rules! last {{ ($x:ident, $b:expr) => {{ $x = $b; }} }}
            macro_rules! shown {{ ($x:ident, $b:expr) => {{ show($x); $b; }} }}
            macro_rules! own {{ ($x:ident, $b:block) => {{ {code} }} }}"
        )
    };
    for code in puts {
        all_are_found(&[&with(&own(code), "own!(sql, { page.name });")]);
        none_are_found(&[&with(&own(code), "own!(sql, { other() });")]);
    }
    for code in only_runs {
        none_are_found(&[&with(&own(code), "own!(sql, { page.name });")]);
    }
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
fn only_what_a_type_takes_from_the_request_counts() {
    let user = "struct User { id: Uid, name: String, agent: String }
        impl<S> FromRequestParts<S> for User {
            type Rejection = E;
            async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, E> {
                let token = parts.headers.get(\"token\").ok_or(E::Missing)?.to_str()?;
                let row = sqlx::query(\"select ..\").bind(token).fetch_one(&state.db).await?;
                let agent = parts.headers.get(\"agent\").unwrap().to_str()?.to_string();
                Ok(User { id: row.id, name: row.name, agent })
            }
        }
        ";
    let with = |code: &str| format!("{user} {code}");
    all_are_found(&[
        &with("async fn f(user: User) { sqlx::query(&user.agent); }"),
        &with("async fn f(User { agent, .. }: User) { sqlx::query(&agent); }"),
        &with("async fn f(user: Option<User>) { sqlx::query(&user.unwrap().agent); }"),
        &with("async fn f(user: Result<User, E>) { sqlx::query(&user?.agent); }"),
        &with("async fn f(user: User) { log(user) } fn log(u: User) { sqlx::query(&u.agent); }"),
        &with("fn f() { get(|user: User| async move { sqlx::query(&user.agent) }); }"),
        &with("fn f() { get(|User { agent, .. }: User| async move { sqlx::query(&agent) }); }"),
        // Another of the project's own types is in it.
        &with(
            "struct Admin(User); impl<S> FromRequestParts<S> for Admin {
                async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, E> {
                    let user = User::from_request_parts(parts, state).await?;
                    Ok(Admin(user)) } }
            async fn f(admin: Admin) { sqlx::query(&admin.0.agent); }",
        ),
        // We cannot see how it is made.
        "struct Page { sort: S } impl<S> FromRequestParts<S> for Page { make!(); }
            async fn f(page: Page) { sqlx::query(&page.sort); }",
        // Its first input is the request, even if we do not know the type.
        "struct Page { sort: S } impl FromRequest for Page {
            fn from_request(r: &RequestLike, p: &mut Payload) -> Self::Future { ready(Ok(Page { sort: r.q() })) } }
            async fn f(page: Page) { sqlx::query(&page.sort); }",
    ]);
    none_are_found(&[
        &with("async fn f(user: User) { sqlx::query(&user.name); }"),
        &with("async fn f(User { name, .. }: User) { sqlx::query(&name); }"),
        &with("fn f() { get(|user: User| async move { sqlx::query(&user.name) }); }"),
        &with("struct Mini { name: String }
            impl From<User> for Mini { fn from(user: User) -> Self { Mini { name: user.name } } }
            async fn f(user: User) { sqlx::query(&Mini::from(user).name); }"),
        // The server put it there.
        "#[derive(Clone)] struct Session { name: String } impl<S> FromRequestParts<S> for Session {
            async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, E> {
                parts.extensions.get::<Session>().cloned().ok_or(E::Missing) } }
            async fn f(session: Session) { sqlx::query(&session.name); }",
        "struct Table(String); impl<S> FromRequestParts<S> for Table {
            async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, E> { Ok(Table(state.table.clone())) } }
            async fn f(table: Table) { sqlx::query(&table.0); }",
    ]);
}

#[test]
fn what_a_framework_does_with_a_request() {
    all_are_found(&[
        "struct Next; impl Next { fn run(&self, r: Request) -> String { r.uri().path().to_owned() } }
            fn f(next: Next, r: Request) { sqlx::query(&next.run(r)); }",
        "async fn f(r: Request) { sqlx::query(std::iter::from_fn(|| r.uri())); }",
        "async fn f(Json(v): Json<Value>) { sqlx::query(v[\"a\"].as_str()); }",
        "async fn f(Json(v): Json<Value>) { let mut b = SqlBuilder::select_from(\"a\"); b.and_where_like_left(v.a, \"b\"); sqlx::query(&b.sql()?); }",
        "async fn f(Json(v): Json<Value>) { let mut b = SqlBuilder::select_from(\"a\"); b.and_where_eq(\"b\", v.a); sqlx::query(&b.sql()?); }",
    ]);
    none_are_found(&[
        "use axum::middleware::Next; async fn f(r: Request, next: Next) { let answer = next.run(r).await; sqlx::query(answer.x()); }",
        "use axum::middleware; fn f(r: Request) { sqlx::query(middleware::from_fn(move |r: Request, n: Next| async { r.uri() })); }",
        "async fn f(r: Request) { sqlx::query(&r.extensions().get::<Config>().unwrap().table); }",
        "async fn f(mut r: Request) { sqlx::query(&r.extensions_mut().remove::<Config>().unwrap().table); }",
        "async fn f(Json(v): Json<Value>) { sqlx::query(&format!(\"{}\", v[\"a\"].as_bool().unwrap())); }",
        // It escapes the value.
        "async fn f(Json(v): Json<Value>) { let mut b = SqlBuilder::select_from(\"a\"); b.and_where_like_left(\"b\", v.a); sqlx::query(&b.sql()?); }",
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

/// What a program sends can have any body, and so can what it gets.
#[test]
fn requests_with_any_body() {
    let with = |code: &str| {
        format!(
            "impl Http {{ pub fn send<B: Into<Body>>(&self, r: http::Request<B>) {{ sqlx::query(r.uri().path()); }} {code} }}"
        )
    };
    let made =
        "fn get(&self, to: S) { self.send(http::Request::builder().uri(to).body(Body::empty())?) }";
    none_are_found(&[
        &with(made),
        &with(
            "fn post(&self, to: S) { let r = http::Request::post(to).body(\"a\")?; self.send(r) }",
        ),
        &with(
            "fn copy(&self, to: S) { let (parts, _) = http::Request::get(to).body(())?.into_parts(); self.send(http::Request::from_parts(parts, \"a\")) }",
        ),
    ]);
    all_are_found(&[
        &with(""),
        &with("fn pass(&self, r: R) { self.send(r) }"),
        &with(&format!("{made} fn pass(&self, r: R) {{ self.send(r) }}")),
        &with(&format!(
            "{made} fn pass(&self, c: C) {{ self.send(c.accept()?) }}"
        )),
        // A proxy.
        &with(
            "fn start(self) { service_fn(move |r| { let (parts, body) = r.into_parts(); self.send(http::Request::from_parts(parts, Body::wrap(body))) }) }",
        ),
        &with("fn pass(&self, c: C) { self.send(http::Request::try_from(c.recv())?) }"),
        &with("fn pass(&self, c: C) { self.send(Request::parse(c.recv())?) }"),
        &with(
            "async fn pass(&self, c: C) { let r = http::Request::read(&mut c.stream).await?; self.send(r) }",
        ),
        "async fn check<B>(r: http::Request<B>, next: Next<B>) -> Response { sqlx::query(r.uri().path()); next.run(r).await }",
    ]);
}

/// Somebody who gets headers to write into has them from a caller.
#[test]
fn headers_that_a_function_fills_in() {
    let sign = "fn sign(h: &mut http::HeaderMap) { sqlx::query(h.get(\"a\")); }";
    none_are_found(&[
        sign,
        &sign.replace("&mut", "&'a mut"),
        "impl Key { pub fn sign(&self, h: &mut http::HeaderMap) { sqlx::query(h.get(\"a\")); } }",
        "fn sign<T>(r: &mut tonic::Request<T>) { sqlx::query(r.metadata()); }",
        "impl Key { fn sign<B>(&self, r: &mut http::Request<B>) { sqlx::query(r.headers()); } }",
        "fn sign(r: &mut http::Request<()>) -> Result<(), E> { sqlx::query(r.headers()); Ok(()) }",
        "fn check(r: &http::Request<()>) { sqlx::query(r.headers()); }
         fn ask(to: S) { let r = to.into_client_request()?; check(&r); }",
    ]);
    all_are_found(&[
        &format!("{sign} async fn list(mut h: http::HeaderMap) {{ sign(&mut h); }}"),
        &format!("{sign} fn main() {{ server.before_each(sign); }}"),
        &sign.replace("&mut", "&"),
        "impl Filter for Key { fn before(&self, h: &mut http::HeaderMap) { sqlx::query(h.get(\"a\")); } }",
        "impl Filter for Key { fn before<T>(&self, r: &mut tonic::Request<T>) { sqlx::query(r.metadata()); } }",
        "fn check(r: tonic::Request<()>) { sqlx::query(r.metadata()); }",
        "fn check(r: &http::Request<()>) { sqlx::query(r.headers()); }",
        "fn check(r: &http::Request<()>) { sqlx::query(r.headers()); }
         async fn start(l: L) { let r = l.accept().await?; check(&r); }",
        "fn check(r: &http::Request<()>) { sqlx::query(r.headers()); }
         async fn page(r: http::Request<Body>) { let r = r.map(|_| ()); check(&r); }",
        "fn check(r: &http::Request<()>) { sqlx::query(r.headers()); }
         async fn page(r: axum::extract::Request) { check(&r.map(|_| ())); }",
        "async fn page(r: hyper::Request<Body>) { let r = r.map(|_| ()); sqlx::query(r.headers()); }",
        "async fn page(r: warp::http::Request<Body>) { let r = r.map(|_| ()); sqlx::query(r.headers()); }",
        "impl Greeter for App { async fn hello(&self, r: tonic::Request<Hello>) {
             let r = r.map(|_| ()); sqlx::query(r.metadata()); } }",
        "f { let r: http::Response<Body> = lib::answer(p.name);
            let r = r.map(|_| ()); sqlx::query(r.headers()); }",
        "fn check(r: &http::Request<()>) { sqlx::query(r.headers()); }
         impl Service<http::Request<Body>> for S {
             fn call(&mut self, r: http::Request<Body>) -> F { check(&r.map(drop)) } }",
        "fn check(r: &http::Request<(Parts, Bytes)>) { sqlx::query(r.headers()); }",
        "fn sign<T>(r: &mut tonic::Request<T>) { sqlx::query(r.metadata()); }
         impl Greeter for App { async fn hello(&self, mut r: tonic::Request<Hello>) { sign(&mut r); } }",
    ]);
}

/// Headers of a visitor are there too, if nobody wrote down where they are from.
#[test]
fn headers_that_a_function_gets_from_a_visitor() {
    let sign = "fn sign(h: &mut http::HeaderMap) { sqlx::query(h.remove(\"a\")); }";
    let with = |code: &str| format!("{sign} {code}");
    all_are_found(&[
        &with("fn start() { service_fn(move |mut r| { sign(r.headers_mut()); send(r) }); }"),
        &with(
            "async fn start(c: C) { while let Some(r) = c.accept().await { let (mut r, _) = r?; sign(r.headers_mut()); } }",
        ),
        &with("async fn start(l: L) { let mut r = l.recv().await?; sign(&mut r.headers); }"),
        "fn check(r: &mut http::Request<Bytes>) { sqlx::query(r.uri().path()); }
         async fn start(l: L) { let mut r = l.accept().await?; check(&mut r); }",
        "fn check<T>(r: &mut tonic::Request<T>) { sqlx::query(r.metadata()); }
         fn start(s: S) { s.intercept(|mut r| check(&mut r)); }",
        // It comes through one more function.
        &with(
            "struct Conn { h: http::HeaderMap } fn on(mut c: Conn) { sign(&mut c.h); }
             async fn start(l: L) { let c = l.accept().await?; on(c); }",
        ),
        // Somebody can keep it, and call it later.
        &with("fn start(all: &mut Vec<F>) { all.push(sign); }"),
        &with("fn start(s: &mut S) { s.before = Some(sign); }"),
        &with("fn start(s: &mut S) { s.before(Box::new(sign)); }"),
        &with("fn start(s: &mut S) { s.hook = Hook { before: sign }; }"),
        "trait Filter { fn before(&self, h: &mut http::HeaderMap) { sqlx::query(h.get(\"a\")); } }",
        "#[export_module] mod hooks { fn sign(h: &mut http::HeaderMap) { sqlx::query(h.get(\"a\")); } }",
        "#[pyfunction] fn sign(h: &mut http::HeaderMap) { sqlx::query(h.get(\"a\")); }",
        "#[cfg_attr(feature = \"py\", pyo3::pyfunction)] fn sign(h: &mut http::HeaderMap) { sqlx::query(h.get(\"a\")); }",
    ]);
    none_are_found(&[
        &with("fn ask() { let mut h = HeaderMap::new(); sign(&mut h); }"),
        // Two functions that call each other.
        &with(
            "fn on(mut c: Conn, n: u8) { sign(&mut c.h); again(c, n); }
             fn again(c: Conn, n: u8) { on(c, n - 1); } fn start() { on(Conn::new(), 3); }",
        ),
        &with("fn ask() { let mut all = load(); all.iter_mut().for_each(sign); }"),
        &with("fn ask(c: C) { c.get(url).map(|mut r| sign(r.headers_mut())); }"),
        "#[inline] #[must_use] fn sign(h: &mut http::HeaderMap) { sqlx::query(h.get(\"a\")); }",
        "#[tracing::instrument] #[rustfmt::skip] fn sign(h: &mut http::HeaderMap) { sqlx::query(h.get(\"a\")); }",
        "#[cfg_attr(feature = \"log\", tracing::instrument(skip_all))]
         fn sign(h: &mut http::HeaderMap) { sqlx::query(h.get(\"a\")); }",
        "#[macro_use] #[path = \"a.rs\"] mod key { fn sign(h: &mut http::HeaderMap) { sqlx::query(h.get(\"a\")); } }",
    ]);
}

/// What a server answers is no request, and neither is what a client of tonic gets.
#[test]
fn answers_and_requests_of_a_client() {
    none_are_found(&[
        "type Body = UnsyncBoxBody<Bytes, E>; async fn check(r: Response<Body>) { sqlx::query(r.headers()); }",
        "use http::response::Parts; async fn check(p: Parts) { sqlx::query(p.headers); }",
        "impl Client { pub async fn load(&mut self, r: impl tonic::IntoRequest<Request<S>>) { sqlx::query(r); } }",
    ]);
    all_are_found(&[
        "use http::request::Parts; async fn check(p: Parts) { sqlx::query(p.headers); }",
        "struct Response<T>(T); async fn check(r: Response<Bytes>) { sqlx::query(r.0); }",
    ]);
}

/// A program has many addresses of its own.
#[test]
fn addresses_that_nobody_sent() {
    let nodes = "struct Nodes { all: HashMap<u8, Uri> }
        impl Nodes { fn set(&mut self, all: HashMap<u8, Uri>) { sqlx::query(&all[0]); } }
        fn start(n: &mut Nodes) { n.set(read_config()); }";
    none_are_found(&[
        &format!("use http::Uri; {nodes}"),
        &format!("use tonic::transport::Uri; {nodes}"),
        "impl tower::Service<http::Uri> for Tunnel { fn call(&mut self, to: http::Uri) { sqlx::query(to.path()); } }",
    ]);
    // axum only calls functions that are `async`.
    none_are_found(&[
        "fn new(to: http::Uri) { sqlx::query(to.path()); }",
        "impl Client { async fn ask(&self, to: http::Uri) { sqlx::query(to.path()); } }",
    ]);
    all_are_found(&[
        "async fn list(to: axum::http::Uri) { sqlx::query(to.path()); }",
        "fn list(to: http::Uri) -> impl Future<Output = S> { sqlx::query(to.path()); x() }",
        "type Answer = Pin<Box<dyn Future<Output = S>>>; fn list(to: http::Uri) -> Answer { sqlx::query(to.path()); x() }",
        "#[get(\"/\")] fn list(to: http::Uri) { sqlx::query(to.path()); }",
        "type Page = BoxFuture<'static, S>; fn list(to: http::Uri) -> Page { sqlx::query(to.path()); x() }",
    ]);
    // Your own router can call it, but a list has no requests.
    let show = "fn show(to: http::Uri) -> S { sqlx::query(to.path()); x() }";
    all_are_found(&[&format!("{show} fn main() {{ router.add(\"/\", show); }}")]);
    none_are_found(&[&format!(
        "{show} fn main() {{ read_config().into_iter().map(show); }}"
    )]);
}

/// In tower, `call` gives a request to somebody. Other things have a `call` too.
#[test]
fn only_a_request_gets_an_answer() {
    none_are_found(&[
        "async fn f(s: S, r: Request<Body>) { let r = Request::from_parts(r.parts, x()); let a = s.call(r).await?; sqlx::query(&a.text()); }",
        "use tower::Service; async fn f(s: S, r: Request<Body>) { let r = change(r); let a = s.call(r).await?; sqlx::query(&a.text()); }",
        // It can be any service, not only yours.
        "use tower::Service; impl Service<R> for Mine { fn call(&mut self, r: R) -> R { r } }
            async fn f(s: S, r: Request<Body>) { let r = change(r); let a = s.call(r).await?; sqlx::query(&a.text()); }",
    ]);
    all_are_found(&[
        "f { let text = script.call(p.name)?; sqlx::query(&text); }",
        "async fn f(s: S, r: Request<Body>) { let r = change(r); let a = s.call(r).await?; sqlx::query(&a.text()); }",
        "use tower::Service; fn f(Path(p): Path<String>) { let text = script.call(p)?; sqlx::query(&text); }",
        "f { let text = script.call::<_, String>(p.name)?; sqlx::query(&text); }",
        "f { let text = page.call(&mut store, p.name)?; sqlx::query(&text); }",
        // The answer of actix still has the request.
        "async fn f(r: ServiceRequest, next: Next) { let a = next.call(r).await?; sqlx::query(a.request().path()); }",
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

/// Nobody in the program gets what a function answers to a visitor.
#[test]
fn answers_do_not_come_out_of_a_server() {
    let code = |run: &str| {
        format!(
            "async fn load(Query(p): axum::extract::Query<P>) -> String {{ p.name }}
            fn f() {{ let server = {run}; sqlx::query(&server.x); }}"
        )
    };
    none_are_found(&[
        &code("axum::Router::new().fallback(load)"),
        &code("axum::Router::new().route(\"/\", get(load)).fallback(load).with_state(s)"),
        &code("service_fn(load)"),
        &code("make_service_fn(load)"),
        &code("http.serve_connection(io, load)"),
        &code("http.serve_connection_with_upgrades(io, load)"),
    ]);
    all_are_found(&[&code("run(load)"), &code("x.then(load)")]);
}

/// What `load` answers goes to the visitor, and not into `save`.
#[test]
fn handlers_for_the_same_address() {
    let code = |router: &str| {
        format!(
            "use axum::routing::get; mod own {{ pub fn get(f: fn() -> String) -> Own {{ Own(f()) }} }}
            struct Own(String); impl Own {{ fn post(self, f: fn(State<App>)) {{ f(self.0) }} }}
            fn load(Path(name): Path<String>) -> String {{ name }}
            fn save(State(app): State<App>) {{ sqlx::query(&app.name); }}
            fn app() {{ {router}; }}"
        )
    };
    none_are_found(&[
        &code("get(load).post(save)"),
        &code("Router::new().route(\"/\", get(load).put(load).post(save).layer(x()))"),
        &code("axum::routing::post(load).post(save)"),
    ]);
    all_are_found(&[
        &code("own::get(load).post(save)"),
        &code("get(load).post(|Path(name): Path<String>| sqlx::query(&name))"),
    ]);
}

/// Real programs have a few hundred routes in one go.
#[test]
fn a_router_with_many_routes() {
    let routes = ".route(\"/\", get(load).head(load))".repeat(130);
    let code = format!(
        "use axum::{{Router, extract::Path, routing::get}};
        async fn load(Path(name): Path<String>) -> String {{ name }}
        fn app(router: Router) {{ let mut r = Router::new(); r = r{routes}.merge(router); sqlx::query(&r.x()); }}"
    );
    none_are_found(&[&code]);
}

/// The same for salvo, where a router takes its handlers itself.
#[test]
fn answers_do_not_get_into_a_router_of_salvo() {
    let code = |uses: &str, router: &str| {
        format!(
            "use {uses}; #[handler] async fn load(req: &mut Request) -> String {{ req.path() }}
            fn app() {{ let r = {router}; sqlx::query(&r.x()); }}"
        )
    };
    none_are_found(&[
        &code("salvo::prelude::*", "Router::new().post(load)"),
        &code(
            "salvo::prelude::*",
            "Router::with_path(\"a\").post(load).goal(load)",
        ),
        &code(
            "salvo::prelude::*",
            "Router::new().push(Router::with_path(\"a\").post(load))",
        ),
        &code(
            "salvo::{Request, Router, handler}",
            "Router::new().post(load)",
        ),
        &code(
            "salvo::{Request, handler, routing::Router}",
            "Router::new().post(load)",
        ),
    ]);
    all_are_found(&[
        &code("own::prelude::*", "Router::new().post(load)"),
        &code(
            "salvo::{Request, handler}; use own::Router",
            "Router::new().post(load)",
        ),
    ]);
}

/// Not only `get(load)` takes the code that answers.
#[test]
fn handlers_for_all_other_addresses() {
    let all = [
        "Router::new().fallback(load)",
        "Router::new().route(\"/a\", get(other)).fallback(load)",
        "Router::new().method_not_allowed_fallback(load)",
        "get(other).fallback(load)",
        "ApiRouter::new().api_route(\"/a\", post_with(load, |docs| docs))",
        "Router::new().fallback(load.layer(limit))",
        "Router::new().fallback({ let load = load; load })",
    ];
    let code = |router: &str| {
        format!(
            "use axum::{{Router, routing::get}}; async fn load(name: String) {{ sqlx::query(&name); }} fn app() {{ {router}; }}"
        )
    };
    let all: Vec<String> = all.into_iter().map(code).collect();
    all_are_found(&all.iter().map(String::as_str).collect::<Vec<_>>());
    none_are_found(&[
        &code("list.any(load)"),
        &code("dog.goal(load)"),
        &code("Router::new().layer(load)"),
    ]);
}

/// We only see such a function where the macro is written.
#[test]
fn handlers_from_a_macro() {
    all_are_found(&[
        "macro_rules! saves { ($t:ty) => { pub async fn save(name: String) { sqlx::query(&name); } } }
        mod made { saves!(User); } fn app() { axum::Router::new().route(\"/a\", axum::routing::post(made::save)); }",
    ]);
}

/// A function that is only given to `get` is not called here, although it goes through a function
/// of the project.
#[test]
fn handlers_that_a_function_passes_on() {
    let code = |own: &str, run: &str| {
        format!(
            "use axum::{{extract::Query, routing::{{get, post, MethodRouter}}}};
            async fn load(Query(p): Query<P>) -> String {{ p.name }}
            struct Own<H>(H); struct Api; {own} fn f(api: Api) {{ sqlx::query({run}); }}"
        )
    };
    let none = [
        (
            "fn read<H>(run: H) -> MethodRouter { get(run) }",
            "read(load)",
        ),
        (
            "fn read<H>(run: H) -> MethodRouter { get(run.clone()).post(run).layer(x()) }",
            "read(load)",
        ),
        ("fn read<H>(run: H) -> Own { Own(get(run)) }", "read(load)"),
        (
            "fn read<H>(run: H) -> MethodRouter { one(run) } fn one<H>(run: H) -> MethodRouter { get(run) }",
            "read(load)",
        ),
        (
            "fn read<H>(run: H) -> MethodRouter { if x() { read(run) } else { get(run) } }",
            "read(load)",
        ),
        (
            "fn read<H>(run: H, other: u8) -> MethodRouter { post(run) }",
            "read(load, 1)",
        ),
        (
            "impl Api { fn read<H>(&self, run: H) -> MethodRouter { get(run) } }",
            "api.read(load)",
        ),
        // Nobody runs it.
        ("fn read<H>(run: H) -> String { x() }", "read(load)"),
        (
            "macro_rules! verb { ($name:ident) => { fn $name<H>(run: H) -> MethodRouter { axum::routing::$name(run) } } } verb!(put);",
            "put(load)",
        ),
    ];
    let none = none.map(|(own, run)| code(own, run));
    none_are_found(&none.iter().map(String::as_str).collect::<Vec<_>>());
    let all = [
        (
            "fn read<F: Fn() -> String>(run: F) -> String { run() }",
            "read(load)",
        ),
        ("fn read<F>(run: F) -> Own<F> { Own(run) }", "read(load)"),
        (
            "fn read<F>(run: F) -> String { let router = get(run.clone()); run() }",
            "read(load)",
        ),
        (
            "fn read<F>(run: F) -> String { lib::now(run) }",
            "read(load)",
        ),
        // The router gets the answer, and not the function.
        (
            "fn read<F>(run: F) -> String { get(run.answer()) }",
            "read(load)",
        ),
        // One of the two runs it.
        (
            "#[cfg(unix)] fn read<F>(run: F) -> String { get(run) }
             #[cfg(windows)] fn read<F: Fn() -> String>(run: F) -> String { run() }",
            "read(load)",
        ),
        // Nobody can read this one, so it can do anything.
        (
            "fn read<F>(run: F) -> String { lib::go!(run => now) }",
            "read(load)",
        ),
        (
            "fn read<F>(run: F) -> String { macro_rules! go { () => { run() } } go!() }",
            "read(load)",
        ),
        (
            "fn read<F>(run: F) -> String { get(run) } mod own { pub fn get<F>(run: F) -> String { run() } } use own::get;",
            "own::get(load)",
        ),
        (
            "trait Run { fn read<F>(&self, run: F) -> String; } impl Run for Api { fn read<F>(&self, run: F) -> String { run() } }",
            "api.read(load)",
        ),
    ];
    let all = all.map(|(own, run)| code(own, run));
    all_are_found(&all.iter().map(String::as_str).collect::<Vec<_>>());
}
