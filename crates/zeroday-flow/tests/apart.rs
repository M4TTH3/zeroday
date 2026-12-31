//! Values that are near the data, but do not have it.

mod support;

use support::{all_are_found, full, look, none_are_found, project, sql, work_time};
use zeroday_ast::{Kind, Place};
use zeroday_flow::{Options, Taint, call, find_routes, method, value_of};

/// A function of the project whose data is only in the `Ok`.
fn with_load(codes: &[&str]) -> Vec<String> {
    let load = "#[derive(Debug)] enum E { Db, Text(String) } struct User { email: String }
        fn load(q: &str) -> Result<User, E> { let u = User { email: q.to_owned() }; other(&u)?; Ok(u) }";
    let codes = codes.iter().map(|code| format!("{load} {code}"));
    codes.collect()
}

fn all(codes: &[String]) -> Vec<&str> {
    codes.iter().map(String::as_str).collect()
}

#[test]
fn the_error_of_your_own_function_has_no_data() {
    let codes = with_load(&[
        "f { if let Err(e) = load(&p.name) { sqlx::query(&e); } }",
        "f { match load(&p.name) { Ok(u) => {}, Err(e) => { sqlx::query(&e); } } }",
        "f { let r = load(&p.name); if let Err(e) = r { sqlx::query(&e); } }",
        "f { let r = load(&p.name); if let Err(e) = &r { sqlx::query(&e); } }",
        "f { let Err(e) = load(&p.name) else { return }; sqlx::query(&e); }",
        "f { if let Err(e) = load(&p.name).await { sqlx::query(&e); } }",
        "f { load(&p.name).map_err(|e| sqlx::query(&e)); }",
        "f { load(&p.name).inspect_err(|e| sqlx::query(&e)); }",
        "f { load(&p.name).unwrap_or_else(|e| { sqlx::query(&e); x() }); }",
        "f { let e = load(&p.name).unwrap_err(); sqlx::query(&e); }",
        "f { let e = load(&p.name).err().unwrap(); sqlx::query(&e); }",
    ]);
    none_are_found(&all(&codes));
}

#[test]
fn a_result_has_data() {
    let codes = with_load(&[
        "f { if let Ok(u) = load(&p.name) { sqlx::query(&u.email); } }",
        "f { match load(&p.name) { Ok(u) => { sqlx::query(&u.email); }, Err(e) => {} } }",
        "f { let u = load(&p.name).map_err(|e| other(e))?; sqlx::query(&u.email); }",
        "f { let u = load(&p.name).unwrap_or_else(|e| x()); sqlx::query(&u.email); }",
        // Nobody knows what is in that error.
        "f { if let Err(e) = other::load(&p.name) { sqlx::query(&e); } }",
        "f { other::load(&p.name).map_err(|e| sqlx::query(&e)); }",
    ]);
    all_are_found(&all(&codes));
}

/// The value and the error stay apart if slow code runs on another thread.
#[test]
fn the_error_of_a_task_has_no_data() {
    let start = "use tokio::{task::spawn_blocking, time::timeout}; use actix_web::web;";
    let with = |codes: &[&str]| -> Vec<String> {
        let codes = with_load(codes).into_iter();
        codes.map(|code| format!("{start} {code}")).collect()
    };
    let both = |chain: &str, ok: &str, error: &str| {
        let code = |ok: &str, error: &str| {
            format!("f {{ let q = p.name; match {chain} {{ {ok}, {error}, _ => {{}} }} }}")
        };
        let ok = code(
            &format!("{ok} => {{ sqlx::query(&u.email); }}"),
            &format!("{error} => {{}}"),
        );
        let error = code("Ok(_) => {}", &format!("{error} => {{ sqlx::query(&e); }}"));
        all_are_found(&all(&with(&[&ok])));
        none_are_found(&all(&with(&[&error])));
    };
    let one = |chain: &str| both(chain, "Ok(u)", "Err(E::Text(e))");
    one("spawn_blocking(move || load(&q)).await.map_err(|_| E::Db).flatten()");
    one("spawn_blocking(move || load(&q)).await.unwrap()");
    one("spawn_blocking(move || load(&q)).await?");
    one("web::block(move || load(&q)).await?");
    one("timeout(wait, async { load(&q) }).await.map_err(|_| E::Db)?");
    let two = |chain: &str| {
        both(chain, "Ok(Ok(u))", "Ok(Err(e))");
        both(chain, "Ok(Ok(u))", "Err(e)");
    };
    two("spawn_blocking(move || load(&q)).await");
    two("web::block(move || load(&q)).await");
    two("timeout(wait, async { load(&q) }).await");
    // Nobody knows what is in the error of the library.
    let codes = with(&[
        "f { match spawn_blocking(move || other::load(&p.name)).await { Ok(Err(e)) => { sqlx::query(&e); }, _ => {} } }",
        "f { match spawn_blocking(move || other::load(&p.name)).await.unwrap() { Err(e) => { sqlx::query(&e); }, _ => {} } }",
        "f { match spawn_blocking(move || other::load(&p.name)).await.map_err(Into::into).flatten() { Err(e) => { sqlx::query(&e); }, _ => {} } }",
        "f { match other::load(&p.name).map_err(|_| E::Db) { Ok(Err(e)) => { sqlx::query(&e); }, _ => {} } }",
    ]);
    all_are_found(&all(&codes));
}

#[test]
fn a_length_is_not_in_the_list() {
    none_are_found(&[
        "f { let mut v = Vec::with_capacity(p.size); v.push(1); sqlx::query(&v[0]); }",
        "f { let mut v = Vec::<u8>::with_capacity(p.size); v.push(1); sqlx::query(&v[0]); }",
        "f { let v = vec![0; p.size]; sqlx::query(&v[0]); }",
        "f { let v = [0; p.size]; sqlx::query(&v[0]); }",
        "f { let v = [0; /* , */ p.size]; sqlx::query(&v[0]); }",
        "f { let v = vec![(x(), 1); p.size]; sqlx::query(&v[0].0); }",
        "f { let v = vec![(p.name, x()); 3]; sqlx::query(&v[0].1); }",
        "f { let mut v = Vec::new(); v.reserve(p.size); v.resize(p.size, 0); sqlx::query(&v[0]); }",
    ]);
}

#[test]
fn an_item_is_in_the_list() {
    all_are_found(&[
        "f { let mut v = Vec::with_capacity(1); v.push(p.name); sqlx::query(&v[0]); }",
        "f { let v = Text::new().add(p.name).with_capacity(1); sqlx::query(&v); }",
        "f { let mut v = Vec::new(); v.resize(3, p.name); sqlx::query(&v[0]); }",
        "f { let v = vec![p.name; 3]; sqlx::query(&v[0]); }",
        "f { let v = [p.name; 3]; sqlx::query(&v[0]); }",
        "f { let v = [\";\", p.name]; sqlx::query(&v[1]); }",
        // The `;` is in a comment.
        "f { let v = [x(), // one; two\n p.name]; sqlx::query(&v[1]); }",
        "f { let v = vec![x(), /* ; */ p.name]; sqlx::query(&v[1]); }",
        "f { let v = vec![p.name /* , */ ; 3]; sqlx::query(&v[0]); }",
        "f { let v = vec![[p.name; 3]; 3]; sqlx::query(&v[0][0]); }",
        "f { let v = vec![(1, p.name)]; sqlx::query(&v[0].1); }",
        "f { let v = [{ sqlx::query(&p.name); 1 }; 3]; }",
    ]);
}

#[test]
fn an_item_of_a_list_has_its_fields() {
    none_are_found(&[
        "f { let v = vec![(p.name, x())]; sqlx::query(&v.get(0).unwrap().1); }",
        "f { let v: Vec<(S, S)> = vec![(p.name, x())]; let w = v.get(0).unwrap(); sqlx::query(&w.1); }",
        "f { let v = vec![(p.name, x())]; if let Some((_, b)) = v.get(0) { sqlx::query(b); } }",
        "f { let mut v = vec![(p.name, x())]; sqlx::query(&v.swap_remove(0).1); }",
        "struct A { v: Vec<(S, S)> } \
         f { let a = A { v: vec![(p.name, x())] }; sqlx::query(&a.v.get(0).unwrap().1); }",
    ]);
    all_are_found(&[
        "f { let v = vec![(p.name, x())]; sqlx::query(&v.get(0).unwrap().0); }",
        // A map gives only the second part of a pair.
        "f { let m = [(x(), p.name)].into_iter().collect::<HashMap<_, _>>(); \
         sqlx::query(m.get(0).unwrap()); }",
        "f { let m: HashMap<S, S> = [(x(), p.name)].into(); sqlx::query(m.get(0).unwrap()); }",
    ]);
}

/// What somebody looks up is not in what is there.
#[test]
fn a_key_of_a_map_is_no_value() {
    let types = "use std::collections::{BTreeMap, HashMap}; use std::sync::Mutex; \
        struct App { all: Mutex<HashMap<S, S>>, more: dashmap::DashMap<S, User> } \
        struct User { name: S } ";
    let with = |bodies: &[&str]| -> Vec<String> {
        let start = "f { let mut m: HashMap<S, S> = load();";
        let codes = bodies
            .iter()
            .map(|body| format!("{types} {start} {body} }}"));
        codes.collect()
    };
    none_are_found(&all(&with(&[
        "m.insert(p.name, x()); sqlx::query(m.get(&1).unwrap());",
        "m.insert(p.name, x()); sqlx::query(&m[&1]);",
        "m.insert(p.name, x()); for (_, v) in &m { sqlx::query(v); }",
        "m.insert(1, p.name); for k in m.keys() { sqlx::query(k); }",
        "m.insert(p.name, x()); for v in m.values() { sqlx::query(v); }",
        "m.insert(p.name, x()); if let Some(v) = m.remove(&1) { sqlx::query(&v); }",
        "let old = m.insert(p.name, x()); sqlx::query(&old.unwrap());",
        "m.entry(p.name).or_insert(x()); sqlx::query(m.get(&1).unwrap());",
        "let v = m.entry(p.name).or_default(); sqlx::query(v);",
        "let v = m.entry(p.name).or_insert_with(|| x()); sqlx::query(v);",
        "let v = m.entry(p.name).and_modify(|v| v.push('a')).or_insert(x()); sqlx::query(v);",
        "let mut b = BTreeMap::new(); b.insert(p.name, x()); sqlx::query(b.get(&1).unwrap());",
        "let app: App = load(); app.all.lock().unwrap().insert(p.name, x()); \
         sqlx::query(app.all.lock().unwrap().get(&1).unwrap());",
        "let app: App = load(); app.more.insert(p.name, x()); \
         sqlx::query(&app.more.get(&1).unwrap().name);",
        "let app: App = load(); app.more.insert(p.name, x()); \
         if let Some((_, user)) = app.more.remove(&1) { sqlx::query(&user.name); }",
        "let d = dashmap::DashMap::new(); d.insert(p.name, x()); \
         for e in d.iter() { sqlx::query(e.value()); }",
        "let d = dashmap::DashMap::new(); d.insert(p.name, x()); \
         sqlx::query(d.iter().next().unwrap().value());",
        "let mut c: lru::LruCache<S, S> = load(); c.put(p.name, x()); sqlx::query(c.get(&1).unwrap());",
        "let mut c: lru::LruCache<S, S> = load(); c.push(p.name, x()); sqlx::query(c.peek(&1).unwrap());",
        "let mut c: quick_cache::unsync::Cache<S, S> = load(); c.insert(p.name, x()); sqlx::query(&c.get(&1).unwrap());",
        "let c: moka::sync::Cache<S, S> = load(); sqlx::query(&c.get_with(p.name, || x()));",
    ])));
    all_are_found(&all(&with(&[
        "m.insert(p.name, x()); for k in m.keys() { sqlx::query(k); }",
        "m.insert(p.name, x()); for (k, _) in &m { sqlx::query(k); }",
        "m.insert(p.name, x()); m.retain(|k, _| { sqlx::query(k); true });",
        "m.insert(p.name, x()); sqlx::query(&m.into_keys().next().unwrap());",
        "m.insert(p.name, x()); sqlx::query(&format!(\"{m:?}\"));",
        "m.insert(p.name, x()); sqlx::query(m.get_key_value(&1).unwrap().0);",
        "m.insert(p.name, x()); sqlx::query(&m.remove_entry(&1).unwrap().0);",
        "m.insert(p.name, x()); sqlx::query(&m.first_key_value().unwrap().0);",
        "m.insert(p.name, x()); let all: Vec<_> = m.into_iter().collect(); sqlx::query(&all[0].0);",
        "m.entry(p.name).or_insert(x()); for k in m.keys() { sqlx::query(k); }",
        "let e = m.entry(p.name); sqlx::query(e.key());",
        "m.entry(p.name).or_insert_with_key(|k| { sqlx::query(k); x() });",
        "let d = dashmap::DashMap::new(); d.insert(p.name, x()); sqlx::query(d.get(&1).unwrap().key());",
        "let d = dashmap::DashMap::new(); d.insert(p.name, x()); \
         let e = d.get_mut(&1).unwrap(); let (k, _) = e.pair(); sqlx::query(k);",
        "let d = dashmap::DashMap::new(); let e = d.entry(p.name).or_insert(x()); sqlx::query(e.key());",
        "let d = dashmap::DashMap::new(); d.insert(p.name, x()); \
         if let Some((k, _)) = d.remove(&1) { sqlx::query(&k); }",
        "match m.entry(p.name) { Entry::Occupied(e) => sqlx::query(e.key()), _ => x() };",
        "let mut c: lru::LruCache<S, S> = load(); c.push(p.name, x()); sqlx::query(&c.push(x(), x()).unwrap().0);",
        "let mut c: lru::LruCache<S, S> = load(); c.push(1, p.name); sqlx::query(c.peek(&1).unwrap());",
        "let mut c: lru::LruCache<S, User> = load(); c.put(1, User { name: p.name }); sqlx::query(&c.pop(&1).unwrap().name);",
        "let mut c: quick_cache::unsync::Cache<S, S> = load(); c.insert(1, p.name); sqlx::query(&c.get(&1).unwrap());",
        "let c: moka::sync::Cache<S, S> = load(); sqlx::query(&c.get_with(1, || p.name));",
        "let mut c: quick_cache::unsync::Cache<S, S> = load(); c.get_or_insert_with(1, || p.name); sqlx::query(&c.get(&1).unwrap());",
        "let c: moka::sync::Cache<S, User> = load(); let user = c.get_with(1, || User { name: p.name }); sqlx::query(&user.name);",
        // This one can have only one value.
        "let mut c: lib::Cache<S> = load(); c.fill(p.name); sqlx::query(&c.get());",
        "m.insert(1, p.name); sqlx::query(m.get(&1).unwrap());",
        "let d = dashmap::DashMap::new(); d.insert(1, p.name); for e in &d { sqlx::query(e.value()); }",
        "let app: App = load(); app.more.insert(1, User { name: p.name }); \
         sqlx::query(&app.more.get(&1).unwrap().value().name);",
        "let app: App = load(); app.more.insert(1, User { name: p.name }); \
         for e in app.more.iter() { sqlx::query(&e.value().name); }",
        // Others have such a method too.
        "let c = Cookie::new(\"a\", p.name); sqlx::query(c.value());",
        "let c = (p.name, x()); sqlx::query(lib::see(c).value());",
        "m.insert(1, p.name); sqlx::query(&m[&1]);",
        "m.insert(1, p.name); for v in m.values() { sqlx::query(v); }",
        "m.insert(1, p.name); for (_, v) in &m { sqlx::query(v); }",
        "m.insert(1, p.name); m.retain(|_, v| { sqlx::query(v); true });",
        "m.insert(1, p.name); sqlx::query(&m.insert(1, x()).unwrap());",
        "m.entry(1).or_insert(p.name); sqlx::query(m.get(&1).unwrap());",
        "m.entry(1).or_default().push_str(&p.name); sqlx::query(&m[&1]);",
        "*m.entry(1).or_default() = p.name; sqlx::query(m.get(&1).unwrap());",
        "*m.get_mut(&1).unwrap() = p.name; sqlx::query(m.get(&1).unwrap());",
        "let app: App = load(); app.more.insert(1, User { name: p.name }); \
         sqlx::query(&app.more.get(&1).unwrap().name);",
        "let app: App = load(); app.more.insert(1, User { name: p.name }); \
         for u in app.more.iter() { sqlx::query(&u.name); }",
        "let app: App = load(); app.more.insert(p.name, x()); \
         for u in app.more.iter() { sqlx::query(u.key()); }",
        "let app: App = load(); app.all.lock().unwrap().insert(p.name, x()); \
         for k in app.all.lock().unwrap().keys() { sqlx::query(k); }",
        // We do not know what this one does.
        "let mut m = lib::Map::new(); m.insert(p.name, x()); sqlx::query(m.get(&1).unwrap());",
    ])));
    // Somebody writes to a field of what is in there.
    let users = |bodies: &[&str]| -> Vec<String> {
        let start = "f { let mut m: HashMap<S, User> = load();";
        let codes = bodies
            .iter()
            .map(|body| format!("{types} {start} {body} }}"));
        codes.collect()
    };
    all_are_found(&all(&users(&[
        "m.get_mut(&1).unwrap().name = p.name; sqlx::query(&m.get(&1).unwrap().name);",
        "m.get_mut(&1).unwrap().name = p.name; sqlx::query(&m[&1].name);",
        "if let Some(u) = m.get_mut(&1) { u.name = p.name; } sqlx::query(&m[&1].name);",
        "m.entry(1).or_default().name = p.name; sqlx::query(&m.get(&1).unwrap().name);",
        "let u = m.entry(1).or_default(); u.name = p.name; for u in m.values() { sqlx::query(&u.name); }",
        "for u in m.values_mut() { u.name = p.name.clone(); } sqlx::query(&m.get(&1).unwrap().name);",
        "for (_, u) in &mut m { u.name = p.name.clone(); } sqlx::query(&m.get(&1).unwrap().name);",
        "m.iter_mut().for_each(|(_, u)| u.name = p.name.clone()); sqlx::query(&m[&1].name);",
        "m.entry(1).and_modify(|u| u.name = p.name.clone()); sqlx::query(&m[&1].name);",
        "m.insert(1, User { name: p.name }); sqlx::query(&m.remove(&1).unwrap().name);",
        "m.extend([(1, User { name: p.name })]); sqlx::query(&m.remove(&1).unwrap().name);",
        "let m: HashMap<_, _> = load().map(|u| (1, User { name: p.name.clone() })).collect(); sqlx::query(&m[&1].name);",
        "let w: HashMap<S, User> = m.into_iter().map(|(k, _)| (k, User { name: p.name.clone() })).collect(); \
         sqlx::query(&w.get(&1).unwrap().name);",
        "fill(&mut m, p.name); sqlx::query(&m[&1].name); } \
         fn fill(m: &mut HashMap<S, User>, name: S) { m.insert(1, User { name });",
        "fill(&mut m, p.name); sqlx::query(&m[&1].name); } \
         fn fill(m: &mut HashMap<S, User>, name: S) { m.get_mut(&1).unwrap().name = name;",
        "sqlx::query(&find(&m, p.name).name); } \
         fn find(m: &HashMap<S, User>, name: S) -> User { m.get(&1).cloned().unwrap_or(User { name })",
    ])));
    none_are_found(&all(&users(&[
        "sqlx::query(&find(&m, p.name).name); } \
         fn find(m: &HashMap<S, User>, name: S) -> User { m.get(&name).cloned().unwrap()",
        "fill(&mut m, p.name); sqlx::query(&m[&1].name); } \
         fn fill(m: &mut HashMap<S, User>, name: S) { m.insert(name, x());",
    ])));
    let own = "struct Map { a: S } impl Map { fn insert(&mut self, k: S, v: S) { self.a = k; } \
        fn get(&self, k: S) -> &S { &self.a } } \
        f { let mut m = Map { a: x() }; m.insert(p.name, x()); sqlx::query(m.get(x())); }";
    all_are_found(&[own]);
}

/// What is next to the store in a guard is not in the store.
#[test]
fn a_method_of_what_a_guard_leads_to_gets_only_that() {
    let start = "use std::ops::{Deref, DerefMut}; \
        struct Store { path: S } impl Store { fn load(&self) { sqlx::query(&self.path); } \
            fn set(&mut self, path: S) { self.path = path; } } \
        struct Guard { store: Store, name: S } \
        impl Deref for Guard { type Target = Store; fn deref(&self) -> &Store { DEREF } } \
        impl DerefMut for Guard { fn deref_mut(&mut self) -> &mut Store { &mut self.store } } ";
    let with = |deref: &str, bodies: &[&str]| -> Vec<String> {
        let start = start.replace("DEREF", deref);
        let codes = bodies.iter().map(|body| format!("{start} {body}"));
        codes.collect()
    };
    none_are_found(&all(&with(
        "&self.store",
        &[
            "f { let g = Guard { store: x(), name: p.name }; g.load(); }",
            "f { let g = Arc::new(Guard { store: x(), name: p.name }); g.load(); }",
            "struct Outer<T> { inner: T, name: S } impl<T> Deref for Outer<T> { type Target = T; \
                fn deref(&self) -> &T { &self.inner } } \
             f { let store: Store = x(); let g: Outer<Store> = Outer { inner: store, name: p.name }; g.load(); }",
            "#[derive(derive_more::Deref)] struct One { inner: Store } \
             f { let mut g = Guard { store: x(), name: p.name }; g.set(x()); g.load(); }",
        ],
    )));
    all_are_found(&all(&with(
        "&self.store",
        &[
            "f { let g = Guard { store: Store { path: p.name }, name: x() }; g.load(); }",
            "f { let mut g = Guard { store: x(), name: x() }; g.set(p.name); g.load(); }",
            "f { let mut g = Guard { store: x(), name: x() }; g.set(p.name); sqlx::query(&g.path); }",
            "f { let mut g = Guard { store: x(), name: x() }; g.set(p.name); sqlx::query(&g.store.path); }",
            // Its own method goes first.
            "impl Guard { fn load(&self) { sqlx::query(&self.name); } } \
             f { let g = Guard { store: x(), name: p.name }; g.load(); }",
            // That one gets the guard.
            "trait Shown { fn show(&self) -> S; } impl<T: Named> Shown for T { fn show(&self) -> S { self.name() } } \
             f { let g = Guard { store: x(), name: p.name }; sqlx::query(&g.show()); }",
            "#[derive(derive_more::Deref)] struct One(Store); \
             f { let g = One(Store { path: p.name }); g.load(); }",
        ],
    )));
    // It can give anything here.
    for deref in [
        "self.pick()",
        "{ log(); &self.stores[self.name] }",
        "if self.name.is_empty() { &self.store } else { &self.other }",
        "{ if x() { return &self.name; } &self.store }",
        "&self.name.store",
    ] {
        let code = "f { let g = Guard { store: x(), name: p.name }; g.load(); }";
        all_are_found(&all(&with(deref, &[code])));
    }
}

/// `join!` gives a tuple with what each of them gave.
#[test]
fn what_runs_together_stays_apart() {
    let load = "async fn load(q: String) -> Result<String, E> { Ok(q) }";
    let with = |bodies: &[&str]| -> Vec<String> {
        let codes = bodies.iter().map(|body| format!("{load} f {{ {body} }}"));
        codes.collect()
    };
    none_are_found(&all(&with(&[
        "let (a, b) = tokio::join!(load(p.name), x()); sqlx::query(&b);",
        "let (a, b) = futures::try_join!(load(p.name), x())?; sqlx::query(&b);",
        "let both = tokio::join!(load(p.name), x()); sqlx::query(&both.1);",
    ])));
    all_are_found(&all(&with(&[
        "let (a, b) = tokio::join!(load(p.name), x()); sqlx::query(&a);",
        "let (a, b) = futures::try_join!(load(p.name), x())?; sqlx::query(&a);",
        "let both = tokio::join!(load(p.name), x()); sqlx::query(&both);",
        "let (a, b) = tokio::join!(async { p.name }, x()); sqlx::query(&a);",
    ])));
    // Your own macro can give anything.
    let own = "macro_rules! join { ($a:expr, $b:expr) => { mix($a, $b) }; }";
    let code = format!("{own} f {{ let (a, b) = join!(p.name, x()); sqlx::query(&b); }}");
    all_are_found(&[&code]);
}

#[test]
fn nothing_is_left_after_clear() {
    none_are_found(&[
        "f { let mut b = p.name; b.clear(); b.push(x()); sqlx::query(&b); }",
        "fn g(b: &mut String) { b.clear(); sqlx::query(&b); } f { let mut n = p.name; g(&mut n); }",
    ]);
    all_are_found(&[
        "f { let mut b = p.name; if x() { b.clear(); } sqlx::query(&b); }",
        "f { let mut b = String::new(); b.clear(); b.push(p.name); sqlx::query(&b); }",
        "f { let mut b = vec![p.name]; b[0].clear(); sqlx::query(&b[1]); }",
        "f { let mut b = vec![p.name]; let c = &mut b[0]; c.clear(); sqlx::query(&b[1]); }",
        "f { let mut b = vec![p.name]; b.get_mut(0).unwrap().clear(); sqlx::query(&b[1]); }",
        "f { let mut b = vec![p.name]; let c = b.first_mut().unwrap(); c.clear(); sqlx::query(&b[1]); }",
        "f { let mut b = vec![p.name]; b.last_mut().unwrap().clear(); sqlx::query(&b[0]); }",
        "f { let mut b = vec![p.name]; for c in &mut b { c.clear(); break; } sqlx::query(&b[1]); }",
        "f { let mut b = vec![p.name]; b.iter_mut().next().unwrap().clear(); sqlx::query(&b[1]); }",
        "f { let mut b = vec![p.name]; loop { let c = b.iter_mut().next().unwrap(); c.clear(); break; } sqlx::query(&b[1]); }",
        "f { let mut b = p.tags; b.entry(1).or_default().clear(); sqlx::query(&b[&2]); }",
        "f { let mut b = p; b.other.clear(); sqlx::query(&b.name); }",
        // Only one of them is empty.
        "f { let (mut b, mut c) = (p.name, x()); let d = if x() { &mut b } else { &mut c }; \
         d.clear(); sqlx::query(&b); }",
        "struct T { x: String } impl T { fn clear(&mut self) {} } \
         f { let mut b = T { x: p.name }; b.clear(); sqlx::query(&b.x); }",
    ]);
}

/// A library puts new bytes in the place of all that is in a list.
#[test]
fn nothing_is_left_of_a_list_that_is_filled_again() {
    none_are_found(&[
        "f { let mut b = p.name; b.copy_from_slice(&other); sqlx::query(&b); }",
        "f { let mut b = p.name; b.clone_from(&other); sqlx::query(&b); }",
        "f { let mut b = [p.name; 4]; b.fill(x()); sqlx::query(&b); }",
        "f { let mut b = p.name; random.fill_bytes(&mut b); sqlx::query(&b); }",
        "f { let mut b = [p.name; 4]; random.fill(&mut b); sqlx::query(&b); }",
        "f { let mut b = p.name; file.read_exact(&mut b)?; sqlx::query(&b); }",
        "f { let mut b = p.name; let c = &mut b; file.read_exact(c)?; sqlx::query(&b); }",
        "f { let mut b = p.name; getrandom::fill(&mut b)?; sqlx::query(&b); }",
        "f { let mut b = p.name; b.zeroize(); sqlx::query(&b); }",
        "f { let mut b = [p.name; 4]; b.clone_from_slice(&other); sqlx::query(&b); }",
        "f { let mut b: Vec<S> = vec![p.name]; b.fill(x()); sqlx::query(&b[0]); }",
        "f { let mut b = p.name; random.fill_bytes(&mut b[..]); sqlx::query(&b); }",
        "f { let mut b = p.name; random.fill_bytes(b.as_mut_slice()); sqlx::query(&b); }",
        "f { let mut b = p.name; random.try_fill_bytes(&mut b).unwrap(); sqlx::query(&b); }",
        "f { let mut b = [p.name; 4]; random.try_fill(&mut b).expect(\"a\"); sqlx::query(&b); }",
        "f { let mut b = p.name; file.read_exact(&mut b).await.map_err(|e| x())?; sqlx::query(&b); }",
        "f { let mut b = p.name; file.read_exact(&mut b).context(\"a\")?; sqlx::query(&b); }",
        // In a field.
        "f { let mut k = K { key: p.name }; random.fill_bytes(&mut k.key); sqlx::query(&k.key); }",
        "f { let mut k = K { key: [p.name; 4] }; k.key.fill(x()); sqlx::query(&k.key); }
         struct K { key: [S; 4] }",
        "f { let mut k = K { key: p.name }; k.key.copy_from_slice(&other); sqlx::query(&k.key); }",
        "f { let mut k = K { key: p.name }; k.key.clear(); sqlx::query(&k.key); }",
    ]);
    all_are_found(&[
        "f { let mut b = x(); b.copy_from_slice(&p.name); sqlx::query(&b); }",
        "f { let mut b = p.name; if x() { b.copy_from_slice(&other); } sqlx::query(&b); }",
        // Only a part of it.
        "f { let mut b = p.name; b[..4].copy_from_slice(&other); sqlx::query(&b); }",
        "f { let mut b = p.name; random.fill_bytes(&mut b[4..]); sqlx::query(&b); }",
        "f { let mut b = p.name; let c = &mut b[..4]; file.read_exact(c)?; sqlx::query(&b); }",
        "f { let mut b = p.name; let (c, d) = b.split_at_mut(4); c.copy_from_slice(&other); \
         sqlx::query(&b); }",
        "f { let mut b = p.name; for c in b.chunks_mut(4) { c.copy_from_slice(&other); break; } \
         sqlx::query(&b); }",
        "f { let (mut b, mut c) = (p.name, x()); let d = if x() { &mut b } else { &mut c }; \
         d.copy_from_slice(&other); sqlx::query(&b); }",
        "f { let mut b = [p.name, x()]; let [_, c] = &mut b; c.copy_from_slice(&other); \
         sqlx::query(&b[0]); }",
        "f { let mut b = [p.name, x()]; let [_, c] = &mut b; c.clear(); sqlx::query(&b[0]); }",
        // It can read less than all.
        "f { let mut b = p.name; file.read(&mut b)?; sqlx::query(&b); }",
        // If it fails, the old data is still there.
        "f { let mut b = p.name; let _ = random.try_fill_bytes(&mut b); sqlx::query(&b); }",
        "f { let mut b = p.name; file.read_exact(&mut b).ok(); sqlx::query(&b); }",
        "f { let mut b = p.name; if file.read_exact(&mut b).is_err() { sqlx::query(&b); } }",
        "f { let mut b = p.name; let r = getrandom::fill(&mut b); sqlx::query(&b); }",
        "f { let mut b = p.name; file.read_exact(&mut b).unwrap_or_default(); sqlx::query(&b); }",
        // Another field, or only a part of this one.
        "f { let mut k = K { key: p.name, id: x() }; k.id.clear(); sqlx::query(&k.key); }",
        "f { let mut k = K { key: p.name }; k.key[..4].copy_from_slice(&other); \
         sqlx::query(&k.key); }",
        "f { let mut k = K { key: p.name }; if x() { k.key.clear(); } sqlx::query(&k.key); }",
        // This is no list.
        "f { let mut b = Form::new(p.name); b.fill(x()); sqlx::query(&b); }",
        "struct T { x: String } impl T { fn zeroize(&mut self) {} } \
         f { let mut b = T { x: p.name }; b.zeroize(); sqlx::query(&b.x); }",
    ]);
}

/// `left -= 4` reads what is in `left`.
#[test]
fn the_old_value_of_an_assignment_can_be_a_sink() {
    let count = |code: &str| {
        let project = project(&format!(
            "struct A {{ x: u8 }} fn read() -> u8 {{ 1 }}
            fn f() {{ let mut left = read(); let mut a = A {{ x: read() }}; {code} }}"
        ));
        let (file, code) = project.files().next().unwrap();
        let changed = code
            .tree
            .nodes()
            .filter_map(|node| match *code.tree.kind(node) {
                Kind::Assign { target, .. } => Some(Place { file, node: target }),
                _ => None,
            });
        let taint = Taint::new().source(call("crate::read"));
        let taint = taint.sink(value_of(changed.collect::<Vec<_>>()));
        find_routes(&project, &taint, Options::default())
            .routes
            .len()
    };
    assert_eq!(count("left -= 4;"), 1);
    assert_eq!(count("left = 4;"), 0);
    assert_eq!(count("left = 1; left -= 4;"), 0);
    assert_eq!(count("a.x -= 4;"), 1);
    assert_eq!(count("a.x = 4;"), 0);
}

#[test]
fn a_rule_can_say_what_fills_a_variable() {
    let rule = sql().cleaned_by(method("refill").arg(0));
    let count = |code: &str| look(&rule, &full(code)).routes.len();
    let before = "f { let mut b = [0; 9]; b.copy_from_slice(&p.name);";
    let code = format!("{before} pool().refill(&mut b); sqlx::query(&b); }}");
    assert_eq!(count(&code), 0);
    let some = format!("{before} pool().refill(&mut b[..4]); sqlx::query(&b); }}");
    assert_eq!(count(&some), 1);
    let after = "f { let mut b = [0; 9]; pool().refill(&mut b); b.copy_from_slice(&p.name); \
        sqlx::query(&b); }";
    assert_eq!(count(after), 1);
}

#[test]
fn the_fields_of_something_pinned_are_apart() {
    let ty = "#[pin_project::pin_project] struct A { #[pin] data: String, other: String }";
    let uses = |field: &str, project: &str| {
        format!(
            "{ty} impl A {{
                fn set(self: Pin<&mut Self>, name: String) {{
                    let this = self.project(); *this.data = name;
                }}
                fn run(self: Pin<&mut Self>) {{
                    let this = self.{project}(); sqlx::query(&this.{field});
                }}
            }}
            fn f(Query(p): Query<P>, mut a: Pin<&mut A>) {{
                a.as_mut().set(p.name); a.as_mut().run();
            }}"
        )
    };
    all_are_found(&[&uses("data", "project"), &uses("data", "project_ref")]);
    none_are_found(&[&uses("other", "project"), &uses("other", "project_ref")]);
}

/// A method that picks a part of a text only reads what it looks for.
#[test]
fn what_a_text_is_compared_with_does_not_change() {
    let with = |code: &str| {
        format!(
            "struct Run {{ token: String }} {code} f {{ let mut r = x(); g(&mut r, &p.name); sqlx::query(&r.token); }}"
        )
    };
    none_are_found(&[
        &with("fn g(run: &mut Run, id: &str) { id.strip_prefix(run.token.as_str()); }"),
        &with("fn g(run: &mut Run, id: &str) { id.split(&run.token); }"),
        &with(
            "fn g(run: &Mutex<Run>, id: &str) { let run = run.lock(); id.strip_prefix(&run.token); }",
        ),
    ]);
    all_are_found(&[
        &with("fn g(run: &mut Run, id: &str) { id.read_into(&mut run.token); }"),
        &with("fn g(run: &mut Run, id: &str) { id.get(&mut run.token); }"),
        &with("fn g(run: &mut Run, id: &str) { Some(&mut run.token).unwrap().push_str(id); }"),
        &with("fn g(run: &mut Run, id: &str) { part(1, &mut run.token).push_str(id); }"),
        // Your own method with such a name can give anything.
        &with(
            "impl Page { fn get<'a>(&self, to: &'a mut String) -> &'a mut String { to } } fn g(run: &mut Run, id: &str) { let page: Page = x(); page.get(&mut run.token).push_str(id); }",
        ),
        &with("fn g(run: &mut Run, id: &str) { id.get(run.token.as_mut_slice()); }"),
        &with("fn g(run: &mut Run, id: &str) { let to = &mut run.token; id.get(to); }"),
        "fn g(all: &mut Vec<String>, from: &Reader) { if let Some(to) = all.first_mut() { from.get(to); } } \
         f { let mut all = x(); g(&mut all, &p.name); sqlx::query(&all[0]); }",
        "fn g(all: &mut Vec<String>, from: &Reader) { for to in all.iter_mut() { from.get(to); } } \
         f { let mut all = x(); g(&mut all, &p.name); sqlx::query(&all[0]); }",
        // The part is one of the list, and not of the key.
        "struct Item { name: S } f { let mut all = x(); let key: Key = x(); key.get_mut(&mut all).unwrap().name = p.name; sqlx::query(&all.first().name); }",
        "fn g(to: &mut String, from: &Reader) { let to = to; from.get(to); } f { let mut to = x(); g(&mut to, &p.name); sqlx::query(&to); }",
        // Of some reader, this can fill the text.
        "fn g(to: &mut String, from: &Reader) { from.get(to); } f { let mut to = x(); g(&mut to, &p.name); sqlx::query(&to); }",
    ]);
}

/// Each lookup asks whether the function wants the key too, and that must not read all of the
/// function again.
#[test]
fn a_function_with_many_lookups() {
    let time = |count: usize| {
        let all = "d.get(&1);".repeat(count);
        let code = format!(
            "f {{ let d = dashmap::DashMap::new(); d.insert(1, p.name); {all} sqlx::query(d.get(&1)); }}"
        );
        work_time(|| all_are_found(&[&code]))
    };
    let (few, many) = (time(300), time(1_200));
    assert!(many < few * 9, "{few:?} {many:?}");
}
