//! Checks what is reported on small programs. The code comes from the Rust
//! reader.

use zeroday_ast::{Package, Place, Project};
use zeroday_flow::{
    Options, Outcome, Taint, any_of, call, field, find_routes, input_of_type, method,
    parse_to_number, value_of, web_request_params,
};

fn project(files: &[(&str, &str)]) -> Project {
    let read = |(path, code): &(&str, &str)| {
        let tree = zeroday_rust::read((*code).to_owned());
        assert_eq!(tree.unread(), [], "{path}");
        ((*path).to_owned(), tree)
    };
    Project::new(
        files.iter().map(read).collect(),
        Vec::<Package>::new(),
        zeroday_libraries::known(),
    )
}

fn sql() -> Taint {
    Taint::new()
        .source(web_request_params())
        .sink(call("sqlx::query").arg(0))
        .cleaned_by(parse_to_number())
}

fn look(taint: &Taint, code: &str) -> (Project, Outcome) {
    let project = project(&[("src/lib.rs", code)]);
    let outcome = find_routes(&project, taint, Options::default());
    (project, outcome)
}

/// Each route, as the lines it goes through.
fn lines(taint: &Taint, code: &str) -> Vec<Vec<usize>> {
    let (project, outcome) = look(taint, code);
    let line = |place: zeroday_ast::Place| {
        let tree = &project.file(place.file).tree;
        tree.line(tree.node(place.node).span.start)
    };
    let routes = outcome.routes.iter();
    routes
        .map(|way| way.stops.iter().map(|stop| line(stop.place)).collect())
        .collect()
}

/// Puts code into a function with untrusted text `p`, and counts reports.
fn count(taint: &Taint, body: &str) -> usize {
    let code = format!("fn f(Query(p): Query<P>, db: Db) {{ {body} }} {HELPERS}");
    look(taint, &code).1.routes.len()
}

const HELPERS: &str = "
    struct P { name: String, sort: String, page: u32, id: Option<i64>, kind: Sort }
    enum Sort { Up, Down }
    fn same(x: &str) -> &str { x }
    fn length(x: &str) -> usize { x.len() }
    fn fixed(x: &str) -> &str { \"a\" }
    fn second(x: &str, y: &str) -> String { y.to_owned() }
    fn fill(list: &mut String, x: &str) { list.push_str(x); }
    fn store(list: &mut String, x: &str) { }
    fn save(x: &str) { sqlx::query(x); }
    fn deep(x: &str) { save(&format!(\"a {x}\")); }
    fn ask(x: &str) -> Result<String> { Ok(x.to_owned()) }
    fn fail(x: &str) -> Result<String> { Err(x.to_owned()) }
    fn is_allowed(x: &str) -> bool { x == \"a\" }
    fn check(x: &str) -> Result<()> { Ok(()) }
    async fn later(x: &str) -> String { x.to_owned() }
";

#[test]
fn untrusted_text_is_followed() {
    for body in [
        "sqlx::query(&p.name);",
        "let q = p.name; sqlx::query(&q);",
        "let q = format!(\"a {}\", p.name); sqlx::query(&q);",
        "let n = p.name; let q = format!(\"a {n}\"); sqlx::query(&q);",
        "let q = text!(\"a\", \"name\" => p.name); sqlx::query(&q);",
        "let P { #[cfg(unix)] name, .. } = p; sqlx::query(&name);",
        "sqlx::query(&(\"a\".to_owned() + &p.name));",
        "let q = [\"a\", &p.name].concat(); sqlx::query(&q);",
        "let q = P { name: p.name, ..x }; sqlx::query(&q.name);",
        "let q = P { sort: x, ..p }; sqlx::query(&q.name);",
        "let (a, b) = (1, p.name); sqlx::query(&b);",
        "let P { name, .. } = p; sqlx::query(&name);",
        "let x: &str = p.name.trim(); sqlx::query(x);",
        // Values that change in place.
        "let mut q = String::new(); q.push_str(&p.name); sqlx::query(&q);",
        "let mut q = String::new(); q += &p.name; sqlx::query(&q);",
        "let mut q = String::new(); write!(q, \"a {}\", p.name); sqlx::query(&q);",
        "let mut q = String::new(); write!(&mut q, \"a {}\", p.name); sqlx::query(&q);",
        "let mut q = String::new(); go(&mut q, &p.name); sqlx::query(&q);",
        "let mut q = String::new(); let r = &mut q; r.push_str(&p.name); sqlx::query(&q);",
        "let mut q = String::new(); let r = &mut q; *r = p.name; sqlx::query(&q);",
        "let mut o = Options::new(); o.name = p.name; sqlx::query(&o.name);",
        "let mut v = vec![]; v.push(p.name); sqlx::query(&v[0]);",
        "let mut v = vec![String::new()]; v[0] = p.name; sqlx::query(&v[0]);",
        "let mut v = V::new(); v.get_mut(0).push(p.name); sqlx::query(&v);",
        // Where it goes next.
        "let q = if a { \"a\" } else { &p.name }; sqlx::query(q);",
        "let mut q = \"a\"; if a { q = &p.name; } sqlx::query(q);",
        "let q = match a { 1 => \"a\", _ => &p.name }; sqlx::query(q);",
        "let mut q = \"a\"; loop { sqlx::query(q); q = &p.name; }",
        "let mut q = \"a\"; for i in list { sqlx::query(q); q = &p.name; }",
        "let mut q = \"a\"; while go() { if x { q = &p.name; break; } } sqlx::query(q);",
        "let q = loop { if x { break &p.name; } }; sqlx::query(q);",
        "let q = 'a: { if x { break 'a &p.name; } \"a\" }; sqlx::query(q);",
        "let mut q = \"a\"; 'a: loop { loop { q = &p.name; break 'a; } } sqlx::query(q);",
        "for x in p.name.split(',') { sqlx::query(x); }",
        "while let Some(x) = p.name.next() { sqlx::query(x); }",
        "if let Some(x) = p.name.strip_prefix(\"a\") { sqlx::query(x); }",
        "let Some(x) = p.name.get(1..) else { return; }; sqlx::query(x);",
        "match p.name.as_str() { x => sqlx::query(x) };",
        "match p.name.find('a') { Some(x) if x > 1 => 1, _ => { sqlx::query(&p.name); 2 } };",
        "if a && b(&p.name) || c { sqlx::query(&p.name); }",
        // Closures and async.
        "let q = Some(p.name).map(|x| format!(\"a {x}\")); sqlx::query(&q);",
        "p.name.split(',').for_each(|x| { sqlx::query(x); });",
        "let q = a.unwrap_or_else(|| p.name.clone()); sqlx::query(&q);",
        "let g = |x: &str| { sqlx::query(x); }; g(&p.name);",
        "let g = || p.name.clone(); sqlx::query(&g());",
        "let mut q = String::new(); list.each(|x| q.push_str(&p.name)); sqlx::query(&q);",
        "list.map(|x| { if x { return 1; } 2 }); sqlx::query(&p.name);",
        "let q = async { p.name }.await; sqlx::query(&q);",
        "tokio::spawn(async move { sqlx::query(&p.name).await });",
        "p.name.lines().for_each(sqlx::query);",
        "Some(p.name).map(String::from).map(sqlx::query);",
        // Unknown functions.
        "let q = other::clean(&p.name); sqlx::query(&q);",
        "let q = db.load(&p.name).await?; sqlx::query(&q);",
        "sqlx::query(AssertSqlSafe(p.name));",
        // Our own functions.
        "sqlx::query(same(&p.name));",
        "sqlx::query(&second(\"a\", &p.name));",
        "save(&p.name);",
        "deep(&p.name);",
        "let q = ask(&p.name)?; sqlx::query(&q);",
        "let mut q = String::new(); fill(&mut q, &p.name); sqlx::query(&q);",
        "let q = later(&p.name).await; sqlx::query(&q);",
        "p.name.lines().for_each(save);",
        "let q = p.name.lines().map(same).collect(); sqlx::query(&q);",
    ] {
        assert_eq!(count(&sql(), body), 1, "{body}");
    }
}

#[test]
fn safe_code_is_left_alone() {
    for body in [
        "sqlx::query(\"a\");",
        "sqlx::query(&db.name);",
        "sqlx::query(\"a\").bind(&p.name);",
        "let q = p.name; let q = \"a\"; sqlx::query(q);",
        "let mut q = p.name; q = \"a\"; sqlx::query(q);",
        "let q = &p.name; { let q = \"a\"; sqlx::query(q); }",
        "let (a, b) = (1, p.name); sqlx::query(a);",
        "sqlx::query(if p.name == \"a\" { \"a\" } else { \"b\" });",
        "let q = match p.name.as_str() { \"a\" => \"a\", _ => \"b\" }; sqlx::query(q);",
        "if a { return sqlx::query(\"a\"); let q = p.name; }",
        "panic!(); sqlx::query(&p.name);",
        "return; sqlx::query(&p.name);",
        "loop { } sqlx::query(&p.name);",
        "let mut q = String::new(); q.push_str(\"a\"); println!(\"{}\", p.name); sqlx::query(&q);",
        "let mut v = vec![]; v.contains(&p.name); sqlx::query(&v);",
        // Numbers cannot hold text.
        "let q = format!(\"a {}\", p.page); sqlx::query(&q);",
        "let q = text!(\"a\", \"page\" => p.page); sqlx::query(&q);",
        "let P { #[cfg(unix)] page, #[cfg(unix)] name, .. } = p; sqlx::query(&page);",
        "let id = p.name.parse::<i64>()?; sqlx::query(&format!(\"{id}\"));",
        "let id: i64 = p.name.parse()?; sqlx::query(&format!(\"{id}\"));",
        "let id = p.name.parse::<i64>().map_err(|e| x)?; sqlx::query(&format!(\"{id}\"));",
        "if let Some(id) = p.id { sqlx::query(&format!(\"{id}\")); }",
        "sqlx::query(&format!(\"{}\", p.name.len()));",
        "sqlx::query(&format!(\"{:?}\", p.kind));",
        "let n = p.name as u64; sqlx::query(&format!(\"{n}\"));",
        // An error is not data.
        "let x = go().map_err(|_| p.name)?; sqlx::query(&x);",
        "let x = go().context(p.name)?; sqlx::query(&x);",
        "let x = COLUMNS.get(&p.name).unwrap(); sqlx::query(x);",
        // Our own functions.
        "sqlx::query(&format!(\"{}\", length(&p.name)));",
        "sqlx::query(fixed(&p.name));",
        "sqlx::query(&second(&p.name, \"a\"));",
        "let q = fail(&p.name)?; sqlx::query(&q);",
        "let mut q = String::new(); store(&mut q, &p.name); sqlx::query(&q);",
        // An input is not changed by a call that cannot do that.
        "let q = String::new(); go(&q, &p.name); sqlx::query(&q);",
    ] {
        assert_eq!(count(&sql(), body), 0, "{body}");
    }
}

#[test]
fn a_route_has_each_line_once() {
    let code = "use axum::extract::Query;
async fn list(
    Query(p): Query<Params>,
) {
    let name = &p.name;
    let q = format!(
        \"SELECT * FROM users WHERE name = '{}'\",
        name,
    );
    sqlx::query(&q).fetch_all(&db).await;
}";
    assert_eq!(lines(&sql(), code), [[3, 5, 6, 10]]);
}

#[test]
fn a_route_goes_through_other_functions() {
    let code = "fn f(Query(p): Query<P>) {
    let q = build(&p.name);
    save(&q);
}
fn build(name: &str) -> String {
    format!(\"a {name}\")
}
fn save(q: &str) {
    sqlx::query(q);
}";
    assert_eq!(lines(&sql(), code), [[1, 2, 5, 6, 3, 8, 9]]);
}

#[test]
fn a_loop_ends_and_shows_the_first_way() {
    let code = "fn f(Query(p): Query<P>) {
    let mut q = String::new();
    let mut last = String::new();
    for word in p.words {
        q.push_str(&last);
        last = format!(\"{q} {word}\");
    }
    sqlx::query(&last);
}";
    assert_eq!(lines(&sql(), code), [[1, 4, 6, 8]]);
}

#[test]
fn guesses_are_listed() {
    for (value, guess) in [
        ("tidy(p.name.trim())", "tidy(p.name.trim())"),
        // Here it is the function that gets to another one.
        ("Some(p.name).map(lib::tidy)", "lib::tidy"),
        ("load(p.name).map_err(lib::tidy)", "lib::tidy"),
    ] {
        let code = format!(
            "fn load(x: String) -> Result<u8, String> {{ Err(x) }}
             fn f(Query(p): Query<P>) {{ let q = {value}; sqlx::query(&q); }}"
        );
        let (project, outcome) = look(&sql().through_errors(), &code);
        let tree = &project.files().next().unwrap().1.tree;
        let guesses = outcome.routes[0].stops.iter().filter_map(|stop| stop.guess);
        let code = guesses.map(|call| tree.text(tree.node(call).span));
        assert_eq!(code.collect::<Vec<_>>(), [guess], "{value}");
    }
}

#[test]
fn functions_that_call_each_other_are_followed() {
    let code = "fn f(Query(p): Query<P>) { odd(&p.name, 3); }
        fn odd(x: &str, n: u8) { if n == 0 { sqlx::query(x); } even(x, n - 1); }
        fn even(x: &str, n: u8) { odd(&format!(\"{x}\"), n - 1); }
        fn alone(x: &str) -> String { if go() { alone(x) } else { x.to_owned() } }
        fn g(Query(p): Query<P>) { sqlx::query(&alone(&p.name)); }";
    assert_eq!(lines(&sql(), code).len(), 2);
}

#[test]
fn every_kind_of_source_is_known() {
    for code in [
        "use axum::extract::Path; fn f(Path(x): Path<String>) { sqlx::query(&x); }",
        "use axum::extract::*; fn f(Path(x): Path<String>) { sqlx::query(&x); }",
        "use actix_web::web; fn f(x: web::Path<String>) { sqlx::query(&x.into_inner()); }",
        "use actix_web::HttpRequest; fn f(x: HttpRequest) { sqlx::query(x.query_string()); }",
        "use actix_web::HttpRequest; fn f(x: &HttpRequest) { sqlx::query(x.query_string()); }",
        "fn f(x: Option<Query<P>>) { if let Some(Query(x)) = x { sqlx::query(&x.name); } }",
        "fn f(Valid(Json(x)): Valid<Json<P>>) { sqlx::query(&x.name); }",
        "fn f() { get(|Query(x): Query<P>| async move { sqlx::query(&x.name); }); }",
        "struct A; impl A { fn f(&self, Json(x): Json<P>) { sqlx::query(&x.name); } }",
    ] {
        assert_eq!(look(&sql(), code).1.routes.len(), 1, "{code}");
    }
    for code in [
        "use std::path::Path; fn f(x: &Path) { sqlx::query(x); }",
        "use std::path::*; fn f(x: &Path) { sqlx::query(x); }",
        "use super::*; fn f(x: Option<&Path>) { sqlx::query(x); }",
        "use axum::extract::State; fn f(State(x): State<Db>) { sqlx::query(x.name); }",
        "use axum::extract::State; fn f(State(x): State<Cache<Json<P>>>) { sqlx::query(x.name); }",
        "use axum::extract::Path; fn f(Path(x): Path<u32>) { sqlx::query(&format!(\"{x}\")); }",
        "fn f(x: String) { sqlx::query(&x); }",
    ] {
        assert_eq!(look(&sql(), code).1.routes.len(), 0, "{code}");
    }
    let env = Taint::new()
        .source(call("std::env::args"))
        .sink(call("run"));
    let code = "use std::env; fn f() { let a = env::args().nth(1); run(1, a); }";
    assert_eq!(look(&env, code).1.routes.len(), 1);
    let given_back = "fn a() -> String { std::env::args().next() } fn f() { let x = a(); run(x); }
        fn fill(x: &mut String) { x.push_str(&a()); }
        fn g() { let mut x = String::new(); fill(&mut x); run(&x); }";
    assert_eq!(look(&env, given_back).1.routes.len(), 2);
}

#[test]
fn methods_are_found_after_a_call() {
    let shell = Taint::new()
        .source(web_request_params())
        .sink(method("arg").after("Command::new"))
        .only_named_sinks();
    for (body, expected) in [
        ("Command::new(\"ls\").arg(&p.name);", 1),
        ("Command::new(\"ls\").env(1, 2).arg(\"a\").arg(&p.name);", 1),
        ("let mut c = Command::new(\"ls\"); c.arg(&p.name);", 1),
        ("let c = &mut Command::new(\"ls\"); c.arg(&p.name);", 1),
        ("App::new(\"ls\").arg(&p.name);", 0),
        ("Command::new(&p.name);", 0),
    ] {
        assert_eq!(count(&shell, body), expected, "{body}");
    }
    let code = "use std::process::Command;
        fn add(c: &mut Command, x: &str) { c.arg(x); }
        fn f(Query(p): Query<P>) { add(&mut Command::new(\"ls\"), &p.name); }";
    assert_eq!(look(&shell, code).1.routes.len(), 1);
}

#[test]
fn library_functions_of_the_same_kind_are_added() {
    for (code, expected) in [
        (
            "use rusqlite::Connection; fn f(db: &Connection, Query(p): Query<P>) { db.execute(&p.name, []); }",
            1,
        ),
        (
            "use rusqlite::Connection; fn f(Query(p): Query<P>) { let db = Connection::open(\"a\")?; db.execute(&p.name, []); }",
            1,
        ),
        (
            "use rusqlite::Connection; fn f(db: &Connection, Query(p): Query<P>) { db.execute(\"a\", [p.name]); }",
            0,
        ),
        (
            "use sqlx::PgPool; fn f(State(db): State<PgPool>, Query(p): Query<P>) { db.execute(&*p.name); }",
            1,
        ),
        ("fn f(Query(p): Query<P>) { sqlx::raw_sql(&p.name); }", 1),
        (
            "use sqlx::raw_sql as go; fn f(Query(p): Query<P>) { go(&p.name); }",
            1,
        ),
        ("fn f(Query(p): Query<P>) { std::fs::read(&p.name); }", 0),
        // The import can come from a macro.
        (
            "fn f(Query(p): Query<P>) { QueryBuilder::new(&p.name); }",
            1,
        ),
        (
            "struct QueryBuilder; fn f(Query(p): Query<P>) { QueryBuilder::new(&p.name); }",
            0,
        ),
    ] {
        assert_eq!(look(&sql(), code).1.routes.len(), expected, "{code}");
    }
    let code = "fn f(Query(p): Query<P>) { sqlx::raw_sql(&p.name); }";
    assert_eq!(look(&sql().only_named_sinks(), code).1.routes.len(), 0);
}

const LOAD: &str = "
    fn load(text: &str, strict: bool) -> String {
        if strict { esc(text) } else { text.to_string() }
    }
    fn outer(text: &str, strict: bool) -> String { load(text, strict) }";

#[test]
fn precise_tells_true_and_false_apart() {
    let rule = sql().cleaned_by(call("esc"));
    let safe = format!("fn f(Query(p): Query<P>) {{ sqlx::query(&load(&p.name, true)); }} {LOAD}");
    let bug = safe.replace("true", "false");
    let outer = safe.replace("&load(", "&outer(");
    let named = safe
        .replace("sqlx", "let on = true; sqlx")
        .replace("true))", "on))");
    for (code, normal, precise) in [(&safe, 1, 0), (&bug, 1, 1), (&outer, 1, 0), (&named, 1, 0)] {
        assert_eq!(look(&rule, code).1.routes.len(), normal, "{code}");
        assert_eq!(
            look(&rule.clone().precise(), code).1.routes.len(),
            precise,
            "{code}"
        );
    }
}

/// 5 inputs that are `true` or `false` give 32 different sets.
#[test]
fn precise_gives_up_on_too_many_sets() {
    let mut code = "fn load(x: &str, a: bool, b: bool, c: bool, d: bool, e: bool) -> String {
        if a { esc(x) } else { x.to_owned() } }"
        .to_owned();
    for number in 0..32 {
        let on = |bit: usize| number >> bit & 1 == 1;
        let sets = format!("{}, {}, {}, {}", on(0), on(1), on(2), on(3));
        code += &format!(
            "fn f{number}(Query(p): Query<P>) {{ sqlx::query(&load(&p.name, {sets}, {})); }}",
            on(4)
        );
    }
    let rule = sql().cleaned_by(call("esc")).precise();
    assert_eq!(look(&rule, &code).1.routes.len(), 32);
}

#[test]
fn a_long_route_loses_its_middle() {
    let steps = (1..100).map(|n| format!("let a{n} = a{};\n", n - 1));
    let steps: String = steps.collect();
    let code = format!("fn f(Query(a0): Query<P>) {{\n{steps}sqlx::query(&a99); }}");
    let routes = lines(&sql(), &code);
    assert_eq!(routes[0].len(), 50);
    assert_eq!((routes[0][0], routes[0][49]), (1, 101));
    let gaps = look(&sql(), &code).1.routes[0]
        .stops
        .iter()
        .map(|stop| stop.is_after_gap)
        .collect::<Vec<bool>>();
    assert_eq!(gaps.iter().position(|&gap| gap), Some(25));
}

#[test]
fn a_function_that_is_too_long_is_skipped() {
    let long = "go(1);".repeat(110_000);
    let code = format!(
        "fn f(Query(p): Query<P>) {{ {long} sqlx::query(&p.name); }}
        fn g(Query(p): Query<P>) {{ sqlx::query(&p.name); }}"
    );
    let (_, outcome) = look(&sql(), &code);
    assert_eq!((outcome.routes.len(), outcome.skipped.len()), (1, 1));
}

#[test]
fn fast_does_not_look_into_functions() {
    let fast = sql().fast();
    assert_eq!(count(&fast, "save(&p.name);"), 0);
    assert_eq!(count(&fast, "sqlx::query(fixed(&p.name));"), 1);
}

#[test]
fn a_trusted_check_makes_a_value_safe() {
    let rule = sql()
        .trusted_check("crate::is_allowed")
        .trusted_check("crate::check");
    for (body, expected) in [
        ("if is_allowed(&p.sort) { sqlx::query(&p.sort); }", 0),
        (
            "if is_allowed(&p.sort) { let q = format!(\"{}\", p.sort); sqlx::query(&q); }",
            0,
        ),
        (
            "if is_allowed(p.sort.as_str()) { sqlx::query(p.sort.as_str()); }",
            0,
        ),
        (
            "if !is_allowed(&p.sort) { return; } sqlx::query(&p.sort);",
            0,
        ),
        ("if a && is_allowed(&p.sort) { sqlx::query(&p.sort); }", 0),
        ("check(&p.sort)?; sqlx::query(&p.sort);", 0),
        ("check(&p.sort).map_err(|_| x)?; sqlx::query(&p.sort);", 0),
        (
            "check(&p.sort).wrap_err_with(|| x)?; sqlx::query(&p.sort);",
            0,
        ),
        (
            "check(&p.sort).inspect(|_| log()).context(x)?; sqlx::query(&p.sort);",
            0,
        ),
        ("check(&p.sort).ok().ok_or(x)?; sqlx::query(&p.sort);", 0),
        // We do not know yet that nothing goes on after this.
        ("check(&p.sort).unwrap(); sqlx::query(&p.sort);", 1),
        // One build does not ask.
        (
            "#[cfg(test)] let ok = true; #[cfg(not(test))] let ok = is_allowed(&p.sort); if ok { sqlx::query(&p.sort); }",
            1,
        ),
        // It goes on without a yes.
        (
            "check(&p.sort).unwrap_or_default(); sqlx::query(&p.sort);",
            1,
        ),
        (
            "check(&p.sort).or_else(|_| other())?; sqlx::query(&p.sort);",
            1,
        ),
        (
            "if check(&p.sort).is_err() { return; } sqlx::query(&p.sort);",
            0,
        ),
        (
            "if let Err(e) = check(&p.sort) { return; } sqlx::query(&p.sort);",
            0,
        ),
        (
            "let Ok(()) = check(&p.sort) else { return; }; sqlx::query(&p.sort);",
            0,
        ),
        (
            "match check(&p.sort) { Ok(_) => sqlx::query(&p.sort), Err(_) => a };",
            0,
        ),
        (
            "match check(&p.sort) { Ok(_) => a, Err(_) => sqlx::query(&p.sort) };",
            1,
        ),
        (
            "if let None = check(&p.sort).ok() { return; } sqlx::query(&p.sort);",
            0,
        ),
        (
            "if let None = check(&p.sort).ok() { sqlx::query(&p.sort); }",
            1,
        ),
        ("if is_allowed(&p.sort) { } sqlx::query(&p.sort);", 1),
        ("if is_allowed(&p.sort) { sqlx::query(&p.name); }", 1),
        ("if !is_allowed(&p.sort) { sqlx::query(&p.sort); }", 1),
        ("if a || is_allowed(&p.sort) { sqlx::query(&p.sort); }", 1),
        ("is_allowed(&p.sort); sqlx::query(&p.sort);", 1),
        ("check(&p.sort); sqlx::query(&p.sort);", 1),
        (
            "let q = p.sort.clone(); if is_allowed(&p.sort) { sqlx::query(&q); }",
            1,
        ),
        (
            "let mut q = p.sort; if is_allowed(&q) { q.push_str(&p.name); sqlx::query(&q); }",
            1,
        ),
        (
            "let mut q = p.sort; if is_allowed(&q) { q = p.name; sqlx::query(&q); }",
            1,
        ),
        (
            "let q = is_allowed(&p.sort).then_some(p.sort)?; sqlx::query(&q);",
            0,
        ),
        (
            "let q = is_allowed(&p.sort).then_some(p.sort.as_str())?; sqlx::query(q);",
            0,
        ),
        (
            "let q = is_allowed(&p.sort).then(|| p.sort.clone())?; sqlx::query(&q);",
            0,
        ),
        ("is_allowed(&p.sort).then(|| sqlx::query(&p.sort));", 0),
        (
            "if let Some(q) = is_allowed(&p.sort).then_some(&p.sort) { sqlx::query(q); }",
            0,
        ),
        (
            "let q = is_allowed(&p.sort).then_some(p.name)?; sqlx::query(&q);",
            1,
        ),
        (
            "let q = (!is_allowed(&p.sort)).then_some(p.sort)?; sqlx::query(&q);",
            1,
        ),
        ("is_allowed(&p.sort).then(|| sqlx::query(&p.name));", 1),
        // This runs before anybody looks at the check.
        ("is_allowed(&p.sort).then_some(sqlx::query(&p.sort));", 1),
        // This one is not the `then` of `bool`.
        ("is_allowed(&p.sort).then(|_| sqlx::query(&p.sort));", 1),
        // A check in a block says the same, also with a `!`.
        (
            "let q = { is_allowed(&p.sort) }.then(|| p.sort)?; sqlx::query(&q);",
            0,
        ),
        (
            "let q = { !is_allowed(&p.sort) }.then(|| p.sort)?; sqlx::query(&q);",
            1,
        ),
        ("if { !is_allowed(&p.sort) } { sqlx::query(&p.sort); }", 1),
        (
            "if unsafe { !is_allowed(&p.sort) } { sqlx::query(&p.sort); }",
            1,
        ),
        (
            "let q = { ![\"a\", \"b\"].contains(&p.sort.as_str()) }.then(|| p.sort)?; sqlx::query(&q);",
            1,
        ),
        ("is_allowed(&p.sort).then_some(1); sqlx::query(&p.sort);", 1),
    ] {
        assert_eq!(count(&rule, body), expected, "{body}");
    }
    let own = "trait Then { fn then(&self, f: F) { f() } } impl Then for bool {}
        fn is_allowed(x: &str) -> bool { x == \"a\" }
        fn f(Query(p): Query<P>) { is_allowed(&p.sort).then(|| sqlx::query(&p.sort)); }";
    assert_eq!(look(&rule, own).1.routes.len(), 1);
    let code = "use sqlx::PgPool; fn is_allowed(x: &str) -> bool { x == \"a\" }
        fn f(db: PgPool, Query(p): Query<P>) { is_allowed(&p.sort).then_some(db.fetch_all(&p.sort)); }";
    assert_eq!(look(&rule, code).1.routes.len(), 1);
    // `other!` writes the `then` of this type.
    let own = "struct Check(bool); other! { Check } fn is_allowed(x: &str) -> Check { Check(true) }
        fn f(Query(p): Query<P>) { is_allowed(&p.sort).then(|| sqlx::query(&p.sort)); }";
    assert_eq!(look(&rule, own).1.routes.len(), 1);
    let own = "impl Sort { fn clone(&self) -> S { sqlx::query(&self.0); x() } }
        struct P { sort: Sort } struct Sort(String); fn is_allowed(x: &str) -> bool { x == \"a\" }
        fn f(Query(p): Query<P>) { is_allowed(&p.sort).then_some(p.sort.clone()); }";
    assert_eq!(look(&rule, own).1.routes.len(), 1);
}

/// Otherwise a fake for a test could hide a bug.
#[test]
fn a_method_in_a_file_of_tests_does_not_count() {
    let code = "pub struct Db(rusqlite::Connection);
        fn f(db: Db, Query(p): Query<P>) { db.execute(&p.name, []); }";
    let method = "trait Go { fn execute(&self, a: &str); }
        impl Go for crate::Db { fn execute(&self, a: &str) {} }";
    for (tests, count) in [("#[cfg(test)] mod other;", 1), ("mod other;", 0)] {
        let lib = format!("{tests} {code}");
        let project = project(&[("src/lib.rs", &lib), ("src/other.rs", method)]);
        let outcome = find_routes(&project, &sql(), Options::default());
        assert_eq!(outcome.routes.len(), count, "{tests}");
    }
}

/// `Path` can be the one of a web framework. A rule that asks for it means every one.
#[test]
fn a_rule_can_ask_for_a_type_that_nobody_can_find() {
    let every = Taint::new()
        .source(input_of_type("Path"))
        .sink(call("sqlx::query").arg(0));
    for code in [
        "use super::*; fn f(x: &Path) { sqlx::query(x); }",
        "fn f(x: &Path) { sqlx::query(x); }",
    ] {
        assert_eq!(look(&every, code).1.routes.len(), 1, "{code}");
        assert_eq!(look(&sql(), code).1.routes.len(), 0, "{code}");
    }
}

/// Many servers pass on who the visitor is in an `Extension`. That is no request, but it is
/// what a rule asks for.
#[test]
fn a_type_can_be_in_one_that_the_server_fills_in() {
    let user = Taint::new()
        .source(input_of_type("crate::User"))
        .sink(call("sqlx::query").arg(0));
    for (input, by_user, by_request) in [
        ("Extension(u): Extension<User>", 1, 0),
        ("u: Extension<Arc<User>>", 1, 0),
        ("State(u): State<User>", 1, 0),
        ("u: web::Data<User>", 1, 0),
        ("u: Option<Extension<User>>", 1, 0),
        ("u: Known", 1, 0),
        ("u: Json<User>", 1, 1),
        ("u: Extension<Json<User>>", 1, 0),
        ("u: Extension<Form<Other>>", 0, 0),
        ("u: Extension<other::User>", 0, 0),
        ("u: impl Handler<User>", 0, 0),
    ] {
        let code = format!(
            "struct User {{ name: String }} type Known = Extension<User>;
             fn f({input}) {{ sqlx::query(&u.name); }}"
        );
        assert_eq!(look(&user, &code).1.routes.len(), by_user, "{input}");
        assert_eq!(look(&sql(), &code).1.routes.len(), by_request, "{input}");
    }
}

#[test]
fn a_rule_can_describe_functions() {
    let unknown = "sqlx::query(&other::clean(&p.name, 1));";
    let reports = |taint: Taint| count(&taint, unknown);
    assert_eq!(reports(sql()), 1);
    assert_eq!(reports(sql().unknown_is_clean()), 0);
    assert_eq!(reports(sql().cleaned_by(call("other::clean"))), 0);
    assert_eq!(reports(sql().only_passes(call("other::clean").arg(0))), 1);
    assert_eq!(reports(sql().only_passes(call("other::clean").arg(1))), 0);
    // A constant is no function that `clean` can run.
    let constant = "sqlx::query(&other::clean(&p.name, LIMIT));";
    let only_the_limit = sql().only_passes(call("other::clean").arg(1));
    assert_eq!(count(&only_the_limit, constant), 0);
    // This comes before the code of the function.
    let own = "sqlx::query(same(&p.name));";
    assert_eq!(
        count(&sql().only_passes(call("crate::same").arg(1)), own),
        0
    );
}

/// `n.checked_add(5)` still is what the visitor chose, as `n + 5` is.
#[test]
fn a_number_keeps_its_data_in_arithmetic() {
    let runs = || {
        Taint::new()
            .source(web_request_params())
            .sink(call("other::run").arg(0))
            .unknown_is_clean()
    };
    for (count, codes) in [
        (
            1,
            &[
                "p.page + 5",
                "p.page.saturating_add(5)",
                "p.page.checked_add(5).unwrap()",
                "p.page.checked_add_signed(-5)?",
                "p.page.wrapping_mul(5)",
                "p.page.overflowing_sub(5).0",
                "p.page.strict_shl(5)",
                "p.page.checked_next_multiple_of(8)?",
                "p.page.pow(2)",
                "p.page.abs_diff(7)",
                "p.page.div_ceil(7) as usize",
                "p.page.to_usize().unwrap()",
                "5_u32.saturating_add(p.page)",
                "u32::saturating_add(p.page, 5)",
                "u32::from_be_bytes(p.page.to_be_bytes())",
                "(p.page as f64).sqrt().round() as u32",
            ][..],
        ),
        (
            0,
            &[
                "p.page.frobnicate(5)",
                "p.page.checked_frobnicate(5)",
                "p.page.leading_zeros()",
                "p.page.is_power_of_two()",
                "own.checked_add(p.page)",
                "own.saturating_pow()",
            ][..],
        ),
    ] {
        for code in codes {
            let code = format!(
                "fn f(Query(p): Query<P>, own: Own) {{ other::run({code}); }} struct P {{ page: u32 }}
                 struct Own; impl Own {{ fn checked_add(&self, n: u32) -> u32 {{ log(n); 5 }}
                     fn saturating_pow(&self) -> u32 {{ 5 }} }}"
            );
            assert_eq!(look(&runs(), &code).1.routes.len(), count, "{code}");
            let only_text = runs().cleaned_by(parse_to_number());
            assert_eq!(look(&only_text, &code).1.routes.len(), 0, "{code}");
        }
    }
}

#[test]
fn strict_ignores_what_hides_bugs() {
    let code = "fn f(Query(p): Query<P>) { sqlx::query(&other::clean(&p.name)); }";
    let project = project(&[("src/lib.rs", code)]);
    let strict = Options {
        is_strict: true,
        ..Options::default()
    };
    let (file, read) = project.files().next().unwrap();
    let is_call = |&node: &_| {
        let text = read.tree.text(read.tree.node(node).span);
        text == "other::clean(&p.name)"
    };
    let calls: Vec<Place> = read
        .tree
        .nodes()
        .filter(is_call)
        .map(|node| Place { file, node })
        .collect();
    for taint in [
        sql().unknown_is_clean(),
        sql().cleaned_by(call("other::clean")),
        sql().only_passes(call("other::clean").arg(1)),
        sql().cleaned_by(any_of(calls.clone())),
        sql().cleaned_by(value_of(calls)),
        // Somebody changed the rule and forgot what it had.
        Taint::new()
            .source(web_request_params())
            .sink(call("other::run").arg(0))
            .changed_from(sql()),
    ] {
        assert_eq!(
            find_routes(&project, &taint, Options::default())
                .routes
                .len(),
            0
        );
        assert_eq!(find_routes(&project, &taint, strict).routes.len(), 1);
        assert_eq!(find_routes(&project, &taint, strict).settings.len(), 1);
    }
    assert_eq!(
        find_routes(&project, &sql(), Options::default())
            .settings
            .len(),
        0
    );
}

#[test]
fn names_that_nobody_uses_are_listed() {
    let taint = sql()
        .source(call("crate::old_source"))
        .source(input_of_type("crate::OldInput"))
        .source(input_of_type("crate::Input"))
        .sink(call("crate::old_sink").arg(0))
        .sink(call("crate::sink").arg(0))
        .sink(method("run").after("crate::OldType::new"))
        .cleaned_by(call("tidy"))
        .trusted_check("crate::is_fine");
    let code = "struct Input; fn f(x: Input) { tidy(1); sink(2); } fn sink(x: u8) {}";
    let (_, outcome) = look(&taint, code);
    let expected = [
        ("source", "crate::old_source"),
        ("sink", "crate::old_sink"),
        ("sink", "crate::OldType::new"),
        ("trusted_check", "crate::is_fine"),
        ("source", "crate::OldInput"),
    ];
    let expected = expected.map(|(setting, name)| (setting, name.to_owned()));
    assert_eq!(outcome.unused, expected);
}

/// Somebody can scan the library itself, in another version.
#[test]
fn names_of_libraries_can_be_missing() {
    let package = |taint: &Taint| {
        let package = Package {
            name: "tar".into(),
            ..Package::default()
        };
        let code = "pub struct Archive; pub struct Path; impl Path { fn tidy(x: u8) {} }";
        let files = vec![("src/lib.rs".to_owned(), zeroday_rust::read(code.to_owned()))];
        let project = Project::new(files, vec![package], zeroday_libraries::known());
        find_routes(&project, taint, Options::default())
    };
    let rule = Taint::new()
        .source(call("tar::Archive::entries"))
        .source(input_of_type("tar::Entry"))
        .sink(call("std::fs::File::open").arg(0))
        .cleaned_by(call("Path::tidy"));
    let outcome = package(&rule);
    assert_eq!((outcome.unused.len(), outcome.short_names.len()), (2, 1));
    // What a project adds is still checked.
    let outcome = package(
        &rule
            .names_so_far_are_from_libraries()
            .source(call("tar::Archive::entires")),
    );
    let expected = [("source", "tar::Archive::entires".to_owned())];
    assert_eq!(outcome.unused, expected);
    assert_eq!(outcome.short_names, []);
}

/// Nothing would say why the value is still not safe.
#[test]
fn a_short_name_that_is_not_trusted_is_listed() {
    let taint = sql()
        .sink(call("save").arg(0))
        .cleaned_by(call("escape"))
        .cleaned_by(call("Text::escape"))
        .cleaned_by(call("tidy!"))
        .cleaned_by(call("crate::escape"))
        .cleaned_by(call("other::escape"))
        .cleaned_by(call("Safe"))
        .cleaned_by(call("for_tests"))
        .cleaned_by(method("tidied"))
        .cleaned_by(method("escape"))
        .cleaned_by(method("sort"))
        .cleaned_by(field("crate::Text::safe"))
        .trusted_check("is_word")
        .trusted_check("is_fine");
    let code = "fn save(x: &str) {} fn escape(x: &str) -> String { x.into() }
        struct Text { safe: String } impl Text {
            fn escape(x: &str) -> String { x.into() }
            fn tidied(&self) -> String { self.safe.clone() }
        }
        struct Safe(String); fn is_word(x: &str) -> bool { true }
        #[cfg(test)] mod tests { fn for_tests() {} }
        macro_rules! tidy { ($x:expr) => { $x } } fn f() { tidy!(1); }";
    let (_, outcome) = look(&taint, code);
    let expected = [
        ("cleaned_by", "escape"),
        ("cleaned_by", "Text::escape"),
        ("cleaned_by", "tidy!"),
        ("cleaned_by", "Safe"),
        ("cleaned_by", "tidied"),
        ("trusted_check", "is_word"),
    ];
    let expected = expected.map(|(setting, name)| (setting, name.to_owned()));
    assert_eq!(outcome.short_names, expected);
}

/// Your trait can also give a type of a library a method with this name. The one of a type that
/// surely is another one still counts.
#[test]
fn a_method_that_a_trait_adds_is_not_trusted() {
    let taint = sql().cleaned_by(method("tidied"));
    let counts = |added: &str, value: &str| {
        let code = format!(
            "trait Tidy {{ fn tidied(&self) -> String; }} {added}
            fn f(Query(p): Query<P>, mut w: lib::Writer) {{ sqlx::query({value}.tidied()); }}"
        );
        assert_eq!(look(&sql(), &code).1.routes.len(), 1, "{code}");
        let (_, outcome) = look(&taint, &code);
        let not_trusted = outcome.not_trusted.iter();
        let not_trusted: Vec<_> = not_trusted.map(|(by, name, _)| (*by, &**name)).collect();
        // It is always said if it does not count.
        let is_said = not_trusted == [("cleaned_by", "tidied")];
        assert_eq!(is_said, !outcome.routes.is_empty(), "{code}");
        !is_said
    };
    let for_type =
        |ty: &str| format!("impl Tidy for {ty} {{ fn tidied(&self) -> String {{ raw(self) }} }}");
    let by_macro = |ty: &str| {
        let made = for_type("$t");
        format!("macro_rules! tidy {{ ($t:ty) => {{ {made} }} }} tidy!({ty});")
    };
    let [writer, builder, put] = [
        "std::io::BufWriter::new(p.name)",
        // Nobody knows its type.
        "lib::Agent::builder().quiet().name(p.name)",
        "{ w.put(p.name); w }",
    ];
    let of_type = |ty: &str| format!("{{ let made: {ty} = lib::make(p.name); made }}");
    for (added, value) in [
        ("", writer),
        (&*for_type("Vec<u8>"), writer),
        (&for_type("other::Package"), writer),
        (&for_type("other::Package"), builder),
        (&for_type("other::PackageBuilder"), builder),
        (&for_type("other::Package"), put),
        (&for_type("str"), writer),
        (&for_type("other::Client"), put),
        (
            &for_type("reqwest::Client"),
            "reqwest::Client::builder().user_agent(p.name)",
        ),
        (&by_macro("other::Package"), builder),
        (&format!("struct Package; {}", by_macro("Package")), builder),
        (
            "macro_rules! kind { ($t:ident) => { struct $t; impl $t { fn tidied(&self) {} } } } kind!(Package);",
            builder,
        ),
    ] {
        assert!(counts(added, value), "should count: {added} {value}");
    }
    for (added, value) in [
        (&*for_type("std::io::BufWriter<String>"), writer),
        (&for_type("lib::AgentBuilder"), builder),
        (&for_type("lib::agent::Builder"), builder),
        (&for_type("lib::Agent"), builder),
        (
            &for_type("http::request::Builder"),
            "hyper::Request::builder().uri(p.name)",
        ),
        // The last step can give another type of the package, a `Result` or a text.
        (&for_type("lib::Package"), builder),
        (&for_type("lib_extra::Package"), builder),
        (&for_type("Result<lib::Agent, lib::Error>"), builder),
        (&for_type("String"), builder),
        (&for_type("[u8]"), builder),
        // One type can turn into another one by itself.
        (&for_type("lib::Package"), put),
        (&for_type("str"), put),
        (&for_type("str"), &of_type("String")),
        (&for_type("std::ffi::CStr"), &of_type("std::ffi::CString")),
        (&for_type("[u8]"), &of_type("lib::Bytes")),
        (
            &for_type("camino::Utf8Path"),
            &of_type("camino::Utf8PathBuf"),
        ),
        (
            &for_type("other::Client"),
            &of_type("lib::PooledConnection"),
        ),
        (&for_type("lib::Package"), "change(p.name)"),
        (&for_type("lib::Package"), "w.with(p.name)"),
        (
            &for_type("lib::Package"),
            "change(lib::Agent::builder().name(p.name))",
        ),
        (
            &for_type("lib::Package"),
            "lib::Agent::builder().name(p.name).build()",
        ),
        (&for_type("lib::Writer"), put),
        (&for_type("&mut lib::AgentBuilder"), builder),
        // Another name for the same type.
        (
            &format!("type Made = lib::AgentBuilder; {}", for_type("Made")),
            builder,
        ),
        (
            &format!("type Out = std::io::BufWriter<String>; {}", for_type("Out")),
            writer,
        ),
        (
            &format!(
                "mod own {{ pub use lib::AgentBuilder as Quiet; }} {}",
                for_type("own::Quiet")
            ),
            builder,
        ),
        (
            &format!("type Made = lib::AgentBuilder; {}", by_macro("Made")),
            builder,
        ),
        (&by_macro("lib::AgentBuilder"), builder),
        (
            &format!("{} lib::each!(tidy);", by_macro("$other")),
            builder,
        ),
        (
            "impl<T: Display> Tidy for T { fn tidied(&self) -> String { raw(self) } }",
            builder,
        ),
    ] {
        assert!(!counts(added, value), "should not count: {added} {value}");
    }
}

#[test]
#[should_panic = "a Taint needs a sink"]
fn a_rule_without_a_sink_is_a_mistake() {
    look(&Taint::new().source(web_request_params()), "fn f() {}");
}

#[test]
fn names_of_a_package_can_start_with_crate() {
    let package = Package {
        name: "my_app".into(),
        ..Package::default()
    };
    let read = |code: &str| zeroday_rust::read(code.to_owned());
    let files = vec![
        (
            "src/lib.rs".to_owned(),
            read(
                "mod db; mod web; use db::Cmd; use web::Signed;
                fn f(Signed(p): Signed) { let c = Cmd::new(); c.run(&p.name); }
                fn g(Signed(p): Signed) { Cmd::new().quiet().run(&p.name); }
                fn h(Signed(p): Signed, c: Cmd) { c.run(&p.name); }
                fn i(Signed(p): Signed, c: other::Cmd) { c.run(&p.name); }",
            ),
        ),
        (
            "src/db.rs".to_owned(),
            read("pub struct Cmd; impl Cmd { pub fn new() -> Self { Cmd } }"),
        ),
        ("src/web.rs".to_owned(), read("pub struct Signed(P);")),
    ];
    let project = Project::new(files, vec![package], zeroday_libraries::known());
    let source = input_of_type("crate::web::Signed");
    for (sink, expected) in [
        (method("run").after("crate::db::Cmd::new"), 3),
        // We cannot tell what `quiet` gives back.
        (call("crate::db::Cmd::run"), 2),
    ] {
        let taint = Taint::new().source(source.clone()).sink(sink.arg(0));
        let outcome = find_routes(&project, &taint, Options::default());
        assert_eq!(outcome.routes.len(), expected, "{taint:?}");
        assert_eq!(outcome.unused, [], "{taint:?}");
    }
}

#[test]
fn an_argument_can_be_the_receiver() {
    let sink = |argument| Taint::new().source(web_request_params()).sink(argument);
    let count = |taint: &Taint| count(taint, "p.name.run(1); x.run(&p.name);");
    assert_eq!(count(&sink(method("run").receiver())), 1);
    assert_eq!(count(&sink(method("run").arg(0))), 1);
    assert_eq!(count(&sink(method("run").into())), 1);
}

#[test]
fn a_check_can_be_about_one_argument() {
    let body = "if can_read(&p.id, &p.name) { sqlx::query(&p.id); sqlx::query(&p.name); }";
    let taint = |check| {
        let sql = Taint::new().source(web_request_params());
        sql.sink(call("sqlx::query").arg(0)).trusted_check(check)
    };
    assert_eq!(count(&taint(call("can_read").into()), body), 0);
    assert_eq!(count(&taint(call("can_read").arg(1)), body), 1);
}

#[test]
fn a_method_of_an_unknown_type_is_a_guess() {
    let guesses = |body: &str| {
        let code = format!("use std::collections::HashMap; fn f(Query(p): Query<P>, {body} }}");
        let (_, outcome) = look(&sql(), &code);
        let routes = outcome.routes.iter();
        let guesses = routes.map(|way| way.stops.iter().any(|stop| stop.guess.is_some()));
        guesses.collect::<Vec<bool>>()
    };
    for method in ["get", "get_key_value", "remove", "remove_entry"] {
        let known = "map: HashMap<String, String>) { sqlx::query(map";
        assert_eq!(guesses(&format!("{known}.{method}(&p.name));")), []);
    }
    let other = |method: &str| format!("repo: Arc<Repo>) {{ sqlx::query(repo.{method}(&p.name));");
    assert_eq!(guesses(&other("title_of")), [true]);
    assert_eq!(guesses(&other("get")), []);
    let no_type = "x: X) { let y = x.y(); sqlx::query(y.get(&p.name));";
    assert_eq!(guesses(no_type), []);
}

#[test]
fn a_function_with_too_many_sinks_is_listed() {
    let sinks = "sqlx::query(x);".repeat(1_050);
    let code = format!("fn f(Query(p): Query<P>) {{ g(&p.name); }} fn g(x: &str) {{ {sinks} }}");
    let (_, outcome) = look(&sql(), &code);
    assert_eq!((outcome.routes.len(), outcome.skipped.len()), (1_000, 1));
}

#[test]
fn each_caller_of_a_sink_is_reported() {
    let code = "fn a(Query(p): Query<P>) { save(&p.x); save(&p.y); }
        fn b(Query(p): Query<P>) { save(&p.x); }
        fn save(q: &str) { sqlx::query(q); }";
    assert_eq!(lines(&sql(), code).len(), 3);
}
