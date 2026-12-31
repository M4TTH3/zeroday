//! Checks which of the project's own methods a call can go to.

mod support;

use support::{all_are_found, full, look, none_are_found, sql, work_time};
use zeroday_flow::method;

/// The only `go` of a type is not for a `Page<Draft>` if it is in an `impl Page<Ready>`.
#[test]
fn the_only_method_can_be_for_another_state() {
    let with = |state: &str, quiet: &str, loud: &str| {
        format!(
            "struct Page<S>(S); struct Ready; struct Draft; trait Go {{ fn go(&self, x: String); }}
             impl Page<Ready> {{ fn go(&self, x: String) {{ {quiet} }} }}
             impl<S: Send> Go for S {{ fn go(&self, x: String) {{ {loud} }} }}
             fn f(Query(p): Query<P>, page: Page<{state}>) {{ page.go(p.name); }}"
        )
    };
    let query = "sqlx::query(&x);";
    all_are_found(&[&with("Draft", "", query), &with("Ready", query, "")]);
    none_are_found(&[&with("Draft", query, ""), &with("Ready", "", query)]);
}

/// A method with `&mut self` can lend a part of itself to a closure.
#[test]
fn a_closure_can_change_what_a_method_lends() {
    let with = |method: &str, body: &str| {
        format!(
            "struct S {{ a: String, b: String }} impl S {{ {method} }}
             fn f(Query(p): Query<P>, mut s: S) {{ {body} }}"
        )
    };
    let lends = "fn with(&mut self, run: impl FnOnce(&mut String)) { run(&mut self.b) }";
    let all = "fn with(&mut self, run: impl FnOnce(&mut Self)) { run(self) }";
    let other = "fn with(&self, run: impl FnOnce(&mut String)) { run(&mut String::new()) }";
    all_are_found(&[
        &with(lends, "s.with(|b| *b = p.name); sqlx::query(&s.b);"),
        &with(lends, "s.with(|b| b.push_str(&p.name)); sqlx::query(&s.b);"),
        &with(all, "s.with(|s| s.a = p.name); sqlx::query(&s.a);"),
    ]);
    none_are_found(&[
        &with(other, "s.with(|b| *b = p.name); sqlx::query(&s.b);"),
        &with(lends, "s.with(|b| { let n = p.name; }); sqlx::query(&s.b);"),
        &with(lends, "s.with(|b| *b = x()); sqlx::query(&s.b);"),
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
        "#[cfg(unix)] struct Quiet; impl Quiet { fn get(&self, k: &str) {} }
            enum Store { #[cfg(unix)] One(Quiet), #[cfg(windows)] One(Disk) }
            fn f(Query(p): Query<P>, s: Store) { match s { Store::One(x) => x.get(&p.name) } }",
        "struct Quiet; impl Quiet { fn get(&self, k: &str) {} } struct Data<T> { one: T, all: Vec<Disk> }
            fn f(Query(p): Query<P>, d: Data<Vec<Quiet>>) { for x in d.iter() { x.get(&p.name); } }",
        // `App` leads to a `Disk` with `Deref`.
        "struct App(Arc<Disk>); impl Deref for App { type Target = Arc<Disk>; }
            fn f(app: App, Query(p): Query<P>) { app.get(&p.name); }",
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

/// Nobody else has a `load_page_by_id`, so what is in there is all that it does.
#[test]
fn own_methods_with_rare_names() {
    let with = |name: &str, inside: &str| {
        format!(
            "struct Pages; impl Pages {{ fn {name}(&self, id: &str) -> S {{ {inside} }} }}
            f {{ let pages = x(); let page = pages.{name}(&p.name); sqlx::query(&page); }}"
        )
    };
    none_are_found(&[&with("load_page_by_id", "log(id); S::new()")]);
    all_are_found(&[
        &with("load_page_by_id", "id.to_string()"),
        // Others can have one of these.
        &with("load", "log(id); S::new()"),
        &with("load_page", "log(id); S::new()"),
        &with("read_to_string", "log(id); S::new()"),
        &with("to_snake_case", "log(id); S::new()"),
    ]);
    // Here others can have it too, because the trait is theirs.
    let foreign = "struct Pages; impl other::Load for Pages { fn load_page_by_id(&self, id: &str) -> S { S::new() } }
        f { let pages = x(); let page = pages.load_page_by_id(&p.name); sqlx::query(&page); }";
    all_are_found(&[foreign]);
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

/// Methods such as `no_proxy()` say what a builder has to do, so it is still the same builder.
#[test]
fn builders_of_another_package() {
    let own = "struct Job; impl Job { fn body(&self, q: &str) { sqlx::query(q); } }";
    let with = |own: &str, value: &str| {
        let code = format!("{own} fn f(Query(p): Query<P>) {{ {value}.body(&p.name); }}");
        look(&sql(), &code).routes.len()
    };
    for value in [
        "reqwest::Client::builder().no_proxy()",
        "reqwest::Client::builder().no_proxy().timeout(1).no_gzip()",
        "reqwest::Client::builder().no_proxy().build()?",
        "reqwest::Client::builder().no_proxy().build().unwrap().post(U)",
        "reqwest::ClientBuilder::new().no_proxy().build().unwrap()",
        "let b = reqwest::Client::builder(); let b = b.no_proxy(); b",
        "other::Server::http_builder().quiet()",
    ] {
        assert_eq!(with(own, value), 0, "{value}");
    }
    for value in [
        // Only a builder has methods like that.
        "reqwest::Client::new().next()",
        "other::Jobs::open().next()",
        // Something comes out of these.
        "other::Jobs::builder().next()?",
        "other::Jobs::builder().next().unwrap()",
        "other::Jobs::builder().next().await",
        "let job = other::Jobs::builder().next(); job.unwrap()",
        "other::Jobs::builder().build().next()",
        "other::Jobs::builder().open()?.next()",
        "other::Jobs::builder().next::<Job>()",
        "other::Jobs::builder(Job::new()).next()",
        "Job::builder().next()",
        "jobs().builder().next()",
    ] {
        assert_eq!(with(own, value), 1, "{value}");
    }
    // Your trait can give you anything.
    let added = format!(
        "{own} trait More {{ fn job(self) -> Job; }} impl More for other::Builder {{ fn job(self) -> Job {{ Job }} }}"
    );
    assert_eq!(with(&added, "other::Jobs::builder().job()"), 1);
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
        // Nobody knows the type, but it is none of yours.
        &(with(" Job", "reqwest::Client::builder()")
            + " struct Job; impl Flush for Vec<Job> { fn flush(&self) {} }"),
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

/// If the call surely goes to the method of the project, that is all that it does.
#[test]
fn methods_that_a_trait_adds_to_an_arc() {
    let server = |of: &str, make: &str, end: &str| {
        format!(
            "struct Inner {{ all: Mutex<S>, id: S }} struct Server {{ inner: {of}<Inner>, id: S }}
             trait Serve {{ fn serve(&self) -> Server; }}
             impl Serve for {of}<Inner> {{ fn serve(&self) -> Server {{ {make} }} }}
             fn go(i: {of}<Inner>, s: S) {{
                 i.all.lock().push(s); let server = i.serve(); sqlx::query(&{end}); }}
             f {{ go(x(), p.name); }}"
        )
    };
    let make = "Server { inner: self.clone(), id: x() }";
    let tidy = |gives: &str| {
        format!(
            "trait Tidy {{ fn tidy(&self) -> S; }}
             impl Tidy for String {{ fn tidy(&self) -> S {{ {gives} }} }}
             f {{ let name: String = p.name; sqlx::query(name.tidy()); }}"
        )
    };
    all_are_found(&[
        &server("Arc", make, "server.inner.all.lock()"),
        &server(
            "Arc",
            "Server { inner: x(), id: self.all.lock().clone() }",
            "server.id",
        ),
        &tidy("self.clone()"),
    ]);
    none_are_found(&[
        &server("Arc", make, "server.inner.id"),
        &server("Arc", make, "server.id"),
        &server("Box", make, "server.inner.id"),
        &tidy("x()"),
    ]);
}

/// Your own `clone` for a `Box<dyn Shape>` says nothing about the one of an `Arc` or a `String`.
#[test]
fn a_method_that_a_trait_adds_to_another_type() {
    let shape = "trait Shape { fn copy(&self) -> Box<dyn Shape>; }
        impl Clone for Box<dyn Shape> { fn clone(&self) -> Self { self.copy() } }";
    let sent = shape.replace(
        "Clone for Box<dyn Shape>",
        "Clone for Box<dyn Shape + Send + Sync>",
    );
    let app = |ty: &str, end: &str| {
        let shape = if ty == "Box<App>" { &sent } else { shape };
        format!(
            "{shape} struct App {{ name: S, id: S }}
             async fn page(State(app): State<{ty}>, Json(p): Json<P>) {{
                 let mut app = app; app.name = p.name; let all = app.clone(); sqlx::query(&all.{end}); }}"
        )
    };
    all_are_found(&[
        &app("Arc<App>", "name"),
        // Nobody knows the type.
        &format!("{shape} f {{ let mut a = x(); a.name = p.name; sqlx::query(a.clone().id); }}"),
    ]);
    none_are_found(&[
        &app("Arc<App>", "id"),
        &app("Rc<App>", "id"),
        &app("Box<App>", "id"),
    ]);
    // Your own `chars` for a `Name` says nothing about the one of a text.
    let letters = |of: &str| {
        format!(
            "trait Letters {{ fn chars(&self) -> Vec<char>; }} struct Name(S);
             impl Letters for {of} {{ fn chars(&self) -> Vec<char> {{ x() }} }}
             f {{ let name: String = p.name;
                 if !name.chars().all(|c| c.is_ascii_alphanumeric()) {{ return; }} sqlx::query(&name); }}"
        )
    };
    let count = |of| {
        look(&sql().safe_letters("_"), &full(&letters(of)))
            .routes
            .len()
    };
    assert_eq!(["Vec<Name>", "str", "String"].map(count), [0, 1, 1]);
}

/// Every `String` also has the methods of `str`, and a list those of `[u8]`.
#[test]
fn methods_that_a_trait_adds_to_text() {
    let with = |to: &str, value: &str| {
        format!(
            "trait Run {{ fn run(&self, q: &str); }} impl Run for {to} {{ fn run(&self, q: &str) {{ sqlx::query(q); }} }}
            impl Job {{ fn run(&self, q: &str) {{}} }} f {{ {value}.run(&p.name); }}"
        )
    };
    all_are_found(&[
        &with("str", "x().to_string()"),
        &with("str", "x().as_str()"),
        &with("[u8]", "x().as_bytes()"),
        &with("&[u8]", "x().as_bytes()"),
    ]);
    none_are_found(&[
        &with("Path", "x().to_string()"),
        &with("Path", "x().as_bytes()"),
    ]);
}

/// Only a function such as `new` gives the type that it is in.
#[test]
fn functions_that_give_another_type() {
    let with = |to: &str, value: &str| {
        format!(
            "trait Run {{ fn run(&self, q: &str); }} impl Run for {to} {{ fn run(&self, q: &str) {{ sqlx::query(q); }} }}
            impl Job {{ fn run(&self, q: &str) {{}} }} f {{ let v = {value}; v.run(&p.name); }}"
        )
    };
    all_are_found(&[
        &with("sqlx::Pool<Postgres>", "sqlx::PgPool::connect_lazy(U)?"),
        &with("reqwest::ClientBuilder", "reqwest::Client::builder()"),
        &with("std::fs::OpenOptions", "std::fs::File::options()"),
    ]);
    none_are_found(&[&with("reqwest::Client", "std::io::BufWriter::new(x())")]);
}

/// These are the names of a few libraries, but your own type can have them too.
#[test]
fn methods_with_the_name_of_a_known_one() {
    for name in ["call", "oneshot", "serve_connection", "service_fn"] {
        all_are_found(&[&format!(
            "impl Rpc {{ fn {name}(&self, q: &str) {{ sqlx::query(q); }} }} f {{ let rpc = x(); rpc.{name}(&p.name); }}"
        )]);
    }
}

/// A macro that writes `User::builder` also writes the methods of the builder.
#[test]
fn builders_that_a_macro_makes() {
    let build = "struct Job { q: S } impl Job { fn build(self) { sqlx::query(&self.q); } } #[derive(Builder)] struct User { q: S }";
    let run = "f { User::builder().q(p.name).build(); }";
    none_are_found(&[
        &format!("{build} {run}"),
        &format!("{build} f {{ User::admin_builder().q(p.name).build(); }}"),
        // This one is about another type.
        &format!(
            "struct JobBuilder {{ q: S }} impl JobBuilder {{ fn build(self) {{ sqlx::query(&self.q); }} }}
            #[derive(Builder)] struct User {{ q: S }} {run}"
        ),
    ]);
    all_are_found(&[
        &format!("{build} impl User {{ fn builder() -> Job {{ Job::new() }} }} {run}"),
        &format!("{build} f {{ x().q(p.name).build(); }}"),
    ]);
    // What comes out of it is a `User` again.
    let user = "#[derive(Builder)] struct User { q: S } impl User { fn save(&self) { sqlx::query(&self.q); } }";
    all_are_found(&[
        &format!("{user} f {{ User::builder().q(p.name).build().save(); }}"),
        &format!("{user} f {{ let u = User::builder().q(p.name).build()?; u.save(); }}"),
        &format!("{user} f {{ let u = User::builder().q(p.name).build().unwrap(); u.save(); }}"),
    ]);
    // Your own macro or trait can give one of your types.
    let find = "struct Find { q: S } impl Find { fn raw(self, q: &str) { sqlx::query(q); } }";
    let run = "f { User::find_builder().raw(&p.name); }";
    all_are_found(&[
        &format!("{find} #[derive(Table)] struct User {{ q: S }} {run}"),
        &format!(
            "{find} struct User {{ q: S }} impl Table for User {{}}
            trait Table {{ fn find_builder() -> Find {{ Find::new() }} }} {run}"
        ),
    ]);
    none_are_found(&[&format!(
        "{find} struct User {{ q: S }} #[bon] impl User {{ #[builder(start_fn = find_builder)] fn new(q: S) -> Self {{ x() }} }} {run}"
    )]);
}

/// `build` gives a `User` again, and its methods are not from the macro.
#[test]
fn what_a_made_up_builder_builds_is_yours() {
    let user = "#[derive(Builder)] struct User { q: S } impl User { fn find(&self, q: &str) { sqlx::query(q); } }";
    all_are_found(&[
        &format!("{user} f {{ let u = User::builder().q(x()).build(); u.find(&p.name); }}"),
        &format!("{user} f {{ let u = User::builder().q(x()).build()?; u.find(&p.name); }}"),
        // This one is not a builder.
        &format!("{user} f {{ let u = User::rebuilder(); u.find(&p.name); }}"),
        // The project adds a method to the builder.
        &format!(
            "{user} impl UserBuilder {{ fn run(self, q: &str) {{ sqlx::query(q); }} }}
            f {{ User::builder().run(&p.name); }}"
        ),
    ]);
}

/// A method that is no setter can be the last one, and then a `Job` comes out.
#[test]
fn a_builder_stays_one_after_its_setters() {
    let raw = "struct Other; impl Other { fn raw(self, q: &str) { sqlx::query(q); } }";
    let derived = format!("{raw} #[derive(bon::Builder)] struct Job {{ a: S }}");
    let of_a_function = format!(
        "{raw} struct Job; #[bon] impl Job {{ #[builder] fn new(a: S) -> Self {{ x() }} }}"
    );
    for job in [&derived, &of_a_function] {
        let run = |calls: &str| format!("{job} f {{ Job::builder(){calls}.raw(&p.name); }}");
        none_are_found(&[
            &run(""),
            &run(".a(x())"),
            &run(".maybe_a(x())"),
            &run(".a(x()).expect(\"a\")"),
        ]);
        all_are_found(&[&run(".b(x())"), &run(".maybe_b(x())")]);
    }
}

/// The macro can give any name to the function that gives a `Job`.
#[test]
fn builders_that_end_with_another_name() {
    let job = "struct Job { a: S } impl Job { fn body(&self) { sqlx::query(&self.a); } fn run(&self, q: &str) { sqlx::query(q); } }";
    let derived = format!("#[derive(bon::Builder)] #[builder(finish_fn = finish)] {job}");
    let of_a_function = format!(
        "{job} #[bon] impl Job {{ #[builder(finish_fn = finish)] fn new(a: S) -> Self {{ Job {{ a }} }} }}"
    );
    for job in [&derived, &of_a_function] {
        all_are_found(&[
            &format!("{job} f {{ Job::builder().a(p.name).finish().body(); }}"),
            &format!("{job} f {{ let j = Job::builder().a(p.name).finish(); j.body(); }}"),
            &format!(
                "{job} f {{ let b = Job::builder().a(p.name); let j = b.finish(); j.body(); }}"
            ),
            &format!("{job} f {{ Job::builder().a(p.name).quiet().finish().body(); }}"),
            &format!("{job} f {{ Job::builder().a(p.name).finish()?.body(); }}"),
            &format!("{job} f {{ Job::builder().a(p.name).finish(x()).body(); }}"),
            &format!("{job} f {{ Job::builder().a(x()).finish().run(&p.name); }}"),
        ]);
        // Nothing of the visitor is in there.
        none_are_found(&[&format!(
            "{job} f {{ Job::builder().a(x()).finish().body(); }}"
        )]);
    }
    // Your own `build` is not the one that the rule trusts.
    let trusts = sql().cleaned_by(method("build"));
    let count = |end: &str| {
        let own = "#[derive(bon::Builder)] #[builder(finish_fn = finish)] struct Job { a: S }
            impl Job { fn build(&self) -> S { self.a.clone() } }";
        let code = format!("{own} fn f(Query(p): Query<P>) {{ sqlx::query({end}); }}");
        look(&trusts, &code).routes.len()
    };
    assert_eq!(count("Job::builder().a(p.name).finish().build()"), 1);
    assert_eq!(count("lib::Job::builder().a(p.name).quiet().build()"), 0);
}

/// `call` and `oneshot` are from tower, but only in an `impl Service`.
#[test]
fn own_methods_with_the_names_of_a_server() {
    let names = [
        "call",
        "into_temp_path",
        "oneshot",
        "serve_connection",
        "service_fn",
    ];
    for name in names {
        let run = format!("fn {name}(&self, q: &str) {{ sqlx::query(q); }}");
        all_are_found(&[
            &format!("struct Job; impl Job {{ {run} }} f {{ let j = x(); j.{name}(&p.name); }}"),
            &format!(
                "trait Run {{ fn {name}(&self, q: &str); }} struct Job; impl Run for Job {{ {run} }}
                fn go<T: Run>(t: &T, q: &str) {{ t.{name}(q); }} f {{ go(&Job, &p.name); }}"
            ),
        ]);
        let service = format!(
            "struct Job; impl tower::Service<S> for Job {{ {run} }} f {{ let j = x(); j.{name}(&p.name); }}"
        );
        // One of your own does not change that.
        let other = format!("struct Other; impl Other {{ fn {name}(&self, q: &str) {{}} }}");
        none_are_found(&[&service, &format!("{service} {other}")]);
    }
}

/// A field can have any function in it.
#[test]
fn a_field_with_the_name_of_a_known_function() {
    for name in ["call", "len"] {
        all_are_found(&[&format!(
            "struct S {{ {name}: fn(S) -> S }} f {{ let s = x(); let y = (s.{name})(p.name); sqlx::query(&y); }}"
        )]);
    }
}

/// `PgPool` is another name for `Pool<Postgres>`, and `Db` is one of the project.
#[test]
fn types_with_two_names_have_the_same_methods() {
    let with = |start: &str, ty: &str| {
        format!(
            "{start} trait Run {{ fn run(&self, q: &str); }}
            impl Run for {ty} {{ fn run(&self, q: &str) {{ sqlx::query(q); }} }}
            f {{ let pool = sqlx::PgPool::connect(U).await?; pool.run(&p.name); }}"
        )
    };
    all_are_found(&[
        &with("", "sqlx::Pool<sqlx::Postgres>"),
        &with("type Db = sqlx::PgPool;", "Db"),
        &with("type Db = sqlx::Pool<sqlx::Postgres>;", "Db"),
    ]);
    none_are_found(&[&with("", "sqlx::PgConnection")]);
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

/// A number is safe, but only if it surely is one.
#[test]
fn a_type_has_to_be_sure() {
    let form = |result: &str| {
        format!(
            "struct Form {{ t: S }} impl Form {{ fn get<T>(&self) -> Option<{result}> {{ self.t }} }}
            f {{ let f = Form {{ t: p.name }}; let x = f.get::<i64>()?; sqlx::query(&x); }}"
        )
    };
    let ways = |start: &str| {
        format!(
            "f {{ let x = match 0 {{ {start} 1 => 5 as i64, _ => p.name }}; sqlx::query(&x); }}"
        )
    };
    all_are_found(&[&form("String"), &ways("#[cfg(windows)]")]);
    none_are_found(&[&form("i64"), &ways("")]);
}

/// The search for a type stops after some steps, and once still went over all ways.
#[test]
fn a_match_can_have_thousands_of_ways() {
    let ways: String = (0..5_000).map(|n| format!("{n} => go(), ")).collect();
    let uses = "m.a(); ".repeat(5_000);
    let code = format!("f {{ let m = match 0 {{ {ways} }}; {uses} }}");
    let time = work_time(|| none_are_found(&[&code]));
    assert!(time.as_secs() < 20, "{time:?}");
}

/// All code for a trait of the project is there, so nobody has to guess what it does.
#[test]
fn methods_of_a_trait_are_read() {
    let own = "trait W { fn run(&self, a: String) -> String; } struct A; struct B;
        impl W for A { fn run(&self, a: String) -> String { x() } }";
    let ways = [
        "fn go(w: &dyn W, a: String) { sqlx::query(&w.run(a)); }",
        "fn go(w: impl W, a: String) { sqlx::query(&w.run(a)); }",
        "fn go<T: W>(w: T, a: String) { sqlx::query(&w.run(a)); }",
        "fn go<T: Clone + W>(w: Arc<T>, a: String) { sqlx::query(&w.run(a)); }",
        "fn go<T>(w: &T, a: String) where T: W + Send { sqlx::query(&w.run(a)); }",
        "fn go<T: W>(w: T, a: String) { sqlx::query(&T::run(&w, a)); }",
        "struct S<T> { w: T } impl<T: W> S<T> { fn go(&self, a: String) { sqlx::query(&self.w.run(a)); } }
         fn go(w: S<A>, a: String) { w.go(a); }",
    ];
    let with = |more: &str, way: &str| format!("{own} {more} {way} f {{ go(w(), p.name); }}");
    let bad = "fn run(&self, a: String) -> String { a }";
    let read = ways.map(|way| {
        with(
            &format!("impl W for B {{ {} }}", bad.replace("{ a }", "{ x() }")),
            way,
        )
    });
    none_are_found(&read.each_ref().map(String::as_str));
    for more in [
        format!("impl W for B {{ {bad} }}"),
        format!("impl W for [u8] {{ {bad} }}"),
        format!("impl<T: Z> W for T {{ {bad} }}"),
        format!("macro_rules! m {{ ($t:ty) => {{ impl W for $t {{ {bad} }} }} }} m!(B);"),
    ] {
        let found = ways.map(|way| with(&more, way));
        all_are_found(&found.each_ref().map(String::as_str));
    }
    all_are_found(&[
        // What a macro writes is not there, and neither is a method without any code.
        &with("#[derive(W)] struct C;", ways[2]),
        &with("#[cfg_attr(unix, derive(W))] struct C;", ways[2]),
        &with("#[lib::plugin(W)] struct C;", ways[2]),
        &with("struct C; lib::implement!(C, W);", ways[2]),
        &with("struct C; impl W for C { lib::methods!(); }", ways[2]),
        &with(
            "macro_rules! m { ($t:ident) => { impl $t for B { fn run(&self, a: String) -> String { a } } } } m!(W);",
            ways[2],
        ),
        "trait W { fn run(&self, a: String) -> String; }
         fn go<T: W>(w: T, a: String) { sqlx::query(&w.run(a)); } f { go(w(), p.name); }",
        // It can be the one of `Other`.
        "trait W { fn walk(&self); } fn go<T: W + Other>(w: T, a: String) { sqlx::query(&w.run(a)); }
         f { go(w(), p.name); }",
    ]);
    // Nobody can follow that many, and the last one gives it back.
    let more = |body: &str, number: u8| {
        format!(
            "struct C{number}; impl W for C{number} {{ fn run(&self, a: String) -> String {{ {body} }} }} "
        )
    };
    let more: String = (0..20)
        .map(|n| more("x()", n))
        .chain([more("a", 20)])
        .collect();
    all_are_found(&[&with(&more, ways[2])]);
    // An error is a message about a field that is safe.
    none_are_found(&[
        "trait W { fn run(self) -> Result<(), E>; } struct A { b: String, n: u32 }
        impl W for A { fn run(self) -> Result<(), E> { Err(E::Bad(self.n)) } }
        fn go<T: W>(w: T) { if let Err(e) = w.run() { sqlx::query(&e); } }
        f { go(A { b: p.name, n: 1 }); }",
    ]);
}

/// After `let (sink, stream) = socket.split()`, a `send` is not the one of your own `Node`.
#[test]
fn the_ends_of_a_connection_are_of_others() {
    let node = "struct Node { db: String }
        impl Node { fn send(&self, text: &str) { sqlx::query(&self.db); sqlx::query(text); } }";
    none_are_found(&[
        &format!(
            "{node} async fn f(socket: axum::extract::ws::WebSocket) {{
            let (mut sink, stream) = socket.split(); sink.send(PING).await; }}"
        ),
        &format!(
            "{node} async fn f(socket: axum::extract::ws::WebSocket) {{
            let (mut sink, mut stream) = socket.split(); sink.send(stream.next().await).await; }}"
        ),
    ]);
    all_are_found(&[
        &format!(
            "{node} async fn f(socket: axum::extract::ws::WebSocket, node: Node) {{
            let (sink, mut stream) = socket.split(); node.send(stream.next().await); }}"
        ),
        // Your own can give a `Node`.
        &format!(
            "{node} struct Both; impl Both {{ fn split(self) -> (Node, u8) {{ x() }} }}
            f {{ let (node, _) = Both.split(); node.send(&p.name); }}"
        ),
        &format!("{node} f {{ let (node, _) = both().split(); node.send(&p.name); }}"),
        // And so can one of others.
        &format!(
            "{node} fn f(name: axum::extract::Path<String>, both: other::Pair<Node, u8>) {{
            let (node, _) = both.split(); node.send(&name); }}"
        ),
    ]);
}

/// Nobody says what `tool` is, but only one of the two can go into its `unpack`.
#[test]
fn the_arguments_have_to_fit() {
    let code = |more: &str, unpack: &str, body: &str| {
        format!(
            "struct Job {{ name: String }} struct Headers {{ name: String }} struct Tar; {more}
            impl Tar {{ fn unpack(&self, {unpack}) {{ sqlx::query(job.name); }} }}
            f {{ let tool = make(); {body} }}"
        )
    };
    let headers = "tool.unpack(&Headers { name: p.id });";
    none_are_found(&[
        &code("", "job: &Job", headers),
        &code("", "job: Box<Job>", headers),
        &code(
            "",
            "job: &Job",
            "let h = Headers { name: p.id }; tool.unpack(&h);",
        ),
        // It can turn into something, but not by itself.
        &code("impl From<Headers> for Job {}", "job: &Job", headers),
    ]);
    all_are_found(&[
        &code("", "job: &Job", "tool.unpack(&Job { name: p.id });"),
        &code("", "job: &Job", "tool.unpack(&load(p.id));"),
        &code("", "job: &Headers", headers),
        &code("", "job: impl Named", headers),
        &code("", "job: &dyn Named", headers),
        &code(
            "impl std::ops::Deref for Headers { type Target = Job; }",
            "job: &Job",
            headers,
        ),
        &code(
            "#[derive(Deref)] struct Headers { name: String }",
            "job: &Job",
            headers,
        ),
        &code("make_deref!(Headers, Job);", "job: &Job", headers),
        &code("type Same = Headers;", "job: &Same", headers),
        // With a `#[cfg]`, the first one can be missing.
        &code("", "#[cfg(unix)] a: &Job, job: &Headers", headers),
    ]);
}

/// A `rollback` of a database is not yours.
#[test]
fn what_begins_a_transaction() {
    let code = |pool: &str| {
        format!(
            "struct Files(String); impl Files {{ fn rollback(&self, id: String) {{ sqlx::query(id); }} }}
            fn f(pool: {pool}, Query(p): Query<P>) {{ let t = pool.begin().await?; t.rollback(p.id); }}"
        )
    };
    none_are_found(&[
        &code("&sqlx::PgPool"),
        &code("Arc<sqlx::PgPool>"),
        &format!("struct Db {{ pool: sqlx::PgPool }} {}", code("Db")),
    ]);
    all_are_found(&[
        &code("store::Db<Files>"),
        &format!(
            "struct Db; {} impl Db {{ fn begin(&self) -> Files {{ x() }} }}",
            code("Db")
        ),
    ]);
}

/// `Json(user)` has the methods of your `User`, but its own way to turn into an answer. A tuple
/// only has the methods of your own traits.
#[test]
fn tuples_and_wrappers_have_few_methods() {
    let code = |value: &str| {
        format!(
            "use axum::{{Json, response::Html}}; struct User {{ name: String }}
            impl IntoResponse for User {{ fn into_response(self) -> Response {{ sqlx::query(self.name) }} }}
            impl User {{ fn save(self) {{ sqlx::query(self.name) }} }}
            fn f(Query(p): Query<P>) {{ {value} }}"
        )
    };
    none_are_found(&[
        &code("(StatusCode::NOT_FOUND, p.id).into_response()"),
        &code("let answer = [p.id]; answer.into_response()"),
        &code("Html(p.id).into_response()"),
        &code("Json(p.id).into_response()"),
        &code("(1, p.id).save()"),
        &code("(User { name: p.id }, 1).into_response()"),
        &code("[User { name: p.id }].into_response()"),
    ]);
    all_are_found(&[
        &code("User { name: p.id }.into_response()"),
        &code("Json(User { name: p.id }).save()"),
        &code("let user = User { name: p.id }; Json(user).save()"),
        &code("[User { name: p.id }].first().unwrap().save()"),
        // A tuple turns into an answer with the method of its last part.
        &code("(StatusCode::OK, User { name: p.id }).into_response()"),
        &code("(StatusCode::OK, [(1, 2)], User { name: p.id }).into_response()"),
        &code("let user = User { name: p.id }; (StatusCode::OK, user).into_response()"),
        &code("let answer = (StatusCode::OK, User { name: p.id }); answer.into_response()"),
        &format!(
            "trait Save {{ fn save_all(self); }}
            impl Save for (u32, String) {{ fn save_all(self) {{ sqlx::query(self.1) }} }} {}",
            code("(1, p.id).save_all()")
        ),
    ]);
}

/// Only a type with every trait that a function asks for can come in there.
#[test]
fn a_type_without_the_trait_is_never_called() {
    let own = "trait W { fn run(&self, a: String); } trait Small: W {} struct A; struct B;
        trait Has { type At: Small; type Any; }
        impl W for A { fn run(&self, a: String) {} } impl Small for A {}
        impl W for B { fn run(&self, a: String) { sqlx::query(&a); } }";
    let ways = [
        "fn go<T: Small>(w: T, a: String) { w.run(a); }",
        "fn go<T: W>(w: &T, a: String) where T: Small + Send { w.run(a); }",
        "fn go<T: Small>(w: Arc<T>, a: String) { T::run(&w, a); }",
        "fn go(w: &dyn Small, a: String) { w.run(a); }",
        "fn go(w: impl Small + Send, a: String) { w.run(a); }",
        "fn go<H: Has>(w: H::At, a: String) { w.run(a); }",
        "fn go<H: Has>(w: H::Any, a: String) where H::Any: Small { w.run(a); }",
        "struct S<T> { w: T } impl<T: Small> S<T> { fn go(&self, a: String) { self.w.run(a); } }
         fn go(w: S<A>, a: String) { w.go(a); }",
    ];
    let with = |more: &str, way: &str| format!("{own} {more} {way} f {{ go(w(), p.name); }}");
    none_are_found(&ways.map(|way| with("", way)).each_ref().map(String::as_str));
    // Now it has it, or at least it could.
    for more in [
        "impl Small for B {}",
        "#[cfg(unix)] impl Small for B {}",
        "impl<T: W> Small for T {}",
        "impl<T: Big> Small for T {} trait Big {} impl Big for B {}",
        "macro_rules! small { ($t:ty) => { impl Small for $t {} } } small!(B);",
        "lib::small!(B);",
        "type Bee = B; impl Small for Bee {}",
        "macro_rules! small { ($t:ty) => { lib::small!($t); } } small!(B);",
        "#[crate::audited] impl B { fn new() -> B { B } }",
        "mod c { use crate::made::Small; impl Small for super::B {} }",
        "mod made;",
    ] {
        let found = ways.map(|way| with(more, way));
        all_are_found(&found.each_ref().map(String::as_str));
    }
}

/// Data goes into a method, whatever the other types in the call are called.
#[test]
fn a_method_is_found_through_types_in_brackets_and_macros() {
    let clock = "#[cfg(test)] type Clock = Fake; #[cfg(not(test))] type Clock = Real;
        struct Real; struct Fake; struct Svc<C>(C);
        impl Svc<Real> { fn go(&self, s: String) { sqlx::query(&s); } }
        fn f(w: Svc<Clock>, Query(p): Query<P>) { w.go(p.name); }";
    let deref = "struct A; impl A { fn go(&self, s: &str) { sqlx::query(s); } } struct D(A);
        impl Deref for D { type Target = A; fn deref(&self) -> &A { &self.0 } }
        struct B; impl B { fn go(&self, s: &str) {} }
        fn f(o: Option<D>, Query(p): Query<P>) { o.as_deref().unwrap().go(&p.name); }";
    let own = |make: &str, call: &str| {
        format!(
            "macro_rules! make {{ ($name:ident) => {{ fn $name(x: String) {{ sqlx::query(&x); }} }} }}
            struct S; {make} fn f(Query(p): Query<P>) {{ {call} }}"
        )
    };
    all_are_found(&[
        clock,
        deref,
        &own("impl S { make!(save); }", "S::save(p.name);"),
        &own("make!(save);", "save(p.name);"),
    ]);
    none_are_found(&[
        // This is the `drop` of Rust.
        &own("impl S { make!(drop); }", "drop(p.name);"),
        &own("impl S { make!(save); }", "S::load(p.name);"),
    ]);
}
