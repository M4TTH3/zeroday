//! What the library files of a user change.

use std::sync::Arc;

use zeroday_ast::{
    Concept, Libraries, Library, Project, READ_FILE, RUN_SQL, SEND_DATA, adds, does, does_not,
    empties, passes_nothing_on, passes_on, safe_for, safe_in_url_query, sends_to,
};
use zeroday_flow::{
    Options, Taint, call, calls_that, find_routes, unused_calls, unused_names, web_request_params,
};

const SPEND_MONEY: Concept = Concept::new("spend-money");

fn project(code: &str, yours: Vec<Library>) -> Project {
    let ours = Libraries::new(zeroday_libraries::rust());
    let all = ours.with_yours(yours).expect("the files fit together");
    let tree = zeroday_rust::read(code.to_owned());
    Project::new(
        vec![("src/main.rs".into(), tree)],
        Vec::new(),
        Arc::new(all),
    )
}

/// How many sinks the text of a visitor reaches, without and with the library file.
fn routes(taint: &Taint, code: &str, library: Library) -> (usize, usize) {
    let count = |yours| {
        let project = project(code, yours);
        find_routes(&project, taint, Options::default())
            .routes
            .len()
    };
    (count(Vec::new()), count(vec![library]))
}

fn sql() -> Taint {
    let taint = Taint::new().source(web_request_params());
    taint.sink(call("sqlx::query").arg(0))
}

fn urls() -> Taint {
    let taint = Taint::new().source(web_request_params());
    taint.sink(call("reqwest::get").arg(0))
}

fn billing() -> Library {
    Library::rust("billing")
}

/// A function that gets a text from a visitor.
fn handler(body: &str) -> String {
    format!("async fn show(Query(name): Query<String>, client: billing::Client) {{ {body} }}")
}

#[test]
fn a_call_can_be_a_sink() {
    let library = || billing().method("billing::Client::fetch", sends_to(1));
    for (body, expected) in [
        ("client.fetch(&name);", (0, 1)),
        ("billing::Client::fetch(&client, &name);", (0, 1)),
        ("client.fetch(\"a\", &name);", (0, 0)),
        ("name.fetch(\"a\");", (0, 0)),
        ("billing::Client::new().fetch(&name);", (0, 1)),
        ("client.send(&name);", (0, 0)),
    ] {
        let found = routes(&urls(), &handler(body), library());
        assert_eq!(found, expected, "{body}");
        // That is nothing for a database.
        assert_eq!(routes(&sql(), &handler(body), library()), (0, 0), "{body}");
    }
    // `only_named_sinks` means only the ones in the rule.
    let only = urls().only_named_sinks();
    assert_eq!(
        routes(&only, &handler("client.fetch(&name);"), library()),
        (0, 0)
    );
}

#[test]
fn a_call_can_also_be_one_of_the_project() {
    let code = "
        mod billing {
            pub struct Bill;
            impl Bill { pub fn charge(&self, card: &str, sum: &str) { missing(card, sum) } }
            pub fn quote(text: &str) -> String { lib::quote(text) }
        }
        fn pay(Query(name): Query<String>, bill: billing::Bill) {
            bill.charge(&name, \"1\");
            bill.charge(\"card\", &name);
            sqlx::query(&billing::quote(&name));
        }
    ";
    let library = billing()
        .method("crate::billing::Bill::charge", does(SPEND_MONEY, 2))
        .call("crate::billing::quote", safe_for(RUN_SQL));
    let paid = Taint::new()
        .source(web_request_params())
        .sink(calls_that(SPEND_MONEY));
    assert_eq!(routes(&paid, code, library.clone()), (0, 1));
    assert_eq!(routes(&sql(), code, library), (1, 0));
}

#[test]
fn a_rule_can_ask_for_what_a_call_does() {
    let any = Taint::new()
        .source(web_request_params())
        .sink(calls_that(SEND_DATA));
    let library = || billing().method("billing::Client::fetch", sends_to(1));
    for (body, expected) in [
        ("client.fetch(&name);", (0, 1)),
        ("reqwest::get(&name);", (1, 1)),
        ("ureq::get(&name);", (1, 1)),
        ("sqlx::query(&name);", (0, 0)),
    ] {
        assert_eq!(routes(&any, &handler(body), library()), expected, "{body}");
        // It names them all by itself.
        let only = any.clone().only_named_sinks();
        assert_eq!(routes(&only, &handler(body), library()), expected, "{body}");
    }
}

#[test]
fn a_library_file_says_what_comes_out() {
    let library = || {
        billing()
            .call("billing::join", passes_on(0).and(passes_on(2)))
            .call("billing::count", passes_nothing_on())
            .call("billing::quote", passes_on(0).and(safe_for(RUN_SQL)))
            .call("billing::path", safe_for(READ_FILE))
            .call("billing::text!", passes_nothing_on())
    };
    for (body, expected) in [
        ("sqlx::query(&billing::join(&name, 1, 2));", (1, 1)),
        ("sqlx::query(&billing::join(1, &name, 2));", (1, 0)),
        ("sqlx::query(&billing::join(1, 2, &name));", (1, 1)),
        ("sqlx::query(&billing::count(&name));", (1, 0)),
        ("sqlx::query(&billing::quote(&name));", (1, 0)),
        // It is only safe in a path.
        ("sqlx::query(&billing::path(&name));", (1, 1)),
        ("sqlx::query(&billing::text!(name));", (1, 0)),
        // Nobody knows if that is the one.
        ("sqlx::query(&quote(&name));", (1, 1)),
        ("sqlx::query(&other::quote(&name));", (1, 1)),
    ] {
        assert_eq!(
            routes(&sql(), &handler(body), library()),
            expected,
            "{body}"
        );
    }
    // A text that is safe for a database can still be a bad address.
    let body = "reqwest::get(&billing::quote(&name));";
    assert_eq!(routes(&urls(), &handler(body), library()), (1, 1));
    // This rule also has a sink, and nobody knows what that does.
    let more = sql().sink(call("billing::run"));
    let body = "sqlx::query(&billing::quote(&name));";
    assert_eq!(routes(&more, &handler(body), library()), (1, 1));
}

#[test]
fn the_rule_counts_before_a_library_file() {
    let library = || billing().call("billing::quote", passes_nothing_on());
    let code = handler("sqlx::query(&billing::quote(&name));");
    assert_eq!(routes(&sql(), &code, library()), (1, 0));
    let passes = sql().only_passes(call("billing::quote").arg(0));
    assert_eq!(routes(&passes, &code, library()), (1, 1));
    let source = sql().source(call("billing::quote"));
    assert_eq!(routes(&source, &code, library()), (1, 1));
}

#[test]
fn a_library_file_counts_before_ours() {
    // We say that all of the text comes out.
    let library = || billing().call("std::convert::identity", passes_nothing_on());
    let code = handler("sqlx::query(&std::convert::identity(name));");
    assert_eq!(routes(&sql(), &code, library()), (1, 0));
    // And that this is a sink.
    let library = || billing().call("ureq::get", does_not(SEND_DATA));
    assert_eq!(
        routes(&urls(), &handler("ureq::get(&name);"), library()),
        (1, 0)
    );
    assert_eq!(
        routes(&urls(), &handler("ureq::post(&name);"), library()),
        (1, 1)
    );
    // What the rule names is still one.
    assert_eq!(
        routes(&urls(), &handler("reqwest::get(&name);"), {
            billing().call("reqwest::get", does_not(SEND_DATA))
        }),
        (1, 1)
    );
}

#[test]
fn arguments_can_change() {
    let library = || {
        billing()
            .method("billing::List::put", adds(1).to(0))
            .method("billing::List::reset", empties(0))
            .call("billing::store", adds(1).to(0))
            .call("billing::refill", empties(0))
    };
    let code = |body: &str| handler(&format!("let mut list = billing::List::new(); {body}"));
    for (body, expected) in [
        ("list.put(&name, 1); sqlx::query(&list);", (1, 1)),
        ("list.put(1, &name); sqlx::query(&list);", (1, 0)),
        ("list.put(&name); list.reset(); sqlx::query(&list);", (1, 0)),
        ("billing::store(&list, &name); sqlx::query(&list);", (0, 1)),
        (
            "billing::store(&list, 1, &name); sqlx::query(&list);",
            (0, 0),
        ),
        // The name does not change.
        (
            "let mut other = String::new(); billing::store(&mut list, &name, &mut other);
             sqlx::query(&other);",
            (1, 0),
        ),
        (
            "let mut text = name; billing::refill(&mut text); sqlx::query(&text);",
            (1, 0),
        ),
    ] {
        assert_eq!(routes(&sql(), &code(body), library()), expected, "{body}");
    }
}

#[test]
fn a_text_can_be_safe_in_one_part_of_an_address() {
    let library = || billing().call("billing::escape", safe_in_url_query());
    for (body, expected) in [
        (
            "reqwest::get(format!(\"https://a.com/?name={}\", billing::escape(&name)));",
            (1, 0),
        ),
        (
            "reqwest::get(format!(\"https://{}/a\", billing::escape(&name)));",
            (1, 1),
        ),
    ] {
        assert_eq!(
            routes(&urls(), &handler(body), library()),
            expected,
            "{body}"
        );
    }
}

#[test]
fn a_type_can_be_harmless() {
    let library = || billing().harmless_types(&["billing::Id"]);
    let taint = sql().cleaned_by(zeroday_flow::parse_to_number());
    for (body, expected) in [
        (
            "let id: billing::Id = name.into(); sqlx::query(&id);",
            (1, 0),
        ),
        ("let id: other::Id = name.into(); sqlx::query(&id);", (1, 1)),
    ] {
        assert_eq!(
            routes(&taint, &handler(body), library()),
            expected,
            "{body}"
        );
    }
}

#[test]
fn names_that_nothing_has_are_listed() {
    let library = billing()
        .method("billing::Client::fetch", sends_to(1))
        .method("billing::Client::fetsch", sends_to(1))
        .call("billing::quote", passes_on(0))
        .call("billing::qoute", passes_on(0))
        .call("crate::save", passes_on(0))
        .call("crate::safe", passes_on(0))
        .call("billing::log!", passes_nothing_on());
    let code = "
        use billing::quote as q;
        fn save(client: Client) { client.fetch(q(1)); save(client) }
    ";
    let project = project(code, vec![library]);
    let expected = [
        ("billing", "billing::Client::fetsch"),
        ("billing", "billing::qoute"),
        ("billing", "crate::safe"),
        ("billing", "billing::log!"),
    ];
    assert_eq!(unused_calls(&project), expected);
    let unknown = |concept| {
        let taint = Taint::new().source(web_request_params());
        unused_names(&project, &taint.sink(calls_that(concept)))
    };
    assert_eq!(unknown(SEND_DATA), []);
    assert_eq!(unknown(RUN_SQL), []);
    assert_eq!(
        unknown(SPEND_MONEY),
        [("sink", "calls_that(spend-money)".to_owned())]
    );
}
