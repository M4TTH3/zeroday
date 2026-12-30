//! Checks which of the project's own methods a call can go to.

mod support;

use support::{all_are_found, look, none_are_found, sql};

#[test]
fn own_methods_with_familiar_names() {
    let disk = "struct Disk; impl Disk { fn get(&self, k: &str) { sqlx::query(k); } }";
    let with = |code: &str| look(&sql(), &format!("{disk} {code}")).routes.len();
    for code in [
        "enum Store { Disk(Disk), No } fn f(Query(p): Query<P>, s: Store) {
            match s { Store::Disk(d) => d.get(&p.name), Store::No => {} } }",
        "struct Svc<S: Store> { store: S } impl<S: Store> Svc<S> {
            fn page(&self, Query(p): Query<P>) { self.store.get(&p.name) } }",
        "#[cfg(unix)] struct Quiet; impl Quiet { fn get(&self, k: &str) {} }
            enum Store { #[cfg(unix)] One(Quiet), #[cfg(windows)] One(Disk) }
            fn f(Query(p): Query<P>, s: Store) { match s { Store::One(x) => x.get(&p.name) } }",
        "struct Quiet; impl Quiet { fn get(&self, k: &str) {} } struct Data<T> { one: T, all: Vec<Disk> }
            fn f(Query(p): Query<P>, d: Data<Vec<Quiet>>) { for x in d.iter() { x.get(&p.name); } }",
        // `App` leads to a `Disk` with `Deref`.
        "struct App(Arc<Disk>); fn f(app: App, Query(p): Query<P>) { app.get(&p.name); }",
        // Nobody says where these types come from.
        "fn f<T: Store>(s: T, Query(p): Query<P>) { s.get(&p.name); }",
        "fn f(s: Generated, Query(p): Query<P>) { s.get(&p.name); }",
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
        "trait Run { fn run(&self, q: &str); } impl Run for sqlx::PgPool { fn run(&self, q: &str) { sqlx::query(q); } }
        f { let pool = sqlx::PgPool::connect(U).await?; pool.run(&p.name); }",
        "trait Run { fn run(&self, q: &str) { sqlx::query(q); } } impl Run for sqlx::PgPool {}
        f { let pool = sqlx::PgPool::connect(U).await?; pool.run(&p.name); }",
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
        "let c = { let mut b = reqwest::Client::builder(); b = b.timeout(1); b }.build()?;
        c.post(U).json(&p).send();",
        "axum::HttpResponse::Ok().body(p.name);",
        "let (tx, rx) = tokio::sync::mpsc::channel(8); let tx = tx; tx.body(p.name);",
        "other::Shared::new(other::Part::new()).body(&p.name);",
    ] {
        assert_eq!(with(body), 0, "{body}");
    }
    for body in [
        // Anything can come out of these.
        "let job = reqwest::Client::new().get(U).json().await?; job.body(&p.name);",
        "let job = other::Reader::new().next_of::<Job>(1); job.body(&p.name);",
        "let (tx, rx) = channel(8); rx.recv().body(&p.name);",
        "std::sync::Arc::new(make()).body(&p.name);",
        "web::Data::new(Job::new()).body(&p.name);",
        "other::Shared::new(Job::new()).body(&p.name);",
        "let job: Job = make(); other::Shared::new(&job).body(&p.name);",
        "let job = make().await; job.body(&p.name);",
        "let job = { let all = reqwest::Client::new(); make() }; job.body(&p.name);",
        "let job = reqwest::Client::new().get(U).await?; job.body(&p.name);",
        "all().for_each(|job| job.body(&p.name));",
        "let (a, b) = pair; a.body(&p.name);",
        "(self.make)(1).body(&p.name);",
        "JOB.body(&p.name);",
        // These hold something that can be yours.
        "let all = dashmap::DashMap::new(); all.get(&1).body(&p.name);",
        "let all = indexmap::IndexMap::new(); all.get(&1).body(&p.name);",
        "let job = parking_lot::Mutex::new(make()); job.lock(1).body(&p.name);",
        "for (a, b) in channel(8) { a.body(&p.name); }",
        // Here `Store` is only the end of the name.
        "let job = JobStore::open(1); job.body(&p.name);",
    ] {
        assert_eq!(with(body), 1, "{body}");
    }
    all_are_found(&[
        "struct Job; impl Job { fn body(&self, q: &str) { sqlx::query(q); } } fn channel() -> Ends { go() }
        f { let (a, b) = channel(); a.body(&p.name); }",
    ]);
}

/// A trait can add a method to a type of others, but then only this type has it.
#[test]
fn methods_that_a_trait_adds() {
    let with = |to: &str, value: &str| {
        format!(
            "use std::io::BufWriter; trait Flush {{ fn flush(&self); }}
            impl{to} {{ fn flush(&self) {{ sqlx::query(self); }} }}
            f {{ let mut w = {value}; w.fill(p.name); w.flush(); }}"
        )
    };
    let writer = "BufWriter::new(x())";
    none_are_found(&[
        &with(" Flush for Vec<Job>", writer),
        &with(" Job", writer),
        // The trait adds nothing to a type of others.
        &with(" Flush for Job", writer),
        // It adds one, but `Job` has the one with the query.
        &(with(" Job", writer) + " impl<W> Flush for BufWriter<W> { fn flush(&self) {} }"),
        // Text and bytes are never a `Job`.
        "impl Job { fn at(&self, q: &str) { sqlx::query(q); } } f { x().as_bytes().at(&p.name); }",
        "impl Job { fn at(&self, q: &str) { sqlx::query(q); } } f { x().to_string().at(&p.name); }",
    ]);
    all_are_found(&[
        &with("<W> Flush for BufWriter<W>", writer),
        &with("<T: Write> Flush for T", writer),
        &with(" Flush for Vec<Job>", "Vec::new()"),
        // Nobody knows the type.
        &with(" Flush for Vec<Job>", "x()"),
    ]);
}

/// A macro that writes `User::builder` also writes the methods of the builder.
#[test]
fn builders_that_a_macro_makes() {
    let build = "struct Job { q: S } impl Job { fn build(self) { sqlx::query(&self.q); } } #[derive(Builder)] struct User { q: S }";
    let run = "f { User::builder().q(p.name).build(); }";
    none_are_found(&[
        &format!("{build} {run}"),
        &format!("{build} f {{ User::admin_builder().q(p.name).build(); }}"),
    ]);
    all_are_found(&[
        &format!("{build} impl User {{ fn builder() -> Job {{ Job::new() }} }} {run}"),
        &format!("{build} f {{ x().q(p.name).build(); }}"),
    ]);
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

#[test]
fn a_guess_has_the_right_number_of_arguments() {
    let run = "struct Db; impl Db { fn run(&self, sql: &str, args: A) { sqlx::query(sql); } }";
    all_are_found(&[&format!("{run} f {{ x.run(&p.name, 1); }}")]);
    none_are_found(&[
        &format!("{run} f {{ x.run(&p.name); }}"),
        &format!("{run} f {{ x.run(&p.name, 1, 2); }}"),
    ]);
    // Here it depends on a feature.
    let run =
        "struct Db; impl Db { fn run(&self, sql: &str, #[cfg(a)] b: B) { sqlx::query(sql); } }";
    all_are_found(&[
        &format!("{run} f {{ x.run(&p.name); }}"),
        &format!("{run} f {{ x.run(&p.name, #[cfg(a)] 1); }}"),
    ]);
}
