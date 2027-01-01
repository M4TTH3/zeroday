//! Checks what a rule with `through_errors` follows.

mod support;

use support::{all_are_found, full, look, none_are_found, sql, work_time};
use zeroday_flow::{Taint, call, value_of, web_request_params};

/// What each piece of code has before it.
const OWN: &str = "
    use axum::extract::Query;
    pub struct Fault { text: String, code: u8 }
    pub enum AppError { Database(String), Other(Fault), Gone }
    fn check(name: String) -> Result<u8, String> { Err(name) }
    fn find(name: String) -> Result<String, Fault> { Err(Fault { text: name, code: 1 }) }
    fn load(name: String) -> Result<String, Fault> { Ok(name) }
    fn maybe(name: String) -> Result<Option<u8>, String> { Err(name) }
    fn nested(name: String) -> Result<Option<Result<u8, String>>, u8> { Ok(Some(Err(name))) }
    fn see<T>(x: T) { sqlx::query(x); }";

/// How many routes there are to `sqlx::query`, without and with the option.
fn count(code: &str) -> [usize; 2] {
    let code = format!("{OWN}\n{}", full(code));
    let found = |taint: &Taint| look(taint, &code).routes.len();
    [found(&sql()), found(&sql().through_errors())]
}

#[track_caller]
fn each_has(expected: [usize; 2], codes: &[&str]) {
    let wrong = codes.iter().filter(|code| count(code) != expected);
    let wrong: Vec<String> = wrong
        .map(|code| format!("{:?} {code}", count(code)))
        .collect();
    assert!(
        wrong.is_empty(),
        "should have {expected:?}:\n{}",
        wrong.join("\n")
    );
}

/// Only the option finds these.
#[track_caller]
fn found(codes: &[&str]) {
    each_has([0, 1], codes);
}

#[track_caller]
fn not_found(codes: &[&str]) {
    each_has([0, 0], codes);
}

#[test]
fn an_error_goes_on_to_who_looks_at_it() {
    found(&[
        "f { match check(p.name) { Ok(_) => {} Err(e) => see(e) } }",
        "f { if let Err(e) = check(p.name) { see(e) } }",
        "f { if let Err(ref e) = check(p.name) { see(e) } }",
        "f { let Err(e) = check(p.name) else { return }; see(e) }",
        "f { let r = check(p.name); if let Err(e) = &r { see(e) } }",
        "f { let r = check(p.name); match r { Ok(x) => see(x), Err(e) => see(e) } }",
        "f { see(check(p.name)) }",
        "f { check(p.name).map_err(|e| see(e)); }",
        "f { check(p.name).map_err(see); }",
        "f { check(p.name).inspect_err(|e| see(e)); }",
        "f { check(p.name).or_else(|e| see(e)); }",
        "f { check(p.name).unwrap_or_else(|e| { see(e); 1 }); }",
        "f { check(p.name).map_or_else(|e| see(e), |_| ()); }",
        "f { see(check(p.name).unwrap_err()) }",
        "f { see(check(p.name).expect_err(\"no\")) }",
        "f { if let Some(e) = check(p.name).err() { see(e) } }",
        "async fn f(Query(p): Query<P>) { if let Err(e) = later(p.name).await { see(e) } }
         async fn later(name: String) -> Result<u8, String> { Err(name) }",
        "f { let x = std::result::Result::<u8, String>::Err(p.name); see(x.unwrap_err()) }",
        "f { let x: Result<u8, _> = Err(p.name); if let Err(e) = x { see(e) } }",
        "f { if let Ok(Some(Err(e))) = nested(p.name) { see(e) } }",
    ]);
}

#[test]
fn the_data_and_the_error_are_apart() {
    not_found(&[
        "f { match check(p.name) { Ok(x) => see(x), Err(_) => {} } }",
        "f { let Ok(x) = check(p.name) else { return }; see(x) }",
        "f { see(check(p.name).unwrap()) }",
        "f { see(check(p.name).unwrap_or_default()) }",
        "f { see(check(p.name).unwrap_or(1)) }",
        "f { see(check(p.name).unwrap_or_else(|_| 1)) }",
        "f { see(check(p.name).ok()) }",
        "f { check(p.name).map(|x| see(x)); }",
        "f { check(p.name).and_then(|x| see(x)); }",
        "f { check(p.name).map_or_else(|_| (), |x| see(x)); }",
        "f { Some(1).map_or(p.name, |x| see(x)); }",
        "fn f(Query(p): Query<P>) -> Result<(), String> { let x = check(p.name)?; see(x); Ok(()) }",
        "f { if let Err(e) = load(p.name) { see(e) } }",
        "f { load(p.name).map_err(|e| see(e)); }",
        "f { see(load(p.name).unwrap_err()) }",
        // An `Option` in the `Ok` has no error of its own.
        "f { if let Ok(x) = maybe(p.name) { see(x) } }",
        "f { if let Ok(Some(x)) = maybe(p.name) { see(x) } }",
        "f { see(maybe(p.name).unwrap()) }",
        "fn f(Query(p): Query<P>) -> Result<(), String> { see(maybe(p.name)?); Ok(()) }",
        // Nobody uses the old error.
        "f { if let Err(e) = check(p.name).map_err(|_| 1) { see(e) } }",
        "f { if let Err(e) = check(p.name).or_else(|_| Err(1)) { see(e) } }",
        // One part of the error, and one of the data.
        "f { if let Err(e) = find(p.name) { see(e.code) } }",
        "f { for x in all(p.name).into_iter().flatten() { see(x) } }
         fn all(name: String) -> Vec<Result<u8, String>> { vec![Err(name)] }",
        "f { for x in all(p.name).into_iter().filter_map(Result::ok) { see(x) } }
         fn all(name: String) -> Vec<Result<u8, String>> { vec![Err(name)] }",
        // Your own type with the same names.
        "f { let Reply::Ok(x) = reply(p.name) else { return }; see(x) }
         enum Reply { Ok(u8), Err(String) } fn reply(name: String) -> Reply { Reply::Err(name) }",
    ]);
    each_has(
        [1, 1],
        &[
            "f { match load(p.name) { Ok(x) => see(x), Err(e) => see(e) } }",
            "f { see(load(p.name).unwrap()) }",
            "f { see(load(p.name).map_err(|_| 1).unwrap()) }",
            "f { see(load(p.name).or_else(|_| other()).unwrap()) }",
            "f { see(load(p.name).unwrap_or_else(|_| String::new())) }",
            "f { see(load(p.name).map(|x| x.len2()).unwrap()) }",
            "f { load(p.name).map_or_else(|_| (), |x| see(x)); }",
            "f { load(p.name).map_or((), |x| see(x)); }",
            "f { see(Some(1).map_or(p.name, |x| other(x))) }",
            "f { Own.map_or(p.name, |x| see(x)); } struct Own; impl Own { fn map_or(self, a: S, f: impl Fn(S)) { f(a) } }",
            "fn f(Query(p): Query<P>) -> Result<(), Fault> { see(load(p.name)?); Ok(()) }",
            "f { if let Ok(Some(x)) = maybe_text(p.name) { see(x) } }
             fn maybe_text(name: String) -> Result<Option<String>, String> { Ok(Some(name)) }",
            // Nobody can read this one, so its error can have anything.
            "f { if let Err(e) = lib::check(p.name) { see(e) } }",
            "f { lib::check(p.name).map_err(|e| see(e)); }",
        ],
    );
}

#[test]
fn an_error_keeps_its_parts() {
    found(&[
        "f { if let Err(e) = find(p.name) { see(e.text) } }",
        "f { if let Err(Fault { text, .. }) = find(p.name) { see(text) } }",
        "f { find(p.name).map_err(|e| see(e.text)); }",
        "f { if let Err(AppError::Database(x)) = store(p.name) { see(x) } }
         fn store(name: String) -> Result<u8, AppError> { Err(AppError::Database(name)) }",
        "f { if let Err(AppError::Other(x)) = store(p.name) { see(x.text) } }
         fn store(name: String) -> Result<u8, AppError> { Err(AppError::Other(find(name).unwrap_err())) }",
    ]);
    not_found(&[
        "f { if let Err(AppError::Other(x)) = store(p.name) { see(x) } }
         fn store(name: String) -> Result<u8, AppError> { Err(AppError::Database(name)) }",
    ]);
}

#[test]
fn an_error_goes_up_with_a_question_mark() {
    let up = |codes: &[&str], expected: usize| {
        for code in codes {
            let code = format!("f {{ if let Err(e) = up(p.name) {{ see(e) }} }} {code}");
            assert_eq!(count(&code), [0, expected], "{code}");
        }
    };
    let all = [
        "fn up(name: String) -> Result<(), String> { check(name)?; Ok(()) }",
        "fn up(name: String) -> Result<u8, String> { let x = check(name)?; Ok(x) }",
        "fn up(name: String) -> Result<u8, String> { check(name) }",
        "fn up(name: String) -> Result<u8, String> { return check(name); }",
        "fn up(name: String) -> Result<u8, String> { match check(name) { Ok(x) => Ok(x), Err(e) => return Err(e) } }",
        "fn up(name: String) -> Result<u8, String> { for _ in 0..3 { check(name)?; } Ok(1) }",
        "fn up(name: String) -> Result<u8, String> { let run = || { check(name)?; Ok(1) }; run() }",
        "fn up(name: String) -> Result<u8, AppError> { check(name).map_err(AppError::Database)?; Ok(1) }",
        "fn up(name: String) -> Result<u8, AppError> { check(name).map_err(|e| AppError::Database(e))?; Ok(1) }",
        "fn up(name: String) -> Result<u8, String> { check(name).map(|x| x + 1) }",
        "fn up(name: String) -> Result<u8, String> { check(name).and_then(|x| Ok(x + 1)) }",
        "fn up(name: String) -> Result<u8, String> { None.ok_or(name)?; Ok(1) }",
        "fn up(name: String) -> Result<u8, String> { None.ok_or_else(|| name)?; Ok(1) }",
        "fn up(name: String) -> anyhow::Result<u8> { lib::go().context(name)?; Ok(1) }",
        "fn up(name: String) -> anyhow::Result<u8> { lib::go().with_context(|| format!(\"no {name}\"))?; Ok(1) }",
        "fn up(name: String) -> anyhow::Result<u8> { check(name).context(\"no\")?; Ok(1) }",
        "fn up(name: String) -> anyhow::Result<u8> { anyhow::bail!(\"no {name}\") }",
        "fn up(name: String) -> anyhow::Result<u8> { Err(anyhow::anyhow!(\"no {name}\")) }",
        "fn up(name: String) -> anyhow::Result<u8> { anyhow::ensure!(name.len() > 1, \"no {name}\"); Ok(1) }",
        "fn up(name: String) -> Result<u8, String> { Err(1).map_err(|_| name)?; Ok(1) }",
    ];
    up(&all, 1);
    let none = [
        "fn up(name: String) -> Result<u8, String> { load(name)?; Ok(1) }",
        "fn up(name: String) -> Result<String, String> { Ok(load(name)?) }",
        "fn up(name: String) -> Result<u8, Error> { lib::check(name)?; Ok(1) }",
        "fn up(name: String) -> Result<u8, Error> { check(name).map_err(|_| Error)?; Ok(1) }",
        "fn up(name: String) -> Result<u8, Error> { Some(name).ok_or(Error)?; Ok(1) }",
        "fn up(name: String) -> Result<u8, Error> { let _ = check(name); Ok(1) }",
        "fn up(name: String) -> Result<u8, Error> { let run = || { check(name)?; Ok(1) }; run().ok(); Ok(1) }",
        "fn up(name: String) -> anyhow::Result<u8> { anyhow::bail!(\"no\") }",
    ];
    up(&none, 0);
}

/// The one of the project can say as little as it wants.
#[test]
fn an_own_from_makes_the_new_error() {
    let own = |from: &str| {
        let code = format!(
            "f {{ if let Err(e) = up(p.name) {{ see(e) }} }}
             fn up(name: String) -> Result<u8, AppError> {{ check(name)?; Ok(1) }}
             {from}"
        );
        count(&code)
    };
    let keeps =
        "impl From<String> for AppError { fn from(x: String) -> Self { AppError::Database(x) } }";
    assert_eq!(own(keeps), [0, 1]);
    let hides = "impl From<String> for AppError { fn from(x: String) -> Self { AppError::Gone } }";
    assert_eq!(own(hides), [0, 0]);
    let of_another = "impl From<u8> for AppError { fn from(x: u8) -> Self { AppError::Gone } }";
    assert_eq!(own(of_another), [0, 1]);
    // It can do harm by itself.
    let runs = "impl From<String> for AppError { fn from(x: String) -> Self { sqlx::query(x); AppError::Gone } }";
    assert_eq!(own(runs), [0, 1]);
    // `?` needs none for the same type.
    assert_eq!(own(""), [0, 1]);
}

#[test]
fn a_result_in_other_code() {
    found(&[
        "async fn f(Query(p): Query<P>) -> Result<(), String> { go(p.name).await.map_err(|e| see(e)) }
         async fn go(name: String) -> Result<(), String> { tokio::time::timeout(TIME, later(name)).await.unwrap()?; Ok(()) }
         async fn later(name: String) -> Result<u8, String> { Err(name) }",
        "async fn f(Query(p): Query<P>) -> Result<(), String> { go(p.name).await.map_err(|e| see(e)) }
         async fn go(name: String) -> Result<(), String> { tokio::spawn(later(name)).await??; Ok(()) }
         async fn later(name: String) -> Result<u8, String> { Err(name) }",
        "async fn f(Query(p): Query<P>) -> Result<(), String> { go(p.name).await.map_err(|e| see(e)) }
         async fn go(name: String) -> Result<(), String> { let (a, b) = tokio::try_join!(later(name), other())?; Ok(()) }
         async fn later(name: String) -> Result<u8, String> { Err(name) }",
        "f { let all: Result<Vec<u8>, String> = p.names.into_iter().map(|x| check(x)).collect(); if let Err(e) = all { see(e) } }",
        "f { for r in all(p.name) { if let Err(e) = r { see(e) } } }
         fn all(name: String) -> Vec<Result<u8, String>> { vec![Err(name)] }",
        "f { let text = format!(\"{:?}\", check(p.name)); see(Some(text).unwrap()) }",
        "f { let job = Job { last: check(p.name) }; if let Err(e) = job.last { see(e) } }
         struct Job { last: Result<u8, String> }",
        "f { show(check(p.name)) } fn show(r: Result<u8, String>) { if let Err(e) = r { see(e) } }",
        "f { let mut last = Ok(1); last = check(p.name); if let Err(e) = last { see(e) } }",
    ]);
    not_found(&[
        "async fn f(Query(p): Query<P>) -> Result<(), String> { let (a, b) = tokio::try_join!(later(p.name), other())?; see(a); Ok(()) }
         async fn later(name: String) -> Result<u8, String> { Err(name) }",
        "f { let all: Result<Vec<u8>, String> = p.names.into_iter().map(|x| check(x)).collect(); see(all.unwrap()) }",
        "f { show(check(p.name)) } fn show(r: Result<u8, String>) { if let Ok(x) = r { see(x) } }",
        "f { show(load(p.name)) } fn show(r: Result<String, Fault>) { if let Err(e) = r { see(e) } }",
    ]);
}

/// A `?` gives a `None` to the caller, and there is nothing in that.
#[test]
fn a_none_that_goes_up() {
    let up = |body: &str| {
        format!(
            "f {{ if let Some(Err(e)) = up(p.name) {{ see(e) }} }}
             fn up(name: String) -> Option<Result<u8, String>> {{ {body} }}"
        )
    };
    not_found(&[&up("let r = Some(check(name))?; None")]);
    found(&[&up("let r = Some(check(name))?; Some(r)")]);
}

/// A check of the project still counts if somebody changes its error.
#[test]
fn a_check_with_another_error() {
    for check in ["crate::is_fine", "lib::is_fine"] {
        let end = check.replace("crate::", "");
        for after in [
            "?",
            ".map_err(|e| Fault::from(e))?",
            ".map_err(Fault::from)?",
            ".inspect_err(|e| log(e))?",
        ] {
            let code = format!(
                "{OWN} fn is_fine(x: &str) -> Result<(), u8> {{ todo!() }}
                 fn f(Query(p): Query<P>) -> Result<(), Fault> {{ let name = p.name; {end}(&name){after}; see(name); Ok(()) }}"
            );
            let taint = sql().through_errors();
            assert_eq!(look(&taint, &code).routes.len(), 1, "{code}");
            let check: &'static str = check.to_owned().leak();
            let taint = taint.trusted_check(call(check));
            assert_eq!(look(&taint, &code).routes.len(), 0, "{code}");
        }
    }
}

/// With `value_of`, a function gives all errors that leave it.
#[test]
fn all_that_a_function_gives() {
    let count = |body: &str, with_errors: bool| {
        let code = format!(
            "{OWN} impl From<Fault> for AppError {{ fn from(x: Fault) -> Self {{ AppError::Gone }} }}
             async fn shown(Query(p): Query<P>) -> Result<String, AppError> {{ {body} }}"
        );
        let project = support::project(&code);
        let shown = project.named("crate::shown");
        assert_eq!(shown.len(), 1);
        let taint = Taint::new()
            .source(web_request_params())
            .sink(value_of(shown));
        let taint = if with_errors {
            taint.through_errors()
        } else {
            taint
        };
        let options = zeroday_flow::Options::default();
        zeroday_flow::find_routes(&project, &taint, options)
            .routes
            .len()
    };
    for (body, expected) in [
        ("Ok(p.name)", [1, 1]),
        ("Err(p.name)", [0, 1]),
        ("check(p.name)?; Ok(x)", [0, 1]),
        ("if a { check(p.name)?; } Err(p.name)", [0, 2]),
        (
            "check(p.name).map_err(|e| AppError::Database(e))?; Ok(x)",
            [0, 1],
        ),
        ("anyhow::bail!(p.name)", [0, 1]),
        ("anyhow::ensure!(a, \"no {}\", p.name); Ok(x)", [0, 1]),
        ("lib::run(p.name)?; Ok(x)", [0, 0]),
        // The own `From` hides it.
        ("find(p.name)?; Ok(x)", [0, 0]),
        // This one only leaves the closure.
        (
            "let run = || { check(p.name)?; Ok(1) }; run().ok(); Ok(x)",
            [0, 0],
        ),
    ] {
        assert_eq!([count(body, false), count(body, true)], expected, "{body}");
    }
}

/// A rule can still ask for what goes into the `Err` itself.
#[test]
fn what_goes_into_an_err() {
    let code = format!(
        "{OWN} {}",
        full("f { let x: Result<u8, String> = Err(p.name); }")
    );
    let taint = Taint::new().source(web_request_params());
    let taint = taint.sink(call("Err").arg(0)).through_errors();
    assert_eq!(look(&taint, &code).routes.len(), 1);
}

/// What `lib::run(&mut tx)` gives can have something of `tx` in it. A method of the `Result` still
/// writes nothing into there.
#[test]
fn a_new_error_does_not_get_into_what_a_call_borrows() {
    let is_clean = [
        "f { let mut tx = lib::begin(); lib::run(&mut tx).map_err(|e| p.name)?; see(tx); }",
        "f { let mut tx = lib::begin(); lib::run(&mut tx).map(|x| p.name); see(tx); }",
        "f { let mut tx = lib::begin(); lib::run(&mut tx).unwrap_or(p.name); see(tx); }",
        "f { let mut tx = lib::begin(); lib::run(&mut tx).context(p.name)?; see(tx); }",
        "fn f(mut file: std::fs::File, Query(p): Query<P>) {
            let mut all = Vec::new(); file.read_to_end(&mut all).map_err(|e| p.name.clone())?; see(all); }",
        "async fn f(mut dir: tokio::fs::ReadDir, Query(p): Query<P>) {
            while let Some(x) = dir.next_entry().await.map_err(|e| p.name.clone())? { see(x); } }",
    ];
    not_found(&is_clean);
    each_has(
        [1, 1],
        &[
            // The closure itself does it.
            "f { let mut all = x(); all.first_mut().map(|x: &mut String| x.push_str(&p.name)); see(all); }",
            "f { let mut all = x(); all.iter_mut().map(|x| x.push_str(&p.name)).count(); see(all); }",
            "f { let mut tx = lib::begin(); lib::run(&mut tx).map(|x| tx.push(p.name)); see(tx); }",
            // Here the call does.
            "f { let mut tx = lib::begin(); lib::run(&mut tx, p.name).map_err(|e| x())?; see(tx); }",
            "f { let mut tx = lib::begin(); let x = lib::run(&mut tx).map(|x| p.name); see(x); }",
        ],
    );
}

/// Only the `map` of a `Result` or an `Option` leaves its value as it is.
#[test]
fn a_method_of_another_type_can_be_called_map() {
    all_are_found(&[
        "f { let mut keys = lib::Trie::new(); keys.map(p.name, 1); sqlx::query(&keys.first()); }",
        "f { let mut page = lib::load(); page.map(|x| x.push(p.name)); sqlx::query(&page.html()); }",
        "f { lib::shared().map(1, p.name).all.sort(); let mut a = x(); a.all.map(p.name); \
         sqlx::query(&a.all); }",
        "#[derive(derive_builder::Builder)] struct Job { map: String } \
         f { let mut b = JobBuilder::default(); b.map(p.name); let job = b.build().unwrap(); \
         sqlx::query(&job.map); }",
        "struct Regs { all: Vec<String> } \
         impl Regs { fn map(&mut self, at: usize, to: String) { self.all.insert(at, to); } } \
         f { let r = lib::shared(Regs { all: x() }); r.lock().await.map(1, p.name); \
         sqlx::query(&r.lock().await.all[0]); }",
        "async fn page(Json(p): Json<P>, mut all: lib::Option) { all.map(p.name); sqlx::query(&all.first()); }",
        // A macro writes the `map` of this one.
        "#[derive(lib::Fill)] struct Result { all: String } \
         f { let mut r = Result { all: x() }; r.map(p.name); sqlx::query(&r.all); }",
        "f { let mut o = Some(x()); o.as_mut().map(|x| x.push_str(&p.name)); sqlx::query(&o.unwrap()); }",
    ]);
    none_are_found(&[
        "f { let mut tx = lib::begin(); lib::run(&mut tx).map_err(|e| p.name)?; sqlx::query(tx); }",
        "f { let mut tx = lib::begin(); lib::run(&mut tx).await.unwrap_or(p.name); sqlx::query(tx); }",
        // What the new `Result` has in it does not get into the old one, and from there into `to`.
        "fn load(to: &To, mut done: impl FnMut(Result<&To, E>)) { done(lib::get(to)); }
         f { let to: To = x(); load(&to, |got| { let all = got.and_then(|d| p.name); }); sqlx::query(&to.dir); }",
        "f { let mut tx = lib::begin(); let got: Option<&mut Tx> = lib::run(&mut tx); \
         let new = got.map(|x| p.name); sqlx::query(tx); }",
    ]);
}

/// Twice as much code must not take more than about twice as long.
#[test]
fn a_function_with_many_errors() {
    let time = |count: usize| {
        let calls =
            "let x = check(name.clone()).map_err(|e| Fault { text: e, code: 1 })?;".repeat(count);
        let code = format!(
            "{OWN} fn up(name: String) -> Result<(), Fault> {{ {calls} Ok(()) }} {}",
            full("f { if let Err(e) = up(p.name) { see(e) } }")
        );
        let taint = sql().through_errors();
        work_time(|| assert_eq!(look(&taint, &code).routes.len(), 1))
    };
    let (few, many) = (time(500), time(2_000));
    assert!(many < few * 12, "{few:?} {many:?}");
}

#[test]
fn other_ways_to_write_an_error() {
    let up = |code: &str| {
        count(&format!(
            "f {{ if let Err(e) = up(p.name) {{ see(e) }} }} {code}"
        ))
    };
    for code in [
        "fn up(name: String) -> Result<u8, AppError> { Err(name)? }",
        "fn up(name: String) -> Result<u8, AppError> { Err(name.into()) }",
        "fn up(name: String) -> Result<u8, Box<dyn Error>> { return Err(name.into()); }",
        "fn up(name: String) -> Result<u8, Box<dyn Error>> { Err(Box::new(Fault { text: name, code: 1 })) }",
        "fn up(name: String) -> Result<u8, AppError> { check(name).map_err(Into::into) }",
        "fn up(name: String) -> Result<u8, AppError> { check(name).map_err(AppError::from) }",
        "fn up<E: From<String>>(name: String) -> Result<u8, E> { check(name)?; Ok(1) }",
        "fn up(name: String) -> Result<u8, String> { let r = check(name); if r.is_err() { return r; } Ok(1) }",
        "fn up(name: String) -> Result<u8, String> { let r = check(name); r?; Ok(1) }",
        "fn up(name: String) -> Result<u8, AppError> { Err(AppError::Other(Fault { text: format!(\"no {name}\"), code: 1 })) }",
        "type Res<T> = Result<T, String>; fn up(name: String) -> Res<u8> { check(name)?; Ok(1) }",
        "#[cfg(unix)] fn up(name: String) -> Result<u8, String> { Ok(1) }
         #[cfg(windows)] fn up(name: String) -> Result<u8, String> { Err(name) }",
        "fn up(name: String) -> Result<u8, String> { Store.save(name) }
         struct Store; trait Save { fn save(&self, x: String) -> Result<u8, String>; }
         impl Save for Store { fn save(&self, x: String) -> Result<u8, String> { check(x)?; Ok(1) } }",
        "fn up(name: String) -> Result<u8, String> { each(name, 3) }
         fn each(name: String, n: u8) -> Result<u8, String> { if n == 0 { return Err(name) } each(name, n - 1)?; Ok(1) }",
    ] {
        assert_eq!(up(code), [0, 1], "{code}");
    }
    // `Err` is a function too.
    for code in [
        "fn up(name: String) -> Result<u8, String> { Some(name).map_or(Ok(1), Err) }",
        "fn up(name: String) -> Result<u8, String> { Some(name).map_or_else(|| Ok(1), Result::Err) }",
        "fn up(name: String) -> Result<u8, String> { check(name).map_or_else(Err, Ok) }",
        "fn up(name: String) -> Result<u8, String> { check(name).or_else(Err) }",
        "fn up(name: String) -> Result<u8, String> { load(name).map(Err::<u8, String>)? }",
        "fn up(name: String) -> Result<u8, String> { load(name).and_then(Err) }",
        "fn up(name: String) -> Result<u8, String> { Some(name).map(Err::<u8, String>).transpose()?; Ok(1) }",
        "fn up(name: String) -> Result<u8, String> { match Some(name).map(Err::<u8, String>) { Some(r) => r, None => Ok(1) } }",
        "fn up(name: String) -> Result<Vec<u8>, String> { vec![name].into_iter().map(Err::<u8, String>).collect() }",
    ] {
        assert_eq!(up(code), [0, 1], "{code}");
    }
    for code in [
        "fn up(name: String) -> Result<u8, String> { Some(name).map_or(Ok(1), |_| Err(1)) }",
        "fn up(name: String) -> Result<u8, String> { Some(1).map_or(Ok(name), Err) }",
        "fn up(name: String) -> Result<u8, String> { load(name).map_or_else(Err, |_| Ok(1)) }",
        "fn up(name: String) -> Result<u8, String> { load(name).or_else(Err) }",
    ] {
        assert_eq!(up(code), [0, 0], "{code}");
    }
    // An `Option` has no error, and neither has your own type with an `Err`.
    for code in [
        "fn up(name: String) -> Option<String> { let x = Some(name)?; None }",
        "fn up(name: String) -> Result<u8, String> { let part = name.split_once(1)?; Ok(1) }",
        "fn up(name: String) -> Result<u8, String> { name.parse::<u8>()?; Ok(1) }",
        "fn up(name: String) -> Result<u8, String> { let x: Result<u8, String> = Err(name); Ok(x.unwrap_or(1)) }",
    ] {
        assert_eq!(up(code), [0, 0], "{code}");
    }
}

/// In `one.map_err(|_| text())?`, the old error is gone, also if nobody knows the type of `one`.
#[test]
fn a_new_error_of_an_unknown_type_replaces_the_old_one() {
    let with = |code: &str| {
        format!(
            "async fn later(name: String) -> Result<u8, String> {{ Err(name) }}
             async fn f(Query(p): Query<P>) {{ if let Err(e) = go(p.name).await {{ see(e) }} }}
             async fn go(name: String) -> Result<u8, String> {{ let (one, two) = tokio::join!(later(name), other()); {code} }}"
        )
    };
    let codes = [
        "Ok(one.map_err(|_| text())?)",
        "let x = one.map_err(|_| text())?; Ok(x)",
        "Ok(one.map(|x| x + 1).map_err(|_| text())?)",
        "Ok(one.inspect(|x| log(x)).map_err(|_| text())?)",
        "Ok(one.ok().ok_or(text())?)",
        "Ok(one.unwrap_or(1))",
    ]
    .map(with);
    not_found(&codes.each_ref().map(String::as_str));
    let codes = [
        "Ok(one?)",
        "Ok(one.map(|x| x + 1)?)",
        "Ok(one.map_err(|e| wrap(e))?)",
        "Ok(one.inspect_err(|e| log(1))?)",
    ]
    .map(with);
    found(&codes.each_ref().map(String::as_str));
    // The first one is about the time, and the second one about the work.
    let twice = with("Ok(tokio::time::timeout(TIME, async { one }).await.map_err(|_| text())??)");
    found(&[&twice]);
}

/// The first `?` gets the error of the one that failed, and the data has nothing of it.
#[test]
fn errors_of_futures_that_stop_at_the_first_error() {
    let with = |code: &str| {
        format!(
            "use futures::{{future, stream}}; async fn later(name: String) -> Result<u8, String> {{ Err(name) }} async fn data(name: String) -> Result<String, String> {{ Ok(name) }}
             async fn f(Query(p): Query<P>) {{ match go(p).await {{ Ok(x) => GOOD, Err(e) => BAD }} }}
             async fn go(p: P) -> Result<String, String> {{ {code} }}"
        )
    };
    let ways = [
        "let (one, two) = tokio::try_join!(WORK, other())?; Ok(one)",
        "let (one, two) = futures::future::try_join(WORK, other()).await?; Ok(one)",
        "let (two, one, three) = future::try_join3(other(), WORK, other()).await?; Ok(one)",
        "let all = future::try_join_all(vec![WORK]).await?; Ok(all[0])",
        "let mut all = stream::iter(p.names).map(|id| WORK).buffered(2); while let Some(one) = all.next().await { return Ok(one?); } Ok(text())",
        "let mut all = stream::iter(p.names).map(|id| WORK).buffer_unordered(2); while let Some(one) = all.try_next().await? { return Ok(one); } Ok(text())",
    ];
    for (work, good, expected) in [
        ("later(p.name)", "see(x)", [0, 0]),
        ("later(p.name)", "{}", [0, 1]),
        ("data(p.name)", "see(x)", [1, 1]),
        ("data(p.name)", "{}", [0, 0]),
    ] {
        let bad = if good == "{}" { "see(e)" } else { "{}" };
        let codes = ways.map(|way| {
            let code = with(&way.replace("WORK", work));
            code.replace("GOOD", good).replace("BAD", bad)
        });
        let codes: Vec<&str> = codes.iter().map(String::as_str).collect();
        each_has(expected, &codes);
    }
}

/// What comes out of several futures at once still has each error in its own place.
#[test]
fn errors_of_futures_that_run_together() {
    const LATER: &str = "async fn later(name: String) -> Result<u8, String> { Err(name) }
        async fn data(name: String) -> Result<String, u8> { Ok(name) }
        async fn other() -> Result<u8, String> { Ok(1) }";
    let with = |codes: &[&str]| -> Vec<String> {
        let start = "async fn f(Query(p): Query<P>) -> Result<(), String>";
        let code = |code: &&str| {
            format!(
                "use futures::{{future, stream::{{self, FuturesUnordered}}}}; {LATER} {start} {{ {code} Ok(()) }}"
            )
        };
        codes.iter().map(code).collect()
    };
    // Each gives the results of `later(p.name)` and `data(p.name)`, by the name `one`.
    let ways = [
        "let one = WORK.await; END",
        "let (one, two) = tokio::join!(WORK, other()); END",
        "let (two, one) = tokio::join!(other(), WORK); END",
        "let (one, two) = futures::join!(WORK, other()); END",
        "let both = tokio::join!(WORK, other()); let one = both.0; END",
        "let (one, two) = futures::future::join(WORK, other()).await; END",
        "let (one, two, three) = future::join3(WORK, other(), other()).await; END",
        "let all = future::join_all(vec![WORK]).await; for one in all { END }",
        "let all = future::join_all(p.names.into_iter().map(|id| async move { (id, WORK.await) })).await; for (id, one) in all { END }",
        "let mut all = stream::iter(p.names.into_iter().map(|id| async move { (id, WORK.await) })).buffer_unordered(4); while let Some((id, one)) = all.next().await { END }",
        "let mut all = stream::iter(p.names).map(|id| async move { (id, WORK.await) }).buffered(4); while let Some((id, one)) = all.next().await { END }",
        "let mut all = futures::stream::iter(p.names).map(|id| WORK).buffer_unordered(4); while let Some(one) = all.next().await { END }",
        "let all: Vec<_> = stream::iter(p.names).map(|id| async move { (id, WORK.await) }).buffer_unordered(4).collect().await; for (id, one) in all { END }",
        "stream::iter(p.names).map(|id| async move { (id, WORK.await) }).buffered(4).for_each(|(id, one)| async move { END }).await;",
        "let mut all = FuturesUnordered::new(); all.push(async move { (1, WORK.await) }); while let Some((id, one)) = all.next().await { END }",
        "let mut all: FuturesUnordered<_> = p.names.into_iter().map(|id| async move { (id, WORK.await) }).collect(); while let Some((id, one)) = all.next().await { END }",
        "let mut all = FuturesUnordered::new(); all.push(WORK); while let Some(one) = all.next().await { END }",
        "let mut all = FuturesUnordered::from_iter(p.names.into_iter().map(|id| async move { (id, WORK.await) })); while let Some((id, one)) = all.next().await { END }",
        "let mut all = FuturesOrdered::new(); all.push_back(async move { (1, WORK.await) }); while let Some((id, one)) = all.next().await { END }",
        "let mut all = JoinSet::new(); all.spawn(async move { (1, WORK.await) }); while let Some(done) = all.join_next().await { let (id, one) = done.unwrap(); END }",
    ];
    let error_ends = [
        "if let Err(e) = one { see(e) }",
        "match one { Ok(_) => {} Err(e) => see(e) }",
        "one.map_err(|e| see(e));",
    ];
    let data_ends = [
        "if let Ok(x) = one { see(x) }",
        "match one { Ok(x) => see(x), Err(_) => {} }",
        "see(one.unwrap());",
        "see(one.map_err(|_| 404).unwrap());",
        "let x = one.map_err(|_| text())?; see(x);",
    ];
    let code = |work: &str, end: &str| -> Vec<String> {
        ways.map(|way| way.replace("WORK", work).replace("END", end))
            .to_vec()
    };
    let mut wrong = Vec::new();
    for (work, ends, expected) in [
        ("later(p.name)", &error_ends[..], [0, 1]),
        ("later(p.name)", &data_ends, [0, 0]),
        ("data(p.name)", &data_ends, [1, 1]),
    ] {
        for end in ends {
            let codes = code(work, end);
            let codes: Vec<&str> = codes.iter().map(String::as_str).collect();
            for (code, way) in with(&codes).iter().zip(&codes) {
                if count(code) != expected {
                    wrong.push(format!("{expected:?} {:?} {way}", count(code)));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // The other one has nothing of it.
    let others = [
        "let (one, two) = tokio::join!(data(p.name), other()); see(two);",
        "let (one, two) = future::join(data(p.name), other()).await; see(two);",
        "let (one, two, three) = future::join3(data(p.name), other(), other()).await; see(three);",
        "let both = future::join(data(p.name), other()).await; see(both.1);",
        "let (one, two) = future::try_join(data(p.name), other()).await.unwrap(); see(two);",
    ];
    let codes = with(&others);
    not_found(&codes.iter().map(String::as_str).collect::<Vec<_>>());
}

/// `Result::Err` is the same as `Err`.
#[test]
fn an_error_with_the_full_name() {
    for err in [
        "Err",
        "Result::Err",
        "std::result::Result::Err",
        "core::result::Result::Err",
        "Result::<u8, String>::Err",
    ] {
        for body in [
            "ERR(name)",
            "return ERR(name);",
            "ERR(name)?",
            "let r = ERR(name); r",
        ] {
            let body = body.replace("ERR", err);
            found(&[&format!(
                "f {{ if let Err(e) = up(p.name) {{ see(e) }} }}
                 fn up(name: String) -> Result<u8, String> {{ {body} }}"
            )]);
        }
    }
}
