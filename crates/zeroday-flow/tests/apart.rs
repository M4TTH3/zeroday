//! Values that are near the data, but do not have it.

mod support;

use support::{all_are_found, full, look, none_are_found, sql};
use zeroday_flow::method;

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

#[test]
fn a_rule_can_say_what_fills_a_variable() {
    let rule = sql().cleaned_by(method("fill_bytes").arg(0));
    let count = |code: &str| look(&rule, &full(code)).routes.len();
    let before = "f { let mut b = [0; 9]; b.copy_from_slice(&p.name);";
    let code = format!("{before} rng().fill_bytes(&mut b); sqlx::query(&b); }}");
    assert_eq!(count(&code), 0);
    let some = format!("{before} rng().fill_bytes(&mut b[..4]); sqlx::query(&b); }}");
    assert_eq!(count(&some), 1);
    let after = "f { let mut b = [0; 9]; rng().fill_bytes(&mut b); b.copy_from_slice(&p.name); \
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
