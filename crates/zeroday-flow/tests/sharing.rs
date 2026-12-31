//! Checks values that several parts of the code can change.

mod support;

use support::{all_are_found, full, look, none_are_found, sql};
use zeroday_flow::call;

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
        // The worker is a function of its own.
        "async fn work(rx: Receiver<S>) { sqlx::query(&rx.recv().await); }
        f { let (tx, rx) = channel(8); tokio::spawn(work(rx)); tx.send(p.name).await; }",
        "async fn work(rx: Receiver<S>) { sqlx::query(&rx.recv().await); }
        async fn feed(tx: Sender<S>, p: P) { tx.send(p.name).await; }
        f { let (tx, rx) = channel(8); tokio::join!(work(rx), feed(tx, p)); }",
        "struct W { rx: Receiver<S> } impl W { async fn run(self) { sqlx::query(&self.rx.recv()); } }
        f { let (tx, rx) = channel(8); let w = W { rx }; tokio::spawn(w.run()); tx.send(p.name); }",
        "struct W { rx: Receiver<S> } impl W { fn new(rx: Receiver<S>) -> Self { W { rx } }
            async fn run(self) { sqlx::query(&self.rx.recv()); } }
        f { let (tx, rx) = channel(8); let w = W::new(rx); spawn(async move { w.run().await }); tx.send(p.name); }",
        "f { let (tx, _) = broadcast::channel(8); let mut rx = tx.subscribe();
        spawn(async move { sqlx::query(&rx.recv().await); }); tx.send(p.name); }",
        // It goes on for as long as the server runs.
        "f { let (tx, mut rx) = channel(8); spawn(async move { sqlx::query(&rx.recv()); });
        loop { tx.send(p.name).await; } }",
        // The worker is in a block of its own.
        "f { Box::pin(async move { let (tx, rx) = channel(8);
        spawn(async move { sqlx::query(&rx.recv()); }); tx.send(p.name); }) }",
    ]);
    none_are_found(&[
        // It runs before the data is there.
        "f { let q = Mutex::new(S::new()); list().map(|x| sqlx::query(&q.lock())); q.lock().push(&p.name); }",
        "fn see(q: &S) { sqlx::query(q); }
        f { let q = Mutex::new(S::new()); see(&q.lock()); q.lock().push(&p.name); }",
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
        "fn fill(q: &mut S, x: &str) { let mut e = q.get_mut(0).unwrap(); e.push(x); }",
        "fn fill(q: &mut S, x: &str) { let mut l = q.into_iter(); l.next().unwrap().push(x); }",
        "fn fill(q: &mut S, x: &str) { let mut t = q.get_or_insert_with(S::new); t.push(x); }",
        "fn fill(q: &mut S, x: &str) { let mut l = q.iter_mut().map(|t| &mut t.a); l.next().unwrap().push(x); }",
        "impl S { fn list(&mut self) -> &mut T { &mut self.t } }
        fn fill(q: &mut S, x: &str) { let mut l = q.list(); l.push(x); }",
        "fn fill(q: &mut S, x: &str) { let mut w = csv::WriterBuilder::new().from_writer(q); w.write(x); }",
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

/// A type can hide that it has a `&mut` in it.
#[test]
fn what_a_function_gives_back_can_be_a_hidden_part() {
    let wrap = "struct Wrap<T> { row: T }";
    let make = |own: &str, call: &str| {
        format!(
            "struct Row {{ name: String }} struct Opts {{ row: Row }} {own}
            fn f(Query(p): Query<P>, opts: &mut Opts) {{
                let mut new = {call}; new.row.name = p.name; sqlx::query(&opts.row.name); }}"
        )
    };
    let count = |code: &String| look(&sql(), code).routes.len();
    for (own, call) in [
        (
            "impl<T> Wrap<T> { fn new(row: T) -> Self { Wrap { row } } }",
            "Wrap::new(&mut opts.row)",
        ),
        (
            "impl<T> Wrap<T> { fn new(row: T) -> Option<Self> { x(row) } }",
            "Wrap::new(&mut opts.row).unwrap()",
        ),
        (
            "trait Same { fn same(self) -> Self; }
            impl Same for &mut Row { fn same(self) -> Self { self } }",
            "Wrap { row: Same::same(&mut opts.row) }",
        ),
        (
            "fn load(row: &'static mut Row) -> &'static mut Row { row }",
            "Wrap { row: load(&mut opts.row) }",
        ),
        (
            "struct Page { row: &'static mut Row } fn load(row: &mut Row) -> Page { x(row) }",
            "load(&mut opts.row)",
        ),
        (
            "fn load(row: &mut Row) -> Vec<part!(Row)> { x(row) }",
            "load(&mut opts.row)[0]",
        ),
        (
            "trait Store { type Row; } struct Page<S: Store> { row: S::Row }
            fn load(row: &mut Row) -> Page<A> { x(row) }",
            "load(&mut opts.row)",
        ),
        (
            "fn load(row: &mut Row) -> mlua::Value { x(row) }",
            "load(&mut opts.row)",
        ),
    ] {
        let code = make(&format!("{wrap} {own}"), call);
        assert_eq!(count(&code), 1, "{code}");
    }
    let own = "impl Wrap<Row> { fn new(row: &mut Row) -> Self { x(row) } }";
    let code = make(&format!("{wrap} {own}"), "Wrap::new(&mut opts.row)");
    assert_eq!(count(&code), 0, "{code}");
}

/// `messages.push(x)` changes `opts` if `messages` is a part of it. For a new list it is not.
#[test]
fn what_a_function_gives_back_can_be_new() {
    let with = |own: &str, load: &str| {
        format!(
            "struct Row {{ name: String }} struct Opts {{ row: Row, stop: Arc<Mutex<bool>> }} {own}
            {load} {{ make(row) }} impl Row {{ {load} {{ make(row) }} }}
            fn f(Query(p): Query<P>, opts: &mut Opts) {{
                let mut all = load(&mut opts.row); all.push(p.name); sqlx::query(&opts.row.name); }}
            fn g(Query(p): Query<P>, opts: &mut Opts) {{
                loop {{ let mut all = Row::load(&mut opts.row); sqlx::query(&opts.row.name); all.push(p.name); }} }}"
        )
    };
    let count = |code: &String| look(&sql(), code).routes.len();
    for (own, load) in [
        ("", "fn load(row: &mut Row) -> Vec<String>"),
        (
            "",
            "async fn load(row: &mut Row) -> Option<HashMap<String, Vec<u8>>>",
        ),
        ("", "fn load(row: &mut Row) -> Row"),
        (
            "enum E { Bad(Row), No } type Result<T> = std::result::Result<T, E>;",
            "fn load(row: &mut Row) -> Result<Vec<Row>>",
        ),
        (
            "struct Page<T> { all: Vec<T>, next: Option<u64> }",
            "fn load(row: &mut Row) -> Page<Row>",
        ),
    ] {
        let code = with(own, load);
        assert_eq!(count(&code), 0, "{code}");
    }
    for (own, load) in [
        ("", "fn load(row: &mut Row) -> &mut String"),
        ("", "fn load(row: &mut Row) -> Vec<&mut String>"),
        ("", "fn load(row: &mut Row) -> *mut Row"),
        ("", "fn load(row: &mut Row) -> Box<dyn Write + '_>"),
        ("", "fn load(row: &mut Row) -> impl Write"),
        ("", "fn load<T: From<Row>>(row: &mut Row) -> T"),
        ("", "fn load(row: &mut Row) -> Arc<Mutex<Row>>"),
        // Nobody says what is in these.
        ("", "fn load(row: &mut Row) -> Other"),
        (
            "struct Part { a: Receiver<Row> }",
            "fn load(row: &mut Row) -> Part",
        ),
        (
            "struct Part<'a> { a: &'a mut Row }",
            "fn load(row: &mut Row) -> Part<'_>",
        ),
        (
            "struct Part<'a> { a: &'a mut Row }",
            "fn load(row: &mut Row) -> Part",
        ),
        (
            "struct Part { a: *mut Row }",
            "fn load(row: &mut Row) -> Part",
        ),
        (
            "struct Part { a: *mut Row } struct More { all: Vec<Part> }",
            "fn load(row: &mut Row) -> More",
        ),
        (
            "type Part<'a> = &'a mut Row;",
            "fn load(row: &mut Row) -> Part",
        ),
    ] {
        let code = with(own, load);
        assert_eq!(count(&code), 2, "{code}");
    }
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
    assert_eq!(
        handler("let s = web::Data::new(Store::new()); s.add(&p.name); s.run();"),
        1
    );
    assert_eq!(
        handler(
            "let s = other::Shared::new(Store::new()); let t = s.clone(); t.add(&p.name); s.run();"
        ),
        1
    );
    // Nothing is written.
    assert_eq!(handler("s.see(&p.name); s.run();"), 0);
    // The type of what is in the lock does not matter.
    let any = "struct Any<T> { q: Mutex<T> } impl<T> Any<T> {
        fn add(&self, x: &str) { self.q.lock().unwrap().push_str(x); }
        fn run(&self) { sqlx::query(&self.q.lock().unwrap()); } }
        fn f(Query(p): Query<P>, s: &Any<S>) { s.add(&p.name); s.run(); }";
    assert_eq!(look(&sql(), any).routes.len(), 1);
    // It is inside another type.
    let outer = "struct App { store: Store } fn note(app: &App, x: &str) { app.store.add(x); }
        fn f(Query(p): Query<P>, app: &App) { note(app, &p.name); app.store.run(); }";
    assert_eq!(with(outer), 1);
    // Another thread had an error while it had the lock.
    all_are_found(&[
        "fn add(m: &Mutex<S>, x: &str) { let mut g = m.lock().unwrap_or_else(|e| e.into_inner()); g.push(x); }
        f { let m = Mutex::new(S::new()); add(&m, &p.name); sqlx::query(&m.lock().unwrap()); }",
    ]);
}

/// Code that we cannot read can only change what it could change in Rust.
#[test]
fn a_shared_object_that_others_get() {
    let with = |ty: &str, input: &str, body: &str| {
        format!(
            "struct Api {{ url: String, more: {ty} }}
            fn f(Query(p): Query<P>, {input}) {{ {body} sqlx::query(&api.url); }}"
        )
    };
    let none = [
        ("u8", "api: Arc<Api>", "lib::go(&api, p.name);"),
        ("u8", "api: Arc<Api>", "lib::go(api.clone(), p.name);"),
        ("u8", "api: &Api", "api.unknown(p.name);"),
        (
            "Arc<Other>",
            "s: Arc<State>",
            "let api = s.api.clone(); lib::go(&api, p.name);",
        ),
        // Only its own methods can write to a `Mutex` in there.
        (
            "Mutex<u8>",
            "s: Arc<State>",
            "let api = s.api.clone(); api.unknown(p.name);",
        ),
        (
            "Mutex<u8>",
            "State(s): State<Arc<State>>",
            "let api = s.api.clone(); api.unknown(p.name);",
        ),
        (
            "Mutex<u8>",
            "State(State { api: own, .. }): State<State>",
            "let api = own.clone(); api.unknown(p.name);",
        ),
        // It only gets a copy of a number.
        (
            "Mutex<u8>",
            "s: &State",
            "let api = &s.api; let part: Part = api.load(); lib::go(part.size, p.name);",
        ),
        (
            "Mutex<u8>",
            "s: &State",
            "let api = &s.api; let part: Part = api.load(); let n = part.size; lib::go(n, p.name);",
        ),
    ];
    let found = [
        (
            "Mutex<u8>",
            "s: &State",
            "let api = &s.api; let part: Count = api.load(); lib::go(part.count, p.name);",
        ),
        (
            "Mutex<u8>",
            "s: &State",
            "let api = &s.api; let part: Part = api.load(); lib::go(&part.api, p.name);",
        ),
        ("u8", "mut api: Api", "lib::go(&mut api, p.name);"),
        ("u8", "api: &mut Api", "api.unknown(p.name);"),
        (
            "u8",
            "api: Arc<Mutex<Api>>",
            "lib::go(&api, p.name); let api = api.lock().unwrap();",
        ),
        (
            "Mutex<u8>",
            "Wrap(mut s): Wrap<State>",
            "let api = s.api.clone(); api.unknown(p.name);",
        ),
        (
            "Mutex<u8>",
            "Wrap(s): Wrap<&mut State>",
            "let api = s.api.clone(); api.unknown(p.name);",
        ),
        (
            "Mutex<u8>",
            "s: u8",
            "let Wrap(ref mut api) = new_api(); lib::go(api, p.name);",
        ),
    ];
    let code = |(ty, input, body): (&str, &str, &str)| {
        let more = "struct State { api: Arc<Api> } struct Other;
            struct Part { size: u64, api: Arc<Api> } struct Count { count: &'static mut u64 }";
        format!("{} {more}", with(ty, input, body))
    };
    none_are_found(&none.map(code).each_ref().map(String::as_str));
    all_are_found(&found.map(code).each_ref().map(String::as_str));
}

/// An object can have a `&mut` in it, also where its type only says `W`.
#[test]
fn an_object_that_writes_into_another_one() {
    all_are_found(&[
        "struct Out<W> { to: W } impl<W: Write> Out<W> { fn new(to: W) -> Self { Out { to } } }
        f { let mut s = Vec::new(); let out = Out::new(&mut s); lib::write(&p.name, out); sqlx::query(&s); }",
        "struct Out<W> { to: W } impl<W: Write> Out<W> { fn new(to: W) -> Self { Out { to } } }
        f { let mut s = Vec::new(); p.name.serialize(Out::new(&mut s)); sqlx::query(&s); }",
        "struct Out<'a> { to: &'a mut Vec<u8> } impl<'a> Out<'a> { fn new(to: &'a mut Vec<u8>) -> Self { Out { to } } }
        f { let mut s = Vec::new(); let out = Out::new(&mut s); lib::write(&p.name, out); sqlx::query(&s); }",
    ]);
}

/// Code of others can call the methods of a trait that it knows.
#[test]
fn an_object_that_others_call() {
    let with = |of: &str| {
        format!(
            "#[derive(Clone)] struct Page {{ q: Arc<Mutex<String>> }}
            impl Page {{ fn new() -> Self {{ Page {{ q: Default::default() }} }} }}
            impl {of} for Page {{ fn text(&self, x: &str) {{ self.q.lock().unwrap().push_str(x); }} }}
            f {{ let page = Page::new(); lib::read(&p.name, page.clone()); sqlx::query(&page.q.lock().unwrap()); }}"
        )
    };
    all_are_found(&[&with("lib::Visitor")]);
    // Nobody else knows this trait.
    none_are_found(&[&(with("Visitor") + " trait Visitor { fn text(&self, x: &str); }")]);
}

#[test]
fn weak_pointers() {
    let with = |field: &str| {
        format!(
            "use std::sync::{{Arc, Mutex}};
            struct Api {{ name: Mutex<String>, url: String }}
            impl Api {{ fn set(self: &Arc<Self>, name: String) {{
                *self.name.lock().unwrap() = name;
                let weak = Arc::downgrade(self);
                let Some(api) = weak.upgrade() else {{ return; }};
                sqlx::query(&api.{field});
            }} }}
            fn f(Query(p): Query<P>, api: Arc<Api>) {{ api.set(p.name); }}"
        )
    };
    none_are_found(&[&with("url")]);
    all_are_found(&[&with("name.lock().unwrap()")]);
}

/// A path keeps three fields, and what is behind them counts as one.
#[test]
fn a_shared_field_can_be_deep_inside() {
    let with = |to: &str, show: &str| {
        format!(
            "struct App {{ a: A, id: S }} struct A {{ b: B, id: S }} struct B {{ c: C, id: S }}
             struct C {{ all: DashMap<S, S>, id: S }}
             impl App {{ fn put(&self, s: S) {{ self.{to}.insert(x(), s); }} }}
             f {{ let a: App = load(); a.put(p.name); sqlx::query(a.{show}); }}"
        )
    };
    let all = "a.b.c.all";
    all_are_found(&[&with(all, "a.b.c.all.get(&x())")]);
    none_are_found(&[&with(all, "id"), &with(all, "a.id"), &with(all, "a.b.id")]);
}

/// What comes out of an `ArcSwap` has a type, so nobody has to guess which `unpack` this is.
#[test]
fn an_arc_swap_gives_away_what_is_in_it() {
    let with = |before: &str, given: &str| {
        format!(
            "use arc_swap::ArcSwap; struct App {{ dir: S, id: S }} struct Web {{ apps: ArcSwap<Vec<App>> }}
             impl App {{ fn unpack(&self, from: &str, n: u8) {{ sqlx::query(&self.dir); }} }}
             f {{ let web: Web = load(); {before}
                 for app in web.apps.load().as_ref() {{ app.unpack({given}, 1); }} }}"
        )
    };
    let fill = |dir: &str, id: &str| {
        format!("web.apps.store(Arc::new(vec![App {{ dir: {dir}, id: {id} }}]));")
    };
    all_are_found(&[&with(&fill("p.name", "x()"), "x()")]);
    none_are_found(&[&with("", "&p.name"), &with(&fill("x()", "p.name"), "x()")]);
    // The same for one that can be empty.
    let maybe = |shown: &str| {
        format!(
            "use arc_swap::ArcSwapOption; struct App {{ dir: S, id: S }} struct Web {{ app: ArcSwapOption<App> }}
             f {{ let web: Web = load(); web.app.store(Some(Arc::new(App {{ dir: p.name, id: x() }})));
                 if let Some(app) = web.app.load_full() {{ sqlx::query(&app.{shown}); }} }}"
        )
    };
    all_are_found(&[&maybe("dir")]);
    none_are_found(&[&maybe("id")]);
    let new = |shown: &str| {
        format!(
            "use arc_swap::ArcSwap; struct App {{ dir: S, id: S }}
             f {{ let app = ArcSwap::from_pointee(App {{ dir: p.name, id: x() }});
                 sqlx::query(&app.load().{shown}); }}"
        )
    };
    all_are_found(&[&new("dir")]);
    none_are_found(&[&new("id")]);
}

/// Such a field changes in a method with a `&self` too.
#[test]
fn a_method_can_fill_a_field_that_needs_no_mut() {
    let with = |ty: &str, put: &str, show: &str| {
        format!(
            "struct App {{ all: {ty}, other: {ty}, id: String }}
            impl App {{ fn put(&self, s: S) {{ {put} }} fn show(&self) {{ {show} }} }}
            f {{ let a: App = load(); a.put(p.name); a.show(); }}"
        )
    };
    let map = "dashmap::DashMap<S, S>";
    let values = "for e in self.all.iter() { sqlx::query(e.value()); }";
    let keys = "for e in self.all.iter() { sqlx::query(e.key()); }";
    all_are_found(&[
        &with(map, "self.all.insert(x(), s);", values),
        &with(map, "self.all.insert(s, x());", keys),
        &with(map, "self.all.entry(x()).or_insert(s);", values),
        &with(
            "std::sync::OnceLock<S>",
            "self.all.get_or_init(|| s);",
            "sqlx::query(self.all.get());",
        ),
        &with(
            "std::cell::Cell<S>",
            "self.all.set(s);",
            "sqlx::query(self.all.take());",
        ),
        &with(map, "self.all.get_mut(&x()).unwrap().push_str(&s);", values),
        &with(
            "std::cell::RefCell<Vec<S>>",
            "self.all.borrow_mut().push(s);",
            "sqlx::query(self.all.borrow().first());",
        ),
        &with(
            "dashmap::DashSet<S>",
            "self.all.insert(s);",
            "for e in self.all.iter() { sqlx::query(e.key()); }",
        ),
        &with(
            "std::cell::RefCell<S>",
            "self.all.replace(s);",
            "sqlx::query(self.all.borrow());",
        ),
        &with(
            "Arc<arc_swap::ArcSwap<S>>",
            "self.all.store(s.into());",
            "sqlx::query(self.all.load());",
        ),
    ]);
    none_are_found(&[
        &with(map, "self.all.insert(s, x());", values),
        &with(map, "self.all.get(&s);", values),
        &with(map, "self.all.get(&s);", keys),
        &with(map, "self.all.contains_key(&s);", keys),
        &with(map, "self.other.insert(x(), s);", values),
        // A `String` cannot change there.
        &with(map, "self.id.look(s);", "sqlx::query(&self.id);"),
        // The library gets it, but only a method of its own writes something into it.
        &with(
            "Arc<arc_swap::ArcSwap<S>>",
            "lib::run(s, self.all.clone());",
            "sqlx::query(self.all.load());",
        ),
        &with(
            "Arc<arc_swap::ArcSwap<S>>",
            "self.all.load().look(s);",
            "sqlx::query(self.all.load());",
        ),
        // This one is yours, and its `insert` does nothing.
        &format!(
            "struct DashMap<K, V> {{ k: K, v: V }} impl<K, V> DashMap<K, V> {{ fn insert(&self, k: K, v: V) {{}} }} {}",
            with("DashMap<S, S>", "self.all.insert(x(), s);", values)
        ),
        // Its data changes after a `lock()`, and not here.
        &with(
            "Arc<std::sync::Mutex<S>>",
            "self.all.look(s);",
            "sqlx::query(self.all.name());",
        ),
    ]);
}

/// After `let all = self.all.clone()` for an `Arc`, both are the same map. This is how data gets
/// into a task that runs later.
#[test]
fn a_clone_of_a_shared_field_is_the_same_one() {
    let with = |ty: &str, put: &str, show: &str| {
        format!(
            "use dashmap::DashMap; use std::sync::{{Arc, Mutex}};
             struct App {{ all: {ty}, other: {ty}, id: String }}
             fn fill(text: &Mutex<String>, s: S) {{ *text.lock().unwrap() = s; }}
             fn show(all: Arc<DashMap<u8, String>>) {{ for e in all.iter() {{ sqlx::query(e.value()); }} }}
             impl App {{ fn put(&self, s: S) {{ {put} }} fn show(&self) {{ {show} }} }}
             f {{ let a: App = load(); a.put(p.name); a.show(); }}"
        )
    };
    let map = |put: &str| {
        let show = "for e in self.all.iter() { sqlx::query(e.value()); }";
        with("Arc<DashMap<u8, String>>", put, show)
    };
    let lock = |put: &str| {
        let show = "sqlx::query(&*self.all.lock().unwrap());";
        with("Arc<Mutex<String>>", put, show)
    };
    let id = |put: &str| with("Arc<Mutex<String>>", put, "sqlx::query(&self.id);");
    let both = |start: &str| {
        [
            map(&format!("{start} all.insert(1, s);")),
            map(&format!("{start} *all.get_mut(&1).unwrap() = s;")),
            map(&format!("{start} all.entry(1).or_insert(s);")),
            map(&format!("{start} all.try_entry(1).unwrap().or_insert(s);")),
            map(&format!(
                "{start} let mut one = all.get_mut(&1).unwrap(); one.push_str(&s);"
            )),
            map(&format!(
                "{start} spawn(async move {{ all.insert(1, s); }});"
            )),
            lock(&format!("{start} *all.lock().unwrap() = s;")),
            lock(&format!(
                "{start} let mut text = all.lock().unwrap(); text.push_str(&s);"
            )),
            lock(&format!(
                "{start} spawn(async move {{ all.lock().unwrap().push_str(&s); }});"
            )),
            lock(&format!("{start} fill(&all, s);")),
        ]
    };
    let found = [
        both("let all = self.all.clone();"),
        both("let all = Arc::clone(&self.all);"),
        both("let all = &self.all;"),
    ];
    let found: Vec<&str> = found.iter().flatten().map(String::as_str).collect();
    all_are_found(&found);
    all_are_found(&[
        &map("self.all.clone().insert(1, s);"),
        &map("self.all.as_ref().insert(1, s);"),
        &map("let app = self.clone(); app.all.insert(1, s);"),
        &lock("let app = self.clone(); app.all.lock().unwrap().push_str(&s);"),
        &lock("let all = Clone::clone(&self.all); all.lock().unwrap().push_str(&s);"),
        &lock(
            "let mut app: App = x(); app.other = self.all.clone(); app.other.lock().unwrap().push_str(&s);",
        ),
        &lock("lib::wrap(self.all.clone()).lock().unwrap().push_str(&s);"),
        // What goes into the field later is in the clone too.
        &map("let all = self.all.clone(); self.all.insert(1, s); show(all);")
            .replace("a.show();", ""),
        &with(
            "Arc<arc_swap::ArcSwap<String>>",
            "let all = self.all.clone(); all.store(s.into());",
            "sqlx::query(self.all.load());",
        ),
        &with(
            "Rc<RefCell<Vec<String>>>",
            "let all = self.all.clone(); all.borrow_mut().push(s);",
            "sqlx::query(self.all.borrow().first());",
        ),
    ]);
    none_are_found(&[
        &map("let all = self.other.clone(); all.insert(1, s);"),
        &map("let all = self.all.clone(); all.get(&s);"),
        &lock("let all = self.other.clone(); all.lock().unwrap().push_str(&s);"),
        // Nobody knows that this one writes anything.
        &map("lib::run(s, self.all.clone());"),
        &lock("lib::run(s, self.all.clone());"),
        &lock("let all = self.all.clone(); all.look(s);"),
        // These are copies.
        &lock("let mut text = self.all.lock().unwrap().clone(); text.push_str(&s);"),
        &lock("let mut text = self.all.lock().unwrap().to_string(); text.push_str(&s);"),
        &id("let mut text = self.id.clone(); text.push_str(&s);"),
        &id("let mut app = self.clone(); app.id.push_str(&s);"),
        &id("let mut app = self.clone(); app.id = s;"),
        &with(
            "DashMap<u8, String>",
            "let all = self.all.clone(); all.insert(1, s);",
            "for e in self.all.iter() { sqlx::query(e.value()); }",
        ),
    ]);
}

/// A clone has its own texts, whoever writes into them.
#[test]
fn the_plain_fields_of_a_clone_are_its_own() {
    let with = |put: &str, shown: &str| {
        format!(
            "use std::sync::{{Arc, Mutex}}; #[derive(Clone)] struct Info {{ name: S }}
             struct Row {{ id: S }} struct Raw {{ id: S }}
             #[derive(Clone)] struct Ctx {{ db: Arc<Mutex<String>>, row: Arc<Mutex<Row>>, user: String, all: Vec<String>, raw: Arc<Raw> }}
             impl Ctx {{
                 fn with(mut self, s: S) -> Self {{ self.user = s; self }}
                 fn set(&mut self, s: S) {{ self.user = s; }}
                 fn push(&mut self, s: S) {{ self.all.push(s); }}
                 fn read(&mut self) {{ self.user = lib::input(); }}
                 fn add(&self, s: S) {{ self.db.lock().unwrap().push_str(&s); }}
                 fn rename(&self, s: S) {{ self.row.lock().unwrap().id = s; }}
             }}
             fn set(ctx: &mut Ctx, s: S) {{ ctx.user = s; }}
             fn rename(row: &Mutex<Row>, s: S) {{ row.lock().unwrap().id = s; }}
             f {{ let c: Ctx = load(); {put} sqlx::query(&{shown}); }}"
        )
    };
    let count = |put, shown| {
        let sql = sql().source(call("lib::input"));
        look(&sql, &full(&with(put, shown))).routes.len()
    };
    for (put, own, first) in [
        ("let d = c.clone().with(p.name);", "d.user", "c.user"),
        ("let mut d = c.clone(); d.set(p.name);", "d.user", "c.user"),
        (
            "let mut d = c.clone(); d.push(p.name);",
            "d.all[0]",
            "c.all[0]",
        ),
        ("let mut d = c.clone(); d.read();", "d.user", "c.user"),
        (
            "let mut d = c.clone(); set(&mut d, p.name);",
            "d.user",
            "c.user",
        ),
    ] {
        assert_eq!(count(put, own), 1, "{put} {own}");
        assert_eq!(count(put, first), 0, "{put} {first}");
    }
    let (db, id) = ("c.db.lock().unwrap()", "c.row.lock().unwrap().id");
    for (put, first) in [
        ("let d = c.clone(); d.add(p.name);", db),
        ("let d = c.clone(); d.rename(p.name);", id),
        ("let row = c.row.clone(); rename(&row, p.name);", id),
        ("rename(&c.row, p.name);", id),
    ] {
        assert_eq!(count(put, first), 1, "{put} {first}");
        assert_eq!(count(put, "c.user"), 0, "{put}");
    }
}

/// Something with a lock in it can be in a list, a map or an `Option`.
#[test]
fn a_lock_in_a_list() {
    let with = |ty: &str, put: &str, show: &str| {
        format!(
            "use std::sync::{{Arc, Mutex}}; use std::collections::HashMap;
             struct App {{ all: {ty}, id: String }} impl App {{ fn put(&self, s: S) {{ {put} }} }}
             f {{ let a: App = load(); a.put(p.name); sqlx::query(&{show}); }}"
        )
    };
    let one = "a.all.get(&1).unwrap().lock().unwrap()";
    let (map, list) = ("HashMap<u8, Arc<Mutex<String>>>", "Vec<Arc<Mutex<String>>>");
    let option = "Option<Arc<Mutex<String>>>";
    let found = [
        (
            map,
            "self.all.get(&1).unwrap().lock().unwrap().push_str(&s);",
            one,
        ),
        (
            map,
            "let one = self.all.get(&1).unwrap().clone(); one.lock().unwrap().push_str(&s);",
            one,
        ),
        (
            list,
            "for one in &self.all { one.lock().unwrap().push_str(&s); }",
            one,
        ),
        (
            list,
            "self.all.first().unwrap().lock().unwrap().push_str(&s);",
            one,
        ),
        (
            option,
            "if let Some(one) = &self.all { one.lock().unwrap().push_str(&s); }",
            "a.all.unwrap().lock().unwrap()",
        ),
    ];
    let of = |all: &[(&str, &str, &str)]| -> Vec<String> {
        all.iter()
            .map(|(ty, put, show)| with(ty, put, show))
            .collect()
    };
    let all = of(&found);
    all_are_found(&all.iter().map(String::as_str).collect::<Vec<_>>());
    let others = of(&found.map(|(ty, put, _)| (ty, put, "a.id")));
    none_are_found(&others.iter().map(String::as_str).collect::<Vec<_>>());
}

/// Most types of a server have an `Arc` somewhere. That says nothing about what a method gives.
#[test]
fn what_a_method_gives_is_not_all_of_its_value() {
    let with = |put: &str, show: &str| {
        format!(
            "use std::sync::{{Arc, Mutex}}; struct Db {{ all: Arc<Mutex<String>>, id: String }}
             impl Db {{ fn delete(&self, s: S) {{ self.all.lock().unwrap().push_str(&s); }} }}
             struct App {{ db: Arc<Mutex<String>>, id: String }}
             impl App {{
                 fn db(&self) -> Db {{ Db {{ all: self.db.clone(), id: x() }} }}
                 fn client(&self) -> lib::Client {{ lib::connect(self.db.clone()) }}
                 fn put(&self, s: S) {{ {put} }} fn show(&self) {{ {show} }} }}
             f {{ let a: App = load(); a.put(p.name); a.show(); }}"
        )
    };
    let id = "sqlx::query(&self.id);";
    none_are_found(&[
        &with("self.db().delete(s);", id),
        &with("let db = self.db(); db.delete(s);", id),
        &with("self.client().delete(s);", id),
        &with("let mut client = self.client(); client.name = s;", id),
        &with("lib::run(self).insert(1, s);", id),
    ]);
}

/// `swap` puts something into an `ArcSwap` as `store` does, and keeps the fields apart.
#[test]
fn a_swap_keeps_the_fields_apart() {
    let with = |put: &str, shown: &str| {
        format!(
            "use arc_swap::ArcSwap; struct App {{ dir: S, id: S }} struct Web {{ app: ArcSwap<App> }}
             f {{ let web: Web = load(); web.app.{put}(Arc::new(App {{ dir: p.name, id: x() }}));
                 sqlx::query(&web.app.load().{shown}); }}"
        )
    };
    let rcu = |shown: &str| with("rcu", shown).replace("rcu(", "rcu(|old| ");
    all_are_found(&[&with("swap", "dir"), &with("store", "dir"), &rcu("dir")]);
    none_are_found(&[&with("swap", "id"), &with("store", "id"), &rcu("id")]);
}

/// Only what goes into the right field of a value gets to what that field points to.
#[test]
fn a_write_goes_where_its_field_points_to() {
    let with = |make: &str, put: &str, shown: &str| {
        format!(
            "struct Out<'a> {{ to: &'a mut String, other: &'a mut String, name: String }}
             impl<'a> Out<'a> {{
                 fn new(to: &'a mut String, other: &'a mut String) -> Self {{ Out {{ to, other, name: x() }} }}
                 fn write(&mut self, s: S) {{ self.to.push_str(&s); }}
                 fn rename(&mut self, s: S) {{ self.name = s; }}
             }}
             f {{ let mut one = x(); let mut two = x();
                 let mut out = {make}; {put} sqlx::query(&{shown}); }}"
        )
    };
    for make in [
        "Out { to: &mut one, other: &mut two, name: x() }",
        "Out::new(&mut one, &mut two)",
    ] {
        all_are_found(&[
            &with(make, "out.write(p.name);", "one"),
            &with(make, "out.write(p.name);", "out.to"),
            &with(make, "out.rename(p.name);", "out.name"),
            &with(make, "lib::fill(&mut out, p.name);", "one"),
        ]);
        none_are_found(&[
            &with(make, "out.write(p.name);", "two"),
            &with(make, "out.write(p.name);", "out.other"),
            &with(make, "out.rename(p.name);", "one"),
            &with(make, "out.rename(p.name);", "two"),
        ]);
    }
}

/// What a query gets goes to the database. It is not in the connection, and in nothing around that.
#[test]
fn what_a_query_gets_is_not_in_its_connection() {
    let count = |body: &str, last: &str| {
        // Only three fields are told apart, so the `table` is as far away as the `conn`.
        let code = format!(
            "use std::sync::Arc; use parking_lot::Mutex; use rusqlite::{{params, Connection}};
             struct Store {{ conn: Arc<Mutex<Connection>>, api: Arc<Mutex<lib::Client>>, table: String }}
             struct Cache {{ store: Store }} struct Audit {{ cache: Cache }} struct App {{ audit: Audit }}
             impl Store {{
                 fn find(&self, name: &str) {{ {body} }}
                 fn clear(&self) {{ {last} }}
             }}
             impl Cache {{
                 fn find(&self, name: &str) {{ self.store.find(name) }}
                 fn clear(&self) {{ self.store.clear() }}
             }}
             impl Audit {{
                 fn find(&self, name: &str) {{ self.cache.find(name) }}
                 fn clear(&self) {{ self.cache.clear() }}
             }}
             fn f(State(app): State<App>, Query(p): Query<P>) {{
                 app.audit.find(&p.name);
                 app.audit.clear();
             }}"
        );
        look(&sql(), &full(&code)).routes.len()
    };
    for body in [
        "self.conn.lock().execute(FIND, params![name]);",
        "let mut found = self.conn.lock().prepare(FIND).unwrap(); found.execute([name]);",
        "let mut conn = self.conn.lock(); let all = conn.transaction().unwrap(); all.execute(FIND, [name]);",
        "let conn = self.conn.clone(); let name = name.to_string();
         spawn_blocking(move || { conn.lock().prepare(FIND)?.query_map([name], read) });",
        "self.api.lock().send(name);",
    ] {
        assert_eq!(count(body, "sqlx::query(&self.table);"), 0, "{body}");
    }
    // This one keeps it.
    let body = "self.api.lock().set_url(name);";
    assert_eq!(count(body, "sqlx::query(self.api.lock().url());"), 1);
}

/// A `Clone` by hand, or a function that makes a new one around the same `Arc`.
#[test]
fn a_new_one_around_a_shared_one() {
    let count = |write: &str, shown: &str| {
        let code = format!(
            "use std::sync::{{Arc, Mutex}};
             struct Row {{ id: String, other: String }}
             struct Shared(Arc<Mutex<Row>>);
             impl Clone for Shared {{ fn clone(&self) -> Self {{ Shared(self.0.clone()) }} }}
             impl Shared {{
                 fn handle(&self) -> Self {{ Self(Arc::clone(&self.0)) }}
                 fn set(&self, s: S) {{ self.0.lock().unwrap().id = s; }}
             }}
             struct Pair(Shared, Mutex<Row>);
             enum Kind {{ One(Shared), Two(u8, Shared) }}
             fn two(one: &Shared) -> Kind {{ Kind::Two(1, one.clone()) }}
             struct App {{ row: Arc<Mutex<Row>> }}
             impl App {{ fn db(&self) -> Shared {{ Shared(self.row.clone()) }} }}
             f {{ let o: Shared = load(); let a: App = load(); {write} sqlx::query(&{shown}); }}"
        );
        look(&sql(), &full(&code)).routes.len()
    };
    let row = "o.0.lock().unwrap()";
    for write in [
        "let d = o.clone(); d.set(p.name);",
        "o.clone().set(p.name);",
        "let d = o.handle(); d.set(p.name);",
        "let d = Pair(o.clone(), load()); d.0.set(p.name);",
        "if let Kind::Two(_, d) = two(&o) { d.set(p.name); }",
    ] {
        assert_eq!(count(write, &format!("{row}.id")), 1, "{write}");
        assert_eq!(count(write, &format!("{row}.other")), 0, "{write}");
    }
    assert_eq!(count("a.db().set(p.name);", "a.row.lock().unwrap().id"), 1);
    // The other one is new.
    let write = "let d = Pair(o.clone(), load()); d.1.lock().unwrap().id = p.name;";
    assert_eq!(count(write, &format!("{row}.id")), 0);
}
