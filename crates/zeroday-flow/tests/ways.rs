//! Checks all the ways data can take in real code.

mod support;

use support::{all_are_found, look, none_are_found, sql};
use zeroday_flow::{Taint, call, web_request_params};

#[test]
fn writes_through_a_reference() {
    all_are_found(&[
        "f { let mut q = S::new(); let r = &mut q; r.push(&p.name); sqlx::query(&q); }",
        "f { let mut q = S::new(); let r = &mut q; let s = r; s.push(&p.name); sqlx::query(&q); }",
        "f { let mut q = S::new(); let mut w = W { to: &mut q }; w.add(&p.name); sqlx::query(&q); }",
        "f { let mut q = S::new(); let mut w = BufWriter::new(&mut q); write!(w, \"{}\", p.name); sqlx::query(&q); }",
        "f { let mut a = S::new(); let mut b = S::new(); let r = if c { &mut a } else { &mut b }; r.push(&p.name); sqlx::query(&a); }",
        "f { let mut a = S::new(); let r = match c { 1 => &mut a, _ => return }; r.push(&p.name); sqlx::query(&a); }",
        "f { let mut q = S::new(); let r = Some(&mut q); if let Some(r) = r { r.push(&p.name); } sqlx::query(&q); }",
        "f { let mut q = Some(S::new()); if let Some(r) = &mut q { r.push(&p.name); } sqlx::query(&q); }",
        "f { let mut q = Some(S::new()); let Some(r) = &mut q else { return }; r.push(&p.name); sqlx::query(&q); }",
        "f { let mut q = Some(S::new()); match &mut q { Some(r) => r.push(&p.name), None => {} } sqlx::query(&q); }",
        "f { let mut l = vec![S::new()]; for s in &mut l { s.push(&p.name); } sqlx::query(&l[0]); }",
        "f { let mut l = vec![S::new()]; l.iter_mut().for_each(|s| s.push(&p.name)); sqlx::query(&l[0]); }",
        "f { let mut l = vec![S::new()]; l.get_mut(0).unwrap().push(&p.name); sqlx::query(&l[0]); }",
        "f { let mut l = vec![S::new()]; l.retain_mut(|s| { s.push(&p.name); true }); sqlx::query(&l[0]); }",
        "f { let mut a = P::new(); let P { ref mut name, .. } = a; name.push(&p.name); sqlx::query(&a.name); }",
        "f { let mut q = S::new(); let add = |s: &mut S, x| s.push(x); add(&mut q, &p.name); sqlx::query(&q); }",
        "f { let mut q = S::new(); fill(&mut q as *mut S, &p.name); sqlx::query(&q); }",
    ]);
}

#[test]
fn an_input_is_written_to() {
    let with = |fill: &str| {
        format!("{fill} f {{ let mut q = S::new(); fill(&mut q, &p.name); sqlx::query(&q); }}")
    };
    let codes = [
        "fn fill(q: &mut S, x: &str) { q.push(x); }",
        "fn fill(q: &mut S, x: &str) { *q = x.into(); }",
        "fn fill(q: &mut S, x: &str) { let r = q; r.push(x); }",
        "fn fill(q: &mut S, x: &str) { let S { name, .. } = q; name.push(x); }",
        "fn fill(q: &mut S, x: &str) { for s in q { s.push(x); } }",
        "fn fill(q: &mut S, x: &str) { match q { Some(s) => s.push(x), None => {} } }",
        "fn fill(mut q: impl Write, x: &str) { write!(q, \"{x}\"); }",
        "fn fill<W: Write>(mut q: W, x: &str) { write!(q, \"{x}\"); }",
        "fn fill(q: &mut S, x: &str) { std::mem::swap(q, x); }",
    ];
    let codes = codes.map(with);
    all_are_found(&codes.each_ref().map(String::as_str));
    all_are_found(&[
        "fn fill(q: Option<&mut S>, x: &str) { if let Some(q) = q { q.push(x); } }
        f { let mut q = S::new(); fill(Some(&mut q), &p.name); sqlx::query(&q); }",
        "enum Q { Raw(S), No } impl Q { fn add(&mut self, x: &str) {
            match self { Q::Raw(s) => s.push(x), Q::No => {} } } }
        f { let mut q = Q::Raw(S::new()); q.add(&p.name); sqlx::query(&q.to_string()); }",
        "fn fill(q: &Mutex<S>, x: &str) { q.lock().unwrap().push(x); }
        f { let q = Mutex::new(S::new()); fill(&q, &p.name); sqlx::query(&q.lock().unwrap()); }",
    ]);
    // It is a copy.
    none_are_found(&[
        "fn fill(q: &S, x: &str) { let mut q = q.clone(); q.push(x); }
        f { let q = S::new(); fill(&q, &p.name); sqlx::query(&q); }",
    ]);
}

#[test]
fn shared_values_change_without_mut() {
    all_are_found(&[
        "f { let q = Mutex::new(vec![]); q.lock().unwrap().push(p.name); sqlx::query(&q.into_inner()); }",
        "f { let q = Arc::new(RwLock::new(vec![])); let r = q.clone(); r.write().push(p.name); sqlx::query(&q.read()); }",
        "f { let q = Mutex::new(S::new()); let mut r = q.lock().unwrap(); r.push(&p.name); drop(r); sqlx::query(&q.lock().unwrap()); }",
        "f { let q = open(); let mut r = q.lock().unwrap(); r.push(&p.name); sqlx::query(&q.lock().unwrap()); }",
        "f { let q = RefCell::new(S::new()); q.borrow_mut().push(&p.name); sqlx::query(&q.borrow()); }",
        "f { let q: Shared<OnceCell<S>> = make(); q.set(p.name); sqlx::query(q.get().unwrap()); }",
        "f { let q = DashMap::new(); q.insert(1, p.name); sqlx::query(&q.get(&1).unwrap()); }",
        "f { let (to, from) = mpsc::channel(1); to.send(p.name); sqlx::query(&from.recv().unwrap()); }",
        "f { let (to, from) = mpsc::channel(1); let to = to.clone(); to.send(p.name); sqlx::query(&from.recv().unwrap()); }",
    ]);
}

#[test]
fn code_that_may_not_run_to_its_end() {
    all_are_found(&[
        "f { tokio::spawn(async move { loop { tick().await; } }); sqlx::query(&p.name); }",
        "f { let t = async { panic!() }; sqlx::query(&p.name); }",
        "f { let mut q = p.name; let t = async { q = S::new(); }; sqlx::query(&q); }",
        "f { let mut on = false; let t = async { on = true; }; if !on { sqlx::query(&p.name); } }",
        "f { let mut on = false; run(|| on = true); if on { sqlx::query(&p.name); } }",
        "f { let mut q = p.name; run(|| q = S::new()); sqlx::query(&q); }",
        "macro_rules! stop { () => { break; }; } f { loop { stop!(); } sqlx::query(&p.name); }",
        "f { ok()?; sqlx::query(&p.name); }",
        "f { let q = loop { if a { break &p.name; } }; sqlx::query(q); }",
        "f { 'a: loop { loop { if a { continue 'a; } if b { break 'a; } } } sqlx::query(&p.name); }",
        "f { let q = match a { 1 if b => S::new(), _ => p.name }; sqlx::query(&q); }",
        "f { if a || b { return; } sqlx::query(&p.name); }",
    ]);
    none_are_found(&[
        "f { return; sqlx::query(&p.name); }",
        "f { 'a: for x in l { let mut q = S::new(); for y in m { q = p.name; continue 'a; } sqlx::query(&q); } }",
        "f { bail!(1); sqlx::query(&p.name); }",
        "f { let on = false; if on { sqlx::query(&p.name); } }",
        "f { let q = p.name; let q = S::new(); sqlx::query(&q); }",
        "f { let mut q = p.name; q = S::new(); sqlx::query(&q); }",
        "f { let [a, b] = [S::new(), p.name]; sqlx::query(&a); }",
    ]);
}

/// `on` is `false` at first, but not for sure.
#[test]
fn a_constant_is_forgotten_when_it_can_change() {
    all_are_found(&[
        "f { let mut on = false; if a { on = true; } if on { sqlx::query(&p.name); } }",
        "f { let mut on = false; on |= a; if on { sqlx::query(&p.name); } }",
        "f { let mut on = false; set(&mut on); if on { sqlx::query(&p.name); } }",
        "f { let on = false; if !on { sqlx::query(&p.name); } }",
        "f { let on = false; let off = !on; if off { sqlx::query(&p.name); } }",
        "f { let mut on = false; let mut v = V { on: &mut on }; v.visit(); if on { sqlx::query(&p.name); } }",
        "f { let mut on = false; let r = &mut on; *r = true; if on { sqlx::query(&p.name); } }",
        "macro_rules! on { ($x:ident) => { $x = true; }; }
        f { let mut a = false; on!(a); if a { sqlx::query(&p.name); } }",
    ]);
}

#[test]
fn closures_and_functions_that_are_passed_on() {
    all_are_found(&[
        "f { let run = |q: &str| { sqlx::query(q); }; p.names.iter().for_each(run); }",
        "f { let run = |q: &str| { sqlx::query(q); }; p.names.iter().for_each(&run); }",
        "f { p.names.iter().for_each(save); } fn save(q: &str) { sqlx::query(q); }",
        "f { let run = save; p.names.iter().for_each(run); } fn save(q: &str) { sqlx::query(q); }",
        "f { let tidy = |s: S| s.trim(); sqlx::query(&Some(p.name).map(tidy).unwrap()); }",
        "f { sqlx::query(&Some(p.name).map(prefix(\"a\")).unwrap()); }",
        "f { sqlx::query(&Some(p.name).map(s.tidy).unwrap()); }",
        "f { sqlx::query(&a.then_some(p.name).unwrap()); }",
        "f { let q = tokio::spawn(async move { p.name }).await; sqlx::query(&q); }",
        "f { let q = tokio::spawn(build(p.name)).await; sqlx::query(&q); } async fn build(x: S) -> S { x }",
        "f { let mut s = JoinSet::new(); s.spawn(async move { p.name }); sqlx::query(&s.join_next().await); }",
        "f { let q = stream! { yield p.name; }; sqlx::query(&q.next().await); }",
        "f { let q = stream! { for n in p.names { yield n; } yield last(); }; sqlx::query(&q.next().await); }",
        // The same way twice is still one bug.
        "f { let run = || sqlx::query(&p.name); run(); run(); }",
    ]);
}

/// The code in it is read where it is defined, and does not stop the function there.
#[test]
fn a_macro_in_a_function() {
    all_are_found(&[
        "f { macro_rules! run { () => { sqlx::query(&p.name); } } if a { run!(); } }",
        "f { macro_rules! stop { () => { return 1 } } if a { stop!(); } sqlx::query(&p.name); }",
    ]);
}

#[test]
fn functions_that_call_themselves() {
    all_are_found(&[
        "fn g(x: &str, n: u8) -> S { if n == 0 { x.into() } else { g(x, n - 1) } }
        f { sqlx::query(&g(&p.name, 3)); }",
        // The sink is only reached on the second round.
        "f { a(&p.name, 1, 1); }
        fn a(x: &str, y: &str, z: &str) { sqlx::query(z); a(y, x, y); b(y, x, y); }
        fn b(x: &str, y: &str, z: &str) { a(x, y, z); }",
    ]);
    none_are_found(&[
        "fn g(x: &str, n: u8) -> S { if n == 0 { fixed() } else { g(x, n - 1) } }
        fn fixed() -> S { S::new() }
        f { sqlx::query(&g(&p.name, 3)); }",
    ]);
}

#[test]
fn methods_behind_other_types() {
    let with = |input: &str, call: &str| {
        format!(
            "struct Db; impl Db {{ fn save(&self, q: &str) {{ sqlx::query(q); }} fn me(&self) -> &Self {{ self }} }}
            struct App {{ db: Db, all: Vec<Db> }}
            fn f({input}, Query(p): Query<P>) {{ {call}.save(&p.name); }}"
        )
    };
    let codes = [
        with("db: web::Data<Db>", "db"),
        with("db: State<Arc<Db>>", "db"),
        with("db: State<Arc<Db>>", "db.0"),
        with("db: &State<Db>", "db"),
        with("State(db): State<Arc<Mutex<Db>>>", "db.lock().await"),
        with("db: &RwLock<Db>", "db.read().unwrap()"),
        with("db: Option<Db>", "db.as_ref().unwrap()"),
        with("app: web::Data<App>", "app.db"),
        with("db: Json<Db>", "db.into_inner()"),
        with("db: &Db", "db.me()"),
        // Nobody wrote down these types.
        with("app: App", "app.all[0]"),
        with("req: Req", "req.app_data().unwrap()"),
    ];
    all_are_found(&codes.each_ref().map(String::as_str));
}

/// The compiler fills in each `_`, so it is no type that hides the methods of your own one.
#[test]
fn methods_of_a_type_with_a_hole() {
    let with = |code: &str| {
        format!(
            "use std::collections::HashMap;
            struct User {{ name: String }} impl User {{ fn save(&self) {{ sqlx::query(&self.name); }} }}
            struct Rope; impl Rope {{ fn save(&self, q: &str) {{ sqlx::query(q); }} }}
            impl std::ops::Index<usize> for Rope {{ type Output = Rope; fn index(&self, at: usize) -> &Rope {{ self }} }}
            struct Way; impl Way {{ fn save(&self, q: &str) {{ sqlx::query(q); }} }}
            impl std::ops::Mul<Way> for f32 {{ type Output = Way; fn mul(self, by: Way) -> Way {{ by }} }}
            fn f(rope: Rope, n: f32, way: Way, Query(p): Query<P>) {{ {code} }}"
        )
    };
    let list = "let v: Vec<_> = p.names.into_iter().map(|name| User { name }).collect();";
    let codes = [
        with(&format!("{list} v.first().unwrap().save();")),
        with(&format!("{list} v[0].save();")),
        with(&format!("{list} v.iter().for_each(|user| user.save());")),
        with(&format!("{list} for user in v {{ user.save(); }}")),
        with("let v: Vec<_> = vec![User { name: p.name }]; v[0].save();"),
        with("let v: Vec<_> = make(p.name); v[0].save();"),
        with(
            "let m: HashMap<_, _> = [(1, User { name: p.name })].into(); m.get(&1).unwrap().save();",
        ),
        with("let v: Option<_> = Some(User { name: p.name }); v.map(|user| user.save());"),
        with(
            "let v = p.names.into_iter().map(|name| User { name }).collect::<Vec<_>>(); v[0].save();",
        ),
        // What an operator of your own gives is not the type on the left.
        with("rope[1].save(&p.name);"),
        with("(n * way).save(&p.name);"),
    ];
    all_are_found(&codes.each_ref().map(String::as_str));
}

#[test]
fn methods_of_a_trait() {
    let with = |input: &str, call: &str| {
        format!(
            "trait Repo {{ fn find(&self, q: &str); }}
            struct Pg; impl Repo for Pg {{ fn find(&self, q: &str) {{ sqlx::query(q); }} }}
            struct Fake; impl Repo for Fake {{ fn find(&self, q: &str) {{}} }}
            {input} {{ {call}; }}"
        )
    };
    let codes = [
        with(
            "fn f(db: &dyn Repo, Query(p): Query<P>)",
            "db.find(&p.name)",
        ),
        with(
            "fn f(db: State<Arc<dyn Repo + Send>>, Query(p): Query<P>)",
            "db.find(&p.name)",
        ),
        with(
            "fn f(db: impl Repo, Query(p): Query<P>)",
            "db.find(&p.name)",
        ),
        with(
            "fn f<R: Repo>(db: R, Query(p): Query<P>)",
            "db.find(&p.name)",
        ),
        with(
            "fn f(db: &dyn Repo, Query(p): Query<P>)",
            "Repo::find(db, &p.name)",
        ),
        with(
            "fn f<R: Repo>(db: R, Query(p): Query<P>)",
            "R::find(&db, &p.name)",
        ),
    ];
    all_are_found(&codes.each_ref().map(String::as_str));
}

/// Most connections come out of a pool, and nobody writes down their type.
#[test]
fn connections_of_an_unknown_type() {
    all_are_found(&[
        "use rusqlite::Connection; fn f(State(db): State<Arc<Mutex<Connection>>>, Query(p): Query<P>) {
            let db = db.lock().unwrap(); db.execute(&p.name, []); }",
        "use rusqlite::Connection; fn f(db: &mut Connection, Query(p): Query<P>) {
            let tx = db.transaction()?; tx.execute(&p.name, [])?; }",
        "use rusqlite::Connection; fn f(db: &Connection, Query(p): Query<P>) {
            Connection::execute(db, &p.name, []); }",
        "use deadpool_postgres::Pool; fn f(pool: web::Data<Pool>, Query(p): Query<P>) {
            let db = pool.get().await?; db.query(&p.name, &[]).await?; }",
        "use rusqlite::Connection; f { let db = open()?; db.execute(&p.name, [])?; } fn open() -> R { make() }",
        "f { let (db, task) = tokio_postgres::connect(\"a\", NoTls).await?; db.query(&p.name, &[]); }",
        "use mysql_async::Pool; fn f(pool: State<Pool>, Query(p): Query<P>) {
            let mut db = pool.get_conn().await?; db.query_drop(&p.name).await?; }",
        "use tokio_rusqlite::Connection; fn f(db: State<Connection>, Query(p): Query<P>) {
            db.call(move |db| db.execute(&p.name, [])).await; }",
    ]);
    none_are_found(&[
        // This is how it should be done.
        "use rusqlite::Connection; fn f(db: &Connection, Query(p): Query<P>) {
            let mut all = db.prepare(\"a\")?; all.query([&p.name])?; }",
        "use sqlx::PgPool; fn f(db: &PgPool, Query(p): Query<P>) {
            sqlx::query(\"a\").bind(&p.name).execute(db).await?; }",
        "f { search::query(&p.name); sqlx::migrate(&p.name); }",
        // Another library. The comment makes the project mention rusqlite.
        "f { let web = reqwest::Client::new(); web.execute(&p.name); } // rusqlite",
        "f { let web = reqwest::Client::builder().build().unwrap(); web.execute(&p.name); } // rusqlite",
        "use tokio_postgres::Client; fn f(web: State<reqwest::Client>, Query(p): Query<P>) {
            web.get(\"a\").query(&p.name).send().await; }",
        // Nobody here uses such a library.
        "f { let db = pool.get()?; db.execute(&p.name); }",
    ]);
}

#[test]
fn builders_with_familiar_names() {
    all_are_found(&[
        "f { sqlx::query(&Select::from(\"a\").filter(&p.sort).to_string()); }",
        "f { sqlx::query(&Select::from(\"a\").sort(&p.sort).to_string()); }",
        "use builder::Select; f { sqlx::query(&Select::new(\"a\").sort(&p.sort).to_string()); }",
        "f { sqlx::query(&Select::from(&p.table).count(\"id\").to_string()); }",
        "f { sqlx::query(&db::find(&db, &p.name)); }",
        "f { let q = Q { id: 1, ..p }; sqlx::query(&q.name); }",
        "f { sqlx::query(&other::len(&p.name)); }",
        "f { let (_, q) = p.names.iter().find_position(|x| x.is_ok()).unwrap(); sqlx::query(q); }",
        "f { let q = vec![p.name; 3]; sqlx::query(&q.join(\",\")); }",
        "f { let [.., a] = [S::new(), p.name]; sqlx::query(&a); }",
    ]);
    none_are_found(&[
        "f { sqlx::query(&LIST.iter().filter(|x| *x == p.sort).next().unwrap()); }",
        "f { sqlx::query(&LIST.iter().find(|x| *x == p.sort).unwrap()); }",
        "f { let n = p.names.iter().count(); sqlx::query(&format!(\"{n}\")); }",
        "f { let id = Uuid::parse_str(&p.id)?; sqlx::query(&format!(\"{id}\")); }",
    ]);
}

#[test]
fn bytes_can_be_text() {
    all_are_found(&[
        "f { let mut out = vec![]; for i in all { let c: u8 = p.name[i]; out.push(c); } sqlx::query(&S::from_utf8(out)); }",
        "f { let all: Vec<u8> = p.name.into(); sqlx::query(&S::from_utf8(all)); }",
        "f { let all: Vec<u16> = p.name.encode_utf16().collect(); sqlx::query(&S::from_utf16(all)); }",
        "f { let n: Result<u32, String> = read(&p.name); if let Err(e) = n { sqlx::query(&e); } }",
    ]);
    none_are_found(&[
        "f { let n: u8 = p.page; sqlx::query(&format!(\"{n}\")); }",
        "f { let n: u8 = p.page; sqlx::query(&n.to_string()); }",
        "f { let all: Vec<i64> = p.ids; sqlx::query(&all.join(\",\")); }",
    ]);
}

#[test]
fn inputs_that_a_framework_fills_in() {
    all_are_found(&[
        "#[get(\"/a?<name>\")] fn f(name: &str) { sqlx::query(name); }",
        "#[rocket::get(\"/<all..>\")] fn f(all: PathBuf) { sqlx::query(&all); }",
        "#[post(\"/\", data = \"<body>\")] fn f(body: Data<'_>) { sqlx::query(&body.open()); }",
        "fn app() { Router::new().route(\"/\", post(f)); } fn f(body: String) { sqlx::query(&body); }",
        "fn app() { web::post().to(f); } fn f(body: Bytes) { sqlx::query(&body); }",
        "fn app() { warp::path!(\"a\" / String).and_then(f); } fn f(name: String) { sqlx::query(&name); }",
        "fn app() { warp::path!(\"a\" / String).map(|name| { sqlx::query(name); }); }",
        "fn app() { warp::post().and(warp::body::json()).map(|p: P| { sqlx::query(&p.name); }); }",
        "use axum::http::request::Parts; fn f(parts: &mut Parts) { sqlx::query(parts.uri.path()); }",
        "fn f(OriginalUri(u): OriginalUri) { sqlx::query(u.path()); }",
        "fn f((Path(a), Query(p)): (Path<u32>, Query<P>)) { sqlx::query(&p.name); }",
    ]);
    none_are_found(&[
        "#[get(\"/a?<name>\")] fn f(name: u32, db: &str) { sqlx::query(db); }",
        "fn app() { list.iter().map(f); } fn f(name: String) { sqlx::query(&name); }",
        "fn f(body: String) { sqlx::query(&body); }",
    ]);
}

/// An input that is untrusted by its type has its own report, wherever it came
/// from.
#[test]
fn a_request_that_is_passed_on_is_reported_once() {
    all_are_found(&[
        "fn f(req: HttpRequest) { g(&req); } fn g(req: &HttpRequest) { sqlx::query(req.path()); }",
    ]);
}

#[test]
fn a_second_way_to_the_same_place_is_noted() {
    let has_others = |both: &str| {
        let code = format!(
            "fn f(Query(p): Query<P>) {{ both(&p.name, &p.sort); }}
            fn both(x: &str, y: &str) {{ {both} }}
            fn one(x: &str) {{ save(x); }}
            fn two(x: &str) {{ save(x); }}
            fn save(q: &str) {{ sqlx::query(q); }}"
        );
        let routes = look(&sql(), &code).routes;
        assert_eq!(routes.len(), 1, "{code}");
        routes[0].stops.iter().any(|stop| stop.has_others)
    };
    assert!(!has_others("one(x);"));
    assert!(!has_others("one(x); one(x);"));
    assert!(has_others("if a { one(x); } else { two(x); }"));
    assert!(has_others("one(x); two(y);"));
    // Two ways that meet before the sink.
    let meets = "fn one(x: &str) -> String { x.into() } fn two(x: &str) -> String { x.into() }
        fn f(Query(p): Query<P>) {
            let q = if a { one(&p.name) } else { two(&p.name) };
            sqlx::query(&q);
        }";
    let routes = look(&sql(), meets).routes;
    assert!(routes[0].stops.iter().any(|stop| stop.has_others));
    // The method can be either of these.
    let two_types = "trait Go { fn go(&self, x: &str) -> S; }
        struct A; impl Go for A { fn go(&self, x: &str) -> S { x.into() } }
        struct B; impl Go for B { fn go(&self, x: &str) -> S { x.into() } }
        fn f(Query(p): Query<P>, x: &dyn Go) { sqlx::query(&x.go(&p.name)); }";
    let routes = look(&sql(), two_types).routes;
    assert!(routes[0].stops.iter().any(|stop| stop.has_others));
}

#[test]
fn a_check_only_counts_if_it_is_the_one() {
    let taint = sql()
        .trusted_check(call("is_allowed").arg(0))
        .trusted_check(call("crate::is_allowed").arg(0));
    let count = |rest: &str, body: &str| {
        let code = format!("{rest} fn f(Query(mut p): Query<P>) {{ {body} }}");
        look(&taint, &code).routes.len()
    };
    let query = "sqlx::query(&p.sort);";
    for body in [
        "if let Err(_) = is_allowed(&p.sort) { return; }",
        "if let Err(e) = is_allowed(&p.sort) { return; }",
        "let Ok(_) = is_allowed(&p.sort) else { return };",
        "let Ok(1) = is_allowed(&p.sort) else { return };",
        "if !is_allowed(&p) { return; }",
        "match is_allowed(&p.sort) { true => {}, false => return }",
        "let sort = p.sort; if !is_allowed(&sort) { return; } sqlx::query(&format!(\"{sort}\")); let p = q();",
        "anyhow::ensure!(is_allowed(&p.sort));",
        "anyhow::ensure!(is_allowed(&p.sort), \"no\");",
    ] {
        assert_eq!(count("", &format!("{body} {query}")), 0, "{body}");
    }
    for body in [
        // There are other errors.
        "if let Err(E::Fatal) = is_allowed(&p.sort) { return; }",
        "if let Ok(1) = is_allowed(&p.sort) { return; }",
        "if !is_allowed(&p.sort) { return; } p.sort += &p.name;",
        "if is_allowed(&p.sort).err().is_some() {} ",
        "match is_allowed(&p.sort) { true => return, false => {} }",
        "if !is_allowed(&p.sort_by) { return; }",
        "if !is_allowed(p.sort.trim()) { return; }",
    ] {
        assert_eq!(count("", &format!("{body} {query}")), 1, "{body}");
    }
    let mix = "impl P { fn mix(&mut self) { self.sort = self.name.clone(); } }";
    let body = format!("if !is_allowed(&p.sort) {{ return; }} p.mix(); {query}");
    assert_eq!(count(mix, &body), 1);

    // `Ok(false)` is no yes.
    let check = "fn is_allowed(x: &str) -> Result<bool, E> { ask(x) }";
    for (body, expected) in [
        ("if is_allowed(&p.sort)? { QUERY }", 0),
        // The value could change before the `if`, so we do not look that far.
        ("let ok = is_allowed(&p.sort)?; if ok { QUERY }", 1),
        ("if !is_allowed(&p.sort)? { return; } QUERY", 0),
        ("if !is_allowed(&p.sort)? { QUERY }", 1),
        ("is_allowed(&p.sort)?; QUERY", 1),
        ("if is_allowed(&p.sort).is_ok() { QUERY }", 1),
        ("if let Ok(false) = is_allowed(&p.sort) { QUERY }", 1),
    ] {
        assert_eq!(
            count(check, &body.replace("QUERY", query)),
            expected,
            "{body}"
        );
    }
}

#[test]
fn a_method_can_be_a_source() {
    let taint = Taint::new()
        .source(call("Reader::read_line"))
        .source(web_request_params())
        .sink(call("sqlx::query").arg(0));
    for start in [
        "fn f(r: &Reader) {",
        "fn f() { let r = Reader::open(\"a\");",
    ] {
        let code = format!("{start} sqlx::query(&r.read_line()); }}");
        assert_eq!(look(&taint, &code).routes.len(), 1, "{code}");
    }
}

#[test]
fn select_runs_one_of_its_branches() {
    let run = "sqlx::query";
    all_are_found(&[
        &format!("f {{ select! {{ a = go(&p.name) => {run}(a), else => x() }} }}"),
        &format!(
            "f {{ tokio::select! {{ Some(a) = go(&p.name) => {{ {run}(&a); }} _ = b => {{}} }} }}"
        ),
        &format!("f {{ select! {{ _ = b => {{ {run}(&p.name) }} }} }}"),
        &format!("f {{ let a = select! {{ _ = b => 1, a = go(&p.name) => a }}; {run}(a) }}"),
        &format!(
            "f {{ let a = tokio::select! {{ a = go(&p.name) => a?, _ = b => return Err(1) }}; {run}(a) }}"
        ),
        &format!(
            "f {{ let a = futures::select! {{ a = go(&p.name).fuse() => a.unwrap(), complete => return }}; {run}(a) }}"
        ),
        &format!(
            "f {{ let a = loop {{ select! {{ Ok(a) = go(&p.name), if c => break a, _ = b => {{}} }} }}; {run}(a) }}"
        ),
        &format!(
            "f {{ let a = select! {{ recv(p.name) -> a => a?, default => return }}; {run}(a) }}"
        ),
        &format!("f {{ let a = select! {{ _ = b => {{ x(); p.name }} _ = c => y() }}; {run}(a) }}"),
        &format!(
            "g(n) {{ tokio::select! {{ a = go(n) => a, _ = b => x() }} }} f {{ let a = g(&p.name); {run}(a) }}"
        ),
        &format!(
            "f {{ let mut a = 1; select! {{ _ = b => a = p.name, _ = c => {{}} }} {run}(a) }}"
        ),
        &format!(
            "f {{ loop {{ select! {{ a = go(&p.name) => break {run}(a), _ = b => continue }} }} }}"
        ),
        &format!("f {{ select! {{ recv(p.name) -> a => {run}(a), default => x() }} }}"),
        &format!("f {{ select_biased! {{ a = go(&p.name) => {run}(a), complete => x() }} }}"),
        &format!(
            "f {{ let (s, r) = unbounded(); select! {{ send(s, p.name) -> _ => {{}} }} {run}(r.recv()) }}"
        ),
        // Both have started when the first one is done.
        &format!(
            "f {{ let mut a = x(); select! {{ _ = b => {{ {run}(&a); }} _ = fill(&mut a, &p.name) => {{}} }} }}"
        ),
        &format!(
            "f {{ let mut a = x(); select! {{ _ = fill(&mut a, &p.name) => {{}} _ = b => {{ {run}(&a); }} }} }}"
        ),
    ]);
    none_are_found(&[
        // One branch knows nothing of the other.
        &format!("f {{ select! {{ a = go(&p.name) => x(a), a = b => {run}(a) }} }}"),
        &format!(
            "f {{ let mut a = 1; select! {{ _ = b => {{ a = p.name; }} _ = c => {{ {run}(a) }} }} }}"
        ),
        &format!(
            "f {{ let mut a = 1; select_biased! {{ _ = b => {{ a = p.name; }} _ = c => {{ {run}(a) }} }} }}"
        ),
        &format!("f {{ let a = select! {{ a = go(&p.name) => 1, b = c => b }}; {run}(a) }}"),
        &format!(
            "f {{ let a = tokio::select! {{ a = go(&p.name) => {{ x(a); 1 }} _ = b => return }}; {run}(a) }}"
        ),
        &format!("f {{ select! {{ a = go(&p.id) => {{ let n: i64 = a; {run}(n) }} }} }}"),
        &format!(
            "struct Q {{ a: S, b: S, c: C, d: S }} f {{ let mut q = Q::new(); q.a = p.name; select_biased! {{ x = q.c.next() => {{ q.d = x; }} }} {run}(&q.b) }}"
        ),
    ]);
}

#[test]
fn what_was_there_before_comes_out() {
    all_are_found(&[
        "f { let mut a = p.name; let b = std::mem::replace(&mut a, x()); sqlx::query(&b); }",
        "f { let mut a = x(); std::mem::replace(&mut a, p.name); sqlx::query(&a); }",
        "f { let mut a = p.name; let b = std::mem::take(&mut a); sqlx::query(&b); }",
        "f { let (mut a, mut b) = (x(), p.name); std::mem::swap(&mut a, &mut b); sqlx::query(&a); }",
        "f { let mut a: Option<String> = Some(p.name); let b = a.replace(x()); sqlx::query(&b); }",
        "f { let mut a: Option<String> = None; a.replace(p.name); sqlx::query(&a); }",
        "f { let mut a: Option<String> = None; let b = a.insert(p.name); sqlx::query(b); }",
        "f { let a: Cell<String> = x(); a.replace(p.name); sqlx::query(&a.take()); }",
        "f { let mut a: HashMap<u8, String> = x(); a.insert(1, p.name); sqlx::query(&a[&1]); }",
        "f { let mut a: HashMap<u8, String> = x(); a.insert(1, p.name); sqlx::query(&a.insert(1, x())); }",
        "f { let a: String = x(); let b = a.replace(\"a\", &p.name); sqlx::query(&b); }",
        "f { let mut u = U { a: p.name, b: x() }; let v = std::mem::take(&mut u); sqlx::query(&v.a); }",
        "f { let (mut u, v) = (U::new(), U { a: p.name, b: x() }); std::mem::replace(&mut u, v); sqlx::query(&u.a); }",
        "f { let mut a: HashSet<String> = x(); let b = a.replace(p.name); sqlx::query(&b); }",
        // Who knows what these types do.
        "f { let a = x(); let b = a.replace(p.name); sqlx::query(&b); }",
        "f { let a = x(); let b = a.insert(1, p.name); sqlx::query(&b); }",
        "use other::replace; f { let b = replace(&mut x(), p.name); sqlx::query(&b); }",
        "struct S; impl S { fn replace(&self, a: String) -> String { a } } f { sqlx::query(&S.replace(p.name)); }",
    ]);
    none_are_found(&[
        "f { let mut a = x(); let b = std::mem::replace(&mut a, p.name); sqlx::query(&b); }",
        "use std::mem; f { let mut a = x(); let b = mem::replace(&mut a, p.name); sqlx::query(&b); }",
        "f { let mut a: Option<String> = None; let b = a.replace(p.name); sqlx::query(&b); }",
        "f { let a: Cell<String> = x(); let b = a.replace(p.name); sqlx::query(&b); }",
        "f { let a: RefCell<String> = x(); let b = a.replace(p.name); sqlx::query(&b); }",
        "f { let mut a: HashMap<u8, String> = x(); let b = a.insert(1, p.name); sqlx::query(&b); }",
        "f { let mut u = U { a: p.name, b: x() }; let v = std::mem::take(&mut u); sqlx::query(&v.b); }",
        "f { let (mut u, v) = (y(), U { a: p.name, b: x() }); std::mem::replace(&mut u, v); sqlx::query(&u.b); }",
        "enum S { One(M), Two } struct M { a: String }
        fn f(s: &mut S, Query(p): Query<P>) {
            let S::One(old) = std::mem::replace(s, S::One(M { a: p.name })) else { return };
            sqlx::query(&old.a);
        }",
    ]);
}

/// `mem::take` leaves an empty value, and `mem::replace` another one.
#[test]
fn nothing_is_left_after_it_was_taken() {
    none_are_found(&[
        "f { let mut a = p.name; let b = std::mem::take(&mut a); sqlx::query(&a); }",
        "use std::mem; f { let mut a = p.name; mem::take(&mut a); sqlx::query(&a); }",
        "f { let mut a = p.name; let b = std::mem::replace(&mut a, x()); sqlx::query(&a); }",
        "f { let mut a = Some(p.name); let b = a.take(); sqlx::query(&a); }",
        "f { let mut a: Option<String> = Some(p.name); a.replace(x()); sqlx::query(&a); }",
        "f { let mut a: Option<String> = Some(p.name); a.insert(x()); sqlx::query(&a); }",
    ]);
    all_are_found(&[
        "f { let mut a: Option<String> = Some(p.name); let b = a.take(); sqlx::query(&b); }",
        "f { let mut a: Option<String> = Some(x()); a.replace(p.name); sqlx::query(&a); }",
        "f { let mut a: Option<String> = Some(x()); a.insert(p.name); sqlx::query(&a); }",
        "f { let mut a = p.name; if x() { std::mem::take(&mut a); } sqlx::query(&a); }",
        // The others in the list are still there.
        "f { let mut a = vec![p.name]; std::mem::take(&mut a[0]); sqlx::query(&a[1]); }",
        // Only a reference or a copy is gone.
        "f { let mut a = Some(p.name); a.as_mut().take(); sqlx::query(&a); }",
        "f { let mut a = Some(p.name); a.as_deref_mut().take(); sqlx::query(&a); }",
        "f { let mut a = Some(p.name); a.clone().take(); sqlx::query(&a); }",
        "f { let mut a = Some(p.name); std::mem::take(&mut a.as_mut()); sqlx::query(&a); }",
        // These do something else.
        "f { let mut a = p.name; let b = a.replace('x', y()); sqlx::query(&a); }",
        "f { let mut a = p.name; let b = other::mem::take(&mut a); sqlx::query(&a); }",
        "struct Q { x: String } impl Q { fn take(&mut self) {} } f { let mut a = Q { x: p.name }; a.take(); sqlx::query(&a.x); }",
    ]);
}

/// Only one of the patterns fits, so the second does not replace what the first one gives.
#[test]
fn a_name_can_be_in_two_patterns() {
    let code = |pattern: &str, read: &str| {
        format!(
            "enum E {{ Full(String), Named {{ inner: String, id: String }}, None }}
            f {{ let e = {pattern}; let v = match e {{ {read}, _ => x() }}; sqlx::query(&v); }}"
        )
    };
    let both = "E::Full(v) | E::Named { inner: v, .. } => v";
    all_are_found(&[
        &code("E::Full(p.name)", both),
        &code("E::Named { inner: p.name, id: x() }", both),
        "f { if let Ok(v) | Err(v) = convert(&p.name) { sqlx::query(&v); } }",
    ]);
    none_are_found(&[
        &code("E::Named { inner: x(), id: p.name }", both),
        &code("E::Full(p.name)", "E::None | E::Named { .. } => x()"),
    ]);
}

#[test]
fn all_of_a_text_is_as_safe_as_the_text() {
    none_are_found(&["f { if [\"a\", \"b\"].contains(&&p.name[..]) { sqlx::query(&p.name); } }"]);
    all_are_found(&["f { if [\"a\", \"b\"].contains(&&p.name[1..]) { sqlx::query(&p.name); } }"]);
}

#[test]
fn a_function_can_be_in_a_variable() {
    let both = "fn first(a: String, b: String) -> String { a } fn other(a: String, b: String) -> String { b }";
    let code = |code: &str| format!("{both} f {{ {code} sqlx::query(&v); }}");
    all_are_found(&[
        &code("let run = first; let v = run(p.name, x());"),
        &code("let run: fn(String, String) -> String = first; let v = run(p.name, x());"),
        &code("let run = if x() { first } else { other }; let v = run(x(), p.name);"),
        &code("let run = load(); let v = run(x(), p.name);"),
        &code("let v = (|a, b| a)(p.name, x());"),
    ]);
    none_are_found(&[
        &code("let run = first; let v = run(x(), p.name);"),
        &code("let v = (|a, b| a)(x(), p.name);"),
    ]);
}

/// A rule that asks which data gets somewhere needs all of it.
#[test]
fn each_source_can_have_its_own_route() {
    let count = |taint: Taint, code: &str| {
        let code = format!("fn one() -> S {{ go() }} fn two() -> S {{ go() }} {code}");
        look(
            &taint.source(call("crate::one")).source(call("crate::two")),
            &code,
        )
        .routes
        .len()
    };
    let taint = || Taint::new().sink(call("sink").arg(0));
    for code in [
        r#"fn f() { let a = one(); let b = two(); sink(format!("{a}{b}")); }"#,
        "fn f() { let a = match x { 1 => one(), _ => two() }; sink(a); }",
        "fn pick() -> S { if x { return one(); } two() } fn f() { sink(pick()); }",
        "fn end(a: S) { sink(a); } fn f() { end(one()); end(two()); }",
        "fn add(a: S, b: S) -> S { a + b } fn f() { sink(add(one(), two())); }",
        "fn fill(a: &mut S) { a.push(one()); a.push(two()); } fn f() { let mut a = S::new(); fill(&mut a); sink(a); }",
        "fn each(run: impl Fn(S)) { run(one()); run(two()); } fn f() { each(|a| sink(a)); }",
    ] {
        assert_eq!(count(taint().every_source(), code), 2, "{code}");
    }
    let once = "fn f() { let a = one(); let b = a + a; sink(b); }";
    assert_eq!(count(taint().every_source(), once), 1);
}

/// There is a limit for each function, and the first sinks must not use up all of it.
#[test]
fn every_sink_has_a_route_before_one_has_all() {
    let sources: Vec<String> = (0..60).map(|n| format!("let a{n} = one();")).collect();
    let all: Vec<String> = (0..60).map(|n| format!("a{n}")).collect();
    let sinks = format!("sink(({}));", all.join(", ")).repeat(60);
    let code = format!("fn f() {{ {} {sinks} }}", sources.concat());
    let taint = Taint::new().source(call("one")).sink(call("sink"));
    let few = look(&taint, &code);
    assert_eq!((few.routes.len(), few.skipped.len()), (60, 0));
    let outcome = look(&taint.every_source(), &code);
    let ends = outcome.routes.iter().filter_map(|route| route.stops.last());
    let ends: std::collections::HashSet<_> = ends.map(|stop| stop.place).collect();
    assert_eq!((ends.len(), outcome.routes.len()), (60, 1_000));
    // The manifest says that something was left out.
    assert_eq!(outcome.skipped.len(), 1);
}

/// Where something is in a list is not what the list has, and `limit` gives what `take` got.
#[test]
fn a_place_in_a_list_and_a_limit() {
    let taint = Taint::new().source(call("one")).sink(call("sink"));
    let found = |code: &str| {
        let start = "use std::io::{self, Read}; struct Db; struct Part;
            impl Db { fn take(self, n: u64) -> Part { Part } fn binary_search(&self, n: &u64) -> u64 { *n } }
            impl Part { fn limit(&self) -> u64 { 5 } }";
        let code = format!("{start} fn f(mut r: impl Read, buf: &mut [u8], db: Db) {{ {code} }}");
        look(&taint, &code).routes.len()
    };
    for code in [
        "let all = [one()]; sink(all.partition_point(|n| *n < 4));",
        "let all = [one()]; sink(all.binary_search(&4).unwrap());",
        "let all = [one()]; sink(all.binary_search_by(|n| n.cmp(&4)).unwrap_or(0));",
        "let all = [one()]; if let Err(at) = all.binary_search_by_key(&4, |n| *n) { sink(at); }",
        "let all = [one()]; sink(all.iter().rposition(|n| *n == 4).unwrap());",
        "let mut part = r.take(one()); sink(part.read(buf).unwrap());",
        "sink(db.take(one()).limit());",
    ] {
        assert_eq!(found(code), 0, "{code}");
    }
    for code in [
        "let all = [one()]; sink(all[all.partition_point(|n| *n < 4)]);",
        "sink(db.binary_search(&one()));",
        "sink(io::repeat(0).take(one()).limit());",
        "let part = r.take(one()); sink(part.limit());",
        "let n = one(); let part = r.by_ref().take(n); sink(part.limit() as usize);",
    ] {
        assert_eq!(found(code), 1, "{code}");
    }
}
