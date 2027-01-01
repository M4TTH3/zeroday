//! What the library files of a user change.

mod support;

use support::{described, handler, routes};
use zeroday_ast::{
    Concept, Library, READ_FILE, RUN_SQL, SEND_REQUEST, adds, does, does_not, empties,
    passes_nothing_on, passes_on, returns, safe_for, safe_in_url_query, sends_to,
};
use zeroday_flow::{Taint, call, calls_that, unused_names, web_request_params};

const SPEND_MONEY: Concept = Concept::new("spend-money");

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

/// A library file often has the name of a trait, or nobody wrote down the type. What a call does
/// only adds results, so it also counts there.
#[test]
fn a_call_is_a_sink_if_it_can_be_this_one() {
    let library = || {
        billing()
            .method("billing::Fetch::fetch", sends_to(1))
            .method("billing::Client::get", sends_to(1))
            .call("billing::log!", sends_to(0))
    };
    let show = |with: &str, body: &str| {
        format!("{with} {{ let name = name; {body} }} struct Mine {{ client: billing::Client }}")
    };
    let plain = "async fn show(Query(name): Query<String>, state: State)";
    let of = |ty: &str| format!("async fn show(Query(name): Query<String>, client: {ty})");
    let with =
        |bound: &str| format!("async fn show<C: {bound}>(Query(name): Query<String>, client: C)");
    for (head, body, expected) in [
        (
            plain,
            "let client = billing::connect(); client.fetch(&name);",
            1,
        ),
        (
            plain,
            "let client = billing::connect().unwrap(); client.fetch(&name);",
            1,
        ),
        (plain, "let client = state.find(1); client.fetch(&name);", 1),
        (plain, "let client = connect(); client.fetch(&name);", 1),
        (plain, "state.client.fetch(&name);", 1),
        (
            plain,
            "let client = billing::connect(); client.get(&name);",
            1,
        ),
        // Too many things have a `get`.
        (plain, "let client = state.find(1); client.get(&name);", 0),
        (plain, "state.client.get(&name);", 0),
        (
            plain,
            "let client = other::connect(); client.fetch(&name);",
            0,
        ),
        (plain, "billing::log!(\"see {name}\");", 1),
        (plain, "other::log!(\"see {name}\");", 0),
        (&of("billing::Client"), "client.fetch(&name);", 1),
        (&of("Arc<billing::Client>"), "client.fetch(&name);", 1),
        (
            &of("State<Arc<billing::Client>>"),
            "client.fetch(&name);",
            1,
        ),
        (&of("impl billing::Fetch"), "client.fetch(&name);", 1),
        (&of("Box<dyn billing::Fetch>"), "client.fetch(&name);", 1),
        (&of("other::Client"), "client.fetch(&name);", 0),
        (
            &of("std::collections::HashMap<String, String>"),
            "client.get(&name);",
            0,
        ),
        (&with("billing::Fetch"), "client.fetch(&name);", 1),
        (&with("billing::Fetch"), "C::fetch(&client, &name);", 1),
        (&with("billing::Fetch"), "C::fetch(&name, 1);", 0),
        (&with("other::Fetch"), "client.fetch(&name);", 0),
        (&with("other::Fetch"), "C::fetch(&client, &name);", 0),
    ] {
        let code = show(head, body);
        let found = routes(&urls(), &code, library());
        assert_eq!(found, (0, expected), "{head} {body}");
    }
    let star = "use billing::*; async fn show(Query(name): Query<String>, client: Client) {
        client.fetch(&name);
        Client::fetch(&client, &name);
    }";
    assert_eq!(routes(&urls(), star, library()), (0, 2));
    let bounds = "async fn show<C>(Query(name): Query<String>, client: C) where C: billing::Fetch {
        client.fetch(&name);
    }";
    assert_eq!(routes(&urls(), bounds, library()), (0, 1));
}

/// A library can add a method to a type of somebody else, and the file imports the trait for that.
#[test]
fn a_call_can_be_of_a_trait_of_a_library() {
    let library = || {
        billing()
            .method("billing::Run::run_on", sends_to(0))
            .method("billing::Run::get", sends_to(1))
    };
    for (before, body, expected) in [
        ("use billing::Run;", "name.run_on(1);", 1),
        ("use billing::{Pay, Run as _};", "name.run_on(1);", 1),
        ("use billing::*;", "name.run_on(1);", 1),
        ("use billing::prelude::*;", "name.run_on(1);", 1),
        ("use billing::Run;", "format!(\"a{name}\").run_on(1);", 1),
        ("use billing::Run;", "other::parse(&name).run_on(1);", 1),
        ("", "{ use billing::Run; name.run_on(1); }", 1),
        // Without the trait, Rust does not find the method.
        ("", "name.run_on(1);", 0),
        ("use billing::Pay;", "name.run_on(1);", 0),
        ("use other::Run;", "name.run_on(1);", 0),
        ("use other::*;", "name.run_on(1);", 0),
        ("", "{ use billing::Run; } name.run_on(1);", 0),
        ("mod own { use billing::Run; }", "name.run_on(1);", 0),
        // A map has a `get` itself, and so does nearly everything that nobody knows the type of.
        ("use billing::Run;", "HashMap::new().get(&name);", 0),
        ("use billing::Run;", "find().get(&name);", 0),
        // So does this one.
        (
            "use billing::Run; struct Own; impl Own { fn run_on(&self, n: u8) {} }
             fn own(a: &str) -> Own { Own }",
            "own(&name).run_on(1);",
            0,
        ),
    ] {
        let code = format!("{before} {}", handler(body));
        let found = routes(&urls(), &code, library());
        assert_eq!(found, (0, expected), "{before} {body}");
    }
}

/// `--strict` does not believe a user, but what they say about a type is still a reason to look.
#[test]
fn a_type_still_finds_dangers_if_nobody_believes_it() {
    let library = || {
        let library = billing()
            .method("billing::Pool::take", returns("Result<billing::Conn, _>"))
            .call("billing::conn!", returns("billing::Conn"))
            .call("billing::connect", returns("Option<reqwest::Client>"))
            .call("billing::count", returns("u64"))
            .method("billing::Conn::get", sends_to(1));
        library.strict()
    };
    for (body, expected) in [
        ("let c = pool.take().await?; c.get(&name);", (0, 1)),
        ("let c = load().take().await?; c.get(&name);", (0, 1)),
        ("billing::conn!(1).get(&name);", (0, 1)),
        ("billing::connect(1).unwrap().get(&name);", (0, 1)),
        // Nobody says anything about these.
        ("let c = other.take().await?; c.get(&name);", (0, 0)),
        ("let c = pool.find().await?; c.get(&name);", (0, 0)),
        ("other::conn!(1).get(&name);", (0, 0)),
        ("other::connect(1).unwrap().get(&name);", (0, 0)),
        // A number would be safe.
        ("reqwest::get(billing::count(&name));", (1, 1)),
    ] {
        let code = format!(
            "async fn show(Query(name): Query<String>, pool: billing::Pool, other: other::Pool) {{
                {body}
            }}"
        );
        assert_eq!(routes(&urls(), &code, library()), expected, "{body}");
    }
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
        .sink(calls_that(SEND_REQUEST));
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
    let library = || billing().call("ureq::get", does_not(SEND_REQUEST));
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
            billing().call("reqwest::get", does_not(SEND_REQUEST))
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

/// What is in an upload does harm in a database, and its path does not. That is the other way round
/// for a rule about paths.
#[test]
fn a_rule_that_only_asks_for_a_concept_is_about_it() {
    let code = "async fn show(mut all: Multipart) {
        let mut file = NamedTempFile::new()?;
        file.write_all(&all.next_field().await?.bytes().await?)?;
        let text = std::fs::read_to_string(file.into_temp_path())?;
        sqlx::query(&text);
    }";
    let uploads = Taint::new().source(web_request_params());
    let library = || billing().call("billing::pay", does(SPEND_MONEY, 0));
    let sql = uploads.clone().sink(calls_that(RUN_SQL));
    assert_eq!(routes(&sql, code, library()), (1, 1));
}

/// A macro of the project can have the call of a library in it.
#[test]
fn a_call_in_a_macro_is_a_sink() {
    let library = || {
        billing()
            .method("billing::Client::fetch", sends_to(1))
            .call("billing::send", sends_to(1))
    };
    let code = "
        macro_rules! fetch { ($client:expr, $url:expr) => { $client.fetch($url) } }
        macro_rules! send { ($url:expr) => { billing::send(1, $url) } }
        macro_rules! name { ($name:expr) => { billing::send($name, 1) } }";
    for (body, expected) in [
        ("fetch!(client, &name);", (0, 1)),
        ("send!(&name);", (0, 1)),
        ("name!(&name);", (0, 0)),
    ] {
        let code = format!("{code} {}", handler(body));
        assert_eq!(routes(&urls(), &code, library()), expected, "{body}");
    }
}

/// Nobody knows in which field of the list the name is then.
#[test]
fn a_part_of_a_struct_can_be_added() {
    let library = || billing().method("billing::List::put", adds(1).to(0));
    let code = handler(
        "let user = User { name, age: 1 };
         let mut list = billing::List::new();
         list.put(&user);
         sqlx::query(&list.first().age);",
    );
    let code = format!("struct User {{ name: String, age: u8 }} {code}");
    assert_eq!(routes(&sql(), &code, library()), (1, 1));
}

/// `docs/rules.md` says that the second entry is needed.
#[test]
fn a_shared_list_can_be_filled_in_a_helper() {
    let library = || billing().method("billing::List::put", adds(1).to(0));
    let helper = library().call("crate::fill", adds(1).to(0));
    let code = |list: &str| {
        let body = format!(
            "let mut list = billing::List::new();
             fill({list} list, &name);
             sqlx::query(&list.first());"
        );
        let fill = format!("fn fill(list: {list} billing::List, text: &str) {{ list.put(text); }}");
        format!("{fill} {}", handler(&body))
    };
    assert_eq!(routes(&sql(), &code("&"), library()).1, 0);
    assert_eq!(routes(&sql(), &code("&"), helper).1, 1);
    assert_eq!(routes(&sql(), &code("&mut"), library()).1, 1);
}

#[test]
fn a_type_can_be_harmless() {
    let library = || billing().harmless_types(&["billing::Id", "billing::Page", "crate::Key"]);
    let taint = sql().cleaned_by(zeroday_flow::parse_to_number());
    for (body, expected) in [
        (
            "let id: billing::Id = name.into(); sqlx::query(&id);",
            (1, 0),
        ),
        ("let id: other::Id = name.into(); sqlx::query(&id);", (1, 1)),
        (
            "let id: my::billing::Id = name.into(); sqlx::query(&id);",
            (1, 1),
        ),
        ("let key: Key = name.into(); sqlx::query(&key);", (1, 0)),
        ("let key: Other = name.into(); sqlx::query(&key);", (1, 1)),
        // It can still have a text in it.
        (
            "let page: billing::Page<String> = name.into(); sqlx::query(&page);",
            (1, 1),
        ),
        (
            "let page: billing::Page<Key> = name.into(); sqlx::query(&page);",
            (1, 0),
        ),
        ("sqlx::query(&billing::Id::parse(&name));", (1, 0)),
    ] {
        let code = format!(
            "struct Key(String); struct Other(String); {}",
            handler(body)
        );
        assert_eq!(routes(&taint, &code, library()), expected, "{body}");
    }
}

#[test]
fn a_rule_knows_what_a_library_file_does() {
    let library = billing().method("billing::Client::fetch", sends_to(1));
    let project = described(&[("src/main.rs", "fn a() {}")], &[], vec![library]);
    let unknown = |concept| {
        let taint = Taint::new().source(web_request_params());
        unused_names(&project, &taint.sink(calls_that(concept)))
    };
    assert_eq!(unknown(SEND_REQUEST), []);
    assert_eq!(unknown(RUN_SQL), []);
    assert_eq!(
        unknown(SPEND_MONEY),
        [("sink", "calls_that(spend-money)".to_owned())]
    );
}
