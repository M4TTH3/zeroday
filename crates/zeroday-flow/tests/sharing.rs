//! Checks values that several parts of the code can change.

mod support;

use support::{all_are_found, look, none_are_found, sql};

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
