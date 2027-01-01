//! What a library file of a user says about a call counts in every rule. So it may never hide
//! something that it does not speak about.

mod support;

use support::{handler, routes};
use zeroday_ast::{
    Concept, Library, READ_FILE, RUN_SQL, SEND_REQUEST, WRITE_FILE, adds, does, does_not, empties,
    passes_nothing_on, passes_on, safe_for, safe_in_url_query, sends_to,
};
use zeroday_flow::{Taint, any_of, call, calls_that, method, web_request_params};

const SPEND_MONEY: Concept = Concept::new("spend-money");

fn taint() -> Taint {
    Taint::new().source(web_request_params())
}

fn sql() -> Taint {
    taint().sink(call("sqlx::query").arg(0))
}

fn urls() -> Taint {
    taint().sink(call("reqwest::get").arg(0))
}

fn billing() -> Library {
    Library::rust("billing")
}

/// Each case has code for a handler, a library file, and what is found without and with it.
#[track_caller]
fn check(taint: &Taint, before: &str, cases: Vec<(&str, Library, (usize, usize))>) {
    for (body, library, expected) in cases {
        let code = format!("{before} {}", handler(body));
        assert_eq!(
            routes(taint, &code, library.clone()),
            expected,
            "{body} {library:?}"
        );
    }
}

/// The number of rows has nothing of the text in it, but the function still runs it.
#[test]
fn the_body_of_a_function_still_counts() {
    let code = "
        fn insert(text: &str) -> usize { sqlx::query(&format!(\"insert '{text}'\")); 1 }
        fn deeper(text: &str) -> usize { insert(text) }
        async fn wait(text: &str) -> Result<usize> { sqlx::query(text); Ok(1) }
        struct Db;
        impl Db { fn save(&self, text: &str) -> usize { insert(text) } }";
    for effect in [
        passes_nothing_on(),
        passes_on(0),
        passes_on(1),
        safe_for(RUN_SQL),
        adds(1).to(0),
        does(SPEND_MONEY, 0),
    ] {
        let library = billing()
            .call("crate::insert", effect.clone())
            .call("crate::deeper", effect.clone())
            .call("crate::wait", effect.clone())
            .method("crate::Db::save", effect);
        for body in [
            "insert(&name);",
            "deeper(&name);",
            "wait(&name).await?;",
            "Db.save(&name);",
            "Db::save(&Db, &name);",
            "let all = names(&name).map(|one| insert(one));",
            "let all = name.map(insert);",
            "let all = Some(name).map(deeper);",
        ] {
            check(&sql(), code, vec![(body, library.clone(), (1, 1))]);
        }
    }
    let code = "fn insert(text: &str) -> String { other::run(text); text.to_owned() }";
    let of = |effect| billing().call("crate::insert", effect);
    check(
        &sql(),
        code,
        vec![
            (
                "sqlx::query(&insert(&name));",
                of(passes_nothing_on()),
                (1, 0),
            ),
            ("sqlx::query(&insert(&name));", of(passes_on(0)), (1, 1)),
            ("sqlx::query(&insert(&name));", of(passes_on(1)), (1, 0)),
            (
                "sqlx::query(&insert(&name));",
                of(does(SPEND_MONEY, 0)),
                (1, 1),
            ),
            (
                "sqlx::query(&name.map(insert));",
                of(passes_nothing_on()),
                (1, 0),
            ),
            ("sqlx::query(&name.map(insert));", of(passes_on(0)), (1, 1)),
        ],
    );
}

/// A function that gives back a source of a rule still does, unless that is safe.
#[test]
fn what_a_function_gets_by_itself_still_comes_out() {
    let code =
        "fn read(text: &str) -> String { let all: Query<String> = load(); save(all); all.0 }";
    let source = Taint::new()
        .source(call("other::load"))
        .sink(call("sqlx::query").arg(0));
    let code = code.replace("load()", "other::load(text)");
    let of = |effect| billing().call("crate::read", effect);
    check(
        &source,
        &code,
        vec![
            ("sqlx::query(&read(1));", of(passes_nothing_on()), (1, 1)),
            ("sqlx::query(&read(1));", of(safe_for(RUN_SQL)), (1, 0)),
            (
                "sqlx::query(&1.map(read));",
                of(passes_nothing_on()),
                (1, 1),
            ),
            ("sqlx::query(&1.map(read));", of(safe_for(RUN_SQL)), (1, 0)),
        ],
    );
}

/// What comes back is another thing than what a call writes into its arguments.
#[test]
fn other_arguments_can_still_change() {
    let code = "fn append(out: &mut String, text: &str) -> usize { out.push_str(text); 1 }";
    let render =
        "let mut sql = String::new(); billing::render(&name, &mut sql); sqlx::query(&sql);";
    let push = "let mut bill = billing::Bill::new(); bill.push(&name); sqlx::query(&bill);";
    let own = "let mut sql = String::new(); append(&mut sql, &name); sqlx::query(&sql);";
    let of = |effect: zeroday_ast::Effect| {
        billing()
            .call("billing::render", effect.clone())
            .method("billing::Bill::push", effect.clone())
            .call("crate::append", effect)
    };
    for effect in [
        passes_nothing_on(),
        passes_on(0),
        passes_on(5),
        safe_for(RUN_SQL),
    ] {
        check(
            &sql(),
            code,
            vec![
                (render, of(effect.clone()), (1, 1)),
                (push, of(effect.clone()), (1, 1)),
                (own, of(effect), (1, 1)),
            ],
        );
    }
    // But these say it.
    check(
        &sql(),
        code,
        vec![
            (render, of(passes_nothing_on().and(adds(1).to(0))), (1, 0)),
            (render, of(passes_nothing_on().and(adds(0).to(1))), (1, 1)),
            (push, of(adds(1).to(0)), (1, 1)),
            (push, of(adds(2).to(0)), (1, 0)),
            (own, of(adds(1).to(0)), (1, 1)),
            (own, of(adds(0).to(1)), (1, 0)),
            (own, of(empties(0)), (1, 1)),
        ],
    );
}

/// The `name` in `"{name}"` is a part of that text.
#[test]
fn names_in_a_text_belong_to_it() {
    let of = |effect| billing().call("billing::sql!", effect);
    let run = |body| (body, of(does(RUN_SQL, 0)), (0, 1));
    check(
        &sql(),
        "",
        vec![
            (
                "sqlx::query(&billing::sql!(\"select '{name}'\"));",
                of(passes_on(0)),
                (1, 1),
            ),
            (
                "sqlx::query(&billing::sql!(1, \"select '{name}'\"));",
                of(passes_on(0)),
                (1, 0),
            ),
            (
                "let mut list = List::new(); billing::sql!(list, \"{name}\"); sqlx::query(&list);",
                of(adds(1).to(0)),
                (0, 1),
            ),
            run("billing::sql!(\"select '{name}'\");"),
            run("billing::sql!(name);"),
        ],
    );
    check(
        &sql(),
        "",
        vec![
            (
                "billing::sql!(db, \"select '{name}'\");",
                of(does(RUN_SQL, 1)),
                (0, 1),
            ),
            (
                "billing::sql!(db, \"select '{name}'\");",
                of(does(RUN_SQL, 0)),
                (0, 0),
            ),
            ("billing::sql!(db, name);", of(does(RUN_SQL, 1)), (0, 1)),
        ],
    );
}

/// For us, a `query` that runs SQL gives rows, and these have nothing of the text.
#[test]
fn what_a_call_does_hides_nothing() {
    let code = "fn save(text: &str) { sqlx::query(text); }";
    for name in ["query", "query_as", "raw_sql", "prepare_cached", "execute"] {
        let library = || Library::rust("billing").method("billing::Client::other", passes_on(0));
        let full: &'static str = match name {
            "query" => "billing::query",
            "query_as" => "billing::query_as",
            "raw_sql" => "billing::raw_sql",
            "prepare_cached" => "billing::prepare_cached",
            _ => "billing::execute",
        };
        let result = format!("let rows = {full}(\"a\", &name); sqlx::query(&rows);");
        let passed = format!("{full}(\"a\", &name, save);");
        for effect in [
            does(RUN_SQL, 0),
            does(RUN_SQL, 0).and(passes_on(1)),
            does(RUN_SQL, 3),
        ] {
            let library = library().call(full, effect);
            check(&sql(), code, vec![(&result, library.clone(), (1, 1))]);
            check(&sql(), code, vec![(&passed, library, (1, 1))]);
        }
    }
    // A list is no file for a web client, but it can be one for a database.
    let library = billing().method("billing::Db::query", does(RUN_SQL, 1));
    check(
        &sql(),
        "",
        vec![(
            "let db = billing::Db::new(); db.query(&[&name]);",
            library,
            (0, 1),
        )],
    );
}

/// After a `use .. as ..`, a call can have two names.
#[test]
fn two_entries_for_one_call_only_hide_what_both_say() {
    let code = "mod a { pub fn quote(text: &str) -> String { text.to_owned() } } pub use a::quote as short;";
    let of = |one, other| {
        billing()
            .call("crate::a::quote", one)
            .call("crate::short", other)
    };
    let text = "sqlx::query(&short(&name));";
    for (one, other, expected) in [
        (passes_nothing_on(), passes_on(0), 1),
        (passes_nothing_on(), passes_nothing_on(), 0),
        (passes_on(1), passes_on(2), 0),
        (passes_nothing_on(), does(SPEND_MONEY, 0), 1),
        (safe_for(RUN_SQL), passes_nothing_on(), 0),
        (safe_for(RUN_SQL), safe_for(READ_FILE), 1),
    ] {
        check(
            &sql(),
            code,
            vec![
                (text, of(one.clone(), other.clone()), (1, expected)),
                (text, of(other, one), (1, expected)),
            ],
        );
    }
    // Dangers of both count.
    let both = taint()
        .sink(calls_that(RUN_SQL))
        .sink(calls_that(SPEND_MONEY));
    check(
        &both,
        code,
        vec![(
            "short(&name, 1); short(1, &name);",
            of(does(RUN_SQL, 0), does(SPEND_MONEY, 1)),
            (0, 2),
        )],
    );
    // An entry for another library is not about this call.
    let library = billing()
        .call("billing::quote", passes_nothing_on())
        .call("acme::billing::quote", passes_on(0));
    check(
        &sql(),
        "",
        vec![
            (
                "sqlx::query(&acme::billing::quote(&name));",
                library.clone(),
                (1, 1),
            ),
            ("sqlx::query(&billing::quote(&name));", library, (1, 0)),
        ],
    );
}

/// The same for what ends up in the arguments.
#[test]
fn two_entries_for_one_call_add_what_either_says() {
    let code =
        "mod a { pub fn put(a: &mut List, b: &mut List, text: &str) { lib::put(a, b, text) } }
        pub use a::put as short;";
    let of = |one, other| {
        billing()
            .call("crate::a::put", one)
            .call("crate::short", other)
    };
    let text = "let mut a = List::new(); let mut b = List::new();
                short(&mut a, &mut b, &name); sqlx::query(&a); sqlx::query(&b);";
    let empty = "let mut a = name; short(&mut a, 1, 2); sqlx::query(&a);";
    for (one, other, expected) in [
        (adds(2).to(0), adds(2).to(1), 2),
        (adds(2).to(0), adds(2).to(0), 1),
        (adds(2).to(0), passes_on(0), 2),
    ] {
        check(
            &sql(),
            code,
            vec![
                (text, of(one.clone(), other.clone()), (2, expected)),
                (text, of(other, one), (2, expected)),
            ],
        );
    }
    check(
        &sql(),
        code,
        vec![
            (empty, of(empties(0), empties(0)), (1, 0)),
            (empty, of(empties(0), passes_on(0)), (1, 1)),
            (empty, of(empties(1), empties(0)), (1, 1)),
        ],
    );
}

/// A rule only looks at the argument that it names, so this one has to be described.
#[test]
fn a_safe_text_needs_a_sink_that_somebody_described() {
    let code = "fn raw(text: &str, other: &str) { lib::run(text, other) }
        struct Db; impl Db { fn raw(&self, text: &str) { lib::run(text) } }";
    let clean = |effect| {
        billing()
            .call("clean::sql", safe_for(RUN_SQL))
            .call("crate::raw", effect)
            .method("crate::Db::raw", does(RUN_SQL, 1))
    };
    let first = taint().sink(call("crate::raw").arg(0));
    let text = "raw(&clean::sql(&name), 1);";
    check(
        &first,
        code,
        vec![
            (text, clean(does(RUN_SQL, 0)), (1, 0)),
            (text, clean(does(RUN_SQL, 1)), (1, 1)),
            (text, clean(passes_on(0)), (1, 1)),
            (
                text,
                clean(does(RUN_SQL, 0).and(does(READ_FILE, 0))),
                (1, 1),
            ),
            (
                text,
                clean(does(RUN_SQL, 0).and(does(READ_FILE, 1))),
                (1, 0),
            ),
        ],
    );
    let only = billing()
        .call("clean::sql", safe_for(RUN_SQL))
        .call("clean::address", safe_for(SEND_REQUEST));
    // Arguments of a method count from behind the dot in a rule, and not in a library file.
    let method_of_db = taint().sink(call("crate::Db::raw").arg(0));
    check(
        &method_of_db,
        code,
        vec![("Db.raw(&clean::sql(&name));", clean(passes_on(0)), (1, 0))],
    );
    for (sink, text) in [
        // This can be the `query` of anything.
        (call("query").arg(0), "query(&clean::sql(&name));"),
        (method("query").arg(0), "client.query(&clean::sql(&name));"),
        (
            call("Client::get").arg(0),
            "client.get(&clean::address(&name));",
        ),
        // Nobody knows if this is about all arguments.
        (call("other::raw").arg(0), "other::raw(&clean::sql(&name));"),
    ] {
        check(&taint().sink(sink), "", vec![(text, only.clone(), (1, 1))]);
    }
    let macro_sink = taint().sink(call("crate::run_sql!"));
    let run_sql = billing()
        .call("clean::sql", safe_for(RUN_SQL))
        .call("crate::run_sql!", does(RUN_SQL, 0));
    check(
        &macro_sink,
        "macro_rules! run_sql { ($text:expr) => { lib::run($text) } }",
        vec![("run_sql!(&clean::sql(&name));", run_sql, (1, 1))],
    );
    let every = taint().sink(call("crate::raw"));
    check(&every, code, vec![(text, clean(does(RUN_SQL, 0)), (1, 1))]);
    // Every sink has to be one where this is safe.
    let two = taint()
        .sink(calls_that(READ_FILE))
        .sink(calls_that(WRITE_FILE));
    let path = |effect| billing().call("clean::path", effect);
    let read = "std::fs::read(clean::path(&name));";
    check(
        &two,
        "",
        vec![
            (read, path(safe_for(READ_FILE)), (1, 1)),
            (
                read,
                path(safe_for(READ_FILE).and(safe_for(WRITE_FILE))),
                (1, 0),
            ),
        ],
    );
}

/// Nobody can look up what this code does.
#[test]
fn a_sink_that_the_rule_found_by_itself_is_unknown() {
    let library = || billing().call("clean::sql", safe_for(RUN_SQL));
    let code = format!(
        "fn raw(text: &str) {{ lib::run(text) }} {}",
        handler("raw(&clean::sql(&name)); sqlx::query(&clean::sql(&name));")
    );
    let found = support::described(&[("src/main.rs", code.as_str())], &[], Vec::new());
    let raw = found.named("crate::raw");
    let more = sql().sink(any_of(raw).arg(0));
    assert_eq!(routes(&more, &code, library()), (2, 2));
    assert_eq!(routes(&sql(), &code, library()), (1, 0));
}

/// What a rule names as its sink can do something that only a user knows.
#[test]
fn your_own_sink_finds_others_that_do_the_same() {
    let code = "fn raw(text: &str) { lib::run(text) }";
    let library = |effect| billing().call("crate::raw", effect);
    let named = taint().sink(call("crate::raw").arg(0));
    check(
        &named,
        code,
        vec![
            ("sqlx::query(&name);", library(does(RUN_SQL, 0)), (0, 1)),
            ("sqlx::query(&name);", library(does(RUN_SQL, 1)), (0, 0)),
            ("raw(&name);", library(does(RUN_SQL, 1)), (1, 1)),
            ("raw(&name);", library(does_not(RUN_SQL)), (1, 1)),
        ],
    );
    // A rule about SQL is not one about money, only because a user pays for each query.
    let library = billing()
        .call("sqlx::query", does(SPEND_MONEY, 0))
        .call("billing::pay", does(SPEND_MONEY, 0));
    check(&sql(), "", vec![("billing::pay(&name);", library, (0, 0))]);
}

/// What we know to be safe in an address only counts for a rule that surely is about addresses.
#[test]
fn a_rule_is_not_about_addresses_because_a_user_says_so() {
    let named = taint().sink(call("crate::show").arg(0));
    let code = "fn show(text: &str) { lib::run(text) }";
    let library = || billing().call("crate::show", sends_to(0));
    check(
        &named,
        code,
        vec![(
            "show(&format!(\"/a?b={}\", urlencoding::encode(&name)));",
            library(),
            (1, 1),
        )],
    );
    check(
        &named,
        code,
        vec![(
            "show(&format!(\"/a?b={}\", billing::escape(&name)));",
            library().call("billing::escape", safe_in_url_query()),
            (1, 0),
        )],
    );
}

#[test]
fn does_not_counts_everywhere() {
    let library = || {
        billing()
            .call("ureq::get", does_not(SEND_REQUEST))
            .method("reqwest::Client::post", does_not(SEND_REQUEST))
    };
    let code = "macro_rules! load { ($a:expr) => { ureq::get($a) } }
                macro_rules! send { ($a:expr) => { ureq::post($a) } }";
    check(
        &urls(),
        code,
        vec![
            ("ureq::get(&name);", library(), (1, 0)),
            ("load!(&name);", library(), (1, 0)),
            ("send!(&name);", library(), (1, 1)),
            ("reqwest::Client::new().post(&name);", library(), (1, 0)),
            ("reqwest::Client::new().put(&name);", library(), (1, 1)),
            ("Some(name).map(ureq::get);", library(), (1, 0)),
        ],
    );
}

/// Without an entry, we know that a `get` does not put the name into the client.
#[test]
fn an_entry_about_the_result_adds_nothing_to_the_arguments() {
    let text = "client.get(&name); sqlx::query(&client.url());";
    for effect in [
        passes_on(0),
        passes_on(1),
        passes_nothing_on(),
        does(SPEND_MONEY, 1),
    ] {
        let library = billing().method("billing::Client::get", effect);
        check(&sql(), "", vec![(text, library, (0, 0))]);
    }
}

/// What the library file says about the data counts before what we think of such a name.
#[test]
fn your_entry_counts_before_our_names() {
    let list = "let mut list = billing::List::new(); list.push(name);";
    let empty = |call: &str| format!("{list} {call}; sqlx::query(&list);");
    let library = billing()
        .method("billing::List::clear", passes_on(0))
        .method(
            "billing::List::insert",
            passes_nothing_on().and(adds(1).to(0)),
        );
    let clear = empty("list.clear()");
    check(
        &sql(),
        "",
        vec![
            (&clear, billing(), (0, 0)),
            (&clear, library.clone(), (0, 1)),
            (
                &clear,
                billing().method("billing::List::clear", does(SPEND_MONEY, 1)),
                (0, 0),
            ),
            (
                "let mut list = billing::List::new(); list.insert(1, &name); sqlx::query(&list);",
                library,
                (1, 0),
            ),
        ],
    );
}
