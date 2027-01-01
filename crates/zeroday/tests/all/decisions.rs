//! The rules you can make without writing one.

use zeroday::check;
use zeroday::rules::{Decision, Syntax};

fn rule() -> Decision {
    Decision::new("ours", "do it our way")
}

/// The code of each finding, from `src/lib.rs`.
fn found(decision: Decision, code: &str) -> Vec<String> {
    let findings = check(decision).file("src/lib.rs", code).run();
    findings.iter().map(|f| f.code().to_owned()).collect()
}

/// The path of each finding, if all these files have the same code.
fn found_in<'a>(decision: Decision, code: &str, paths: &[&'a str]) -> Vec<&'a str> {
    let files = paths.iter();
    let check = files.fold(check(decision), |check, path| check.file(path, code));
    let findings = check.run();
    let is_found = |path: &&&str| findings.iter().any(|f| f.path() == **path);
    paths.iter().filter(is_found).copied().collect()
}

#[test]
fn says_what_to_do_and_why() {
    let decision = rule().no_call("exit").why("docs/exit.md");
    assert_eq!(zeroday::sdk::Plugin::why(&decision), Some("docs/exit.md"));
    let findings = check(decision)
        .file("src/lib.rs", "fn f() { exit(1); }")
        .run();
    assert_eq!(findings[0].message(), "do it our way");
}

#[test]
fn bans_calls() {
    let code = "use std::process::exit as stop; use log::info;
        struct Store; impl Store { fn load(&self) { self.load(); } }
        fn f(s: Store) { stop(1); list.map(stop); s.load(); x.load(); load(); info!(1); info(2); }";
    let calls = |name| found(rule().no_call(name), code);
    assert_eq!(calls("std::process::exit"), ["stop(1)", "stop"]);
    assert_eq!(calls("Store::load"), ["self.load()", "s.load()"]);
    let mut all = calls("load");
    all.sort();
    assert_eq!(all, ["load()", "s.load()", "self.load()", "x.load()"]);
    assert_eq!(calls("info!"), ["info!(1)"]);
    assert_eq!(calls("log::info!"), ["info!(1)"]);
    assert_eq!(calls("info"), ["info(2)", "info!(1)"]);
}

#[test]
fn bans_libraries_and_modules() {
    let code = "use stripe::Charge; mod db { pub fn load() {} } fn f() { crate::db::load(); }";
    assert_eq!(found(rule().no_use("stripe"), code), ["stripe::Charge"]);
    assert_eq!(found(rule().no_use("crate::db"), code), ["crate::db::load"]);
    assert_eq!(found(rule().no_use("crate"), code), ["crate::db::load"]);
}

#[test]
fn a_ban_goes_through_pub_use() {
    check(rule().no_use("crate::db").in_files("src/web.rs"))
        .file("src/lib.rs", "mod db; mod web; mod all;")
        .file("src/db.rs", "pub fn load() {}")
        .file("src/all.rs", "pub use crate::db::*;")
        .file("src/web.rs", "fn f() { crate::all::load(); }")
        .finds(1);
}

#[test]
fn a_ban_goes_through_any_import() {
    for (name, code, expected) in [
        (
            "tokio::fs",
            "use tokio::{self, io}; fn f() { tokio::fs::read(1); }",
            "tokio::fs::read",
        ),
        (
            "aws_sdk_s3::types",
            "use aws_sdk_s3 as s3; fn f(b: s3::types::Bucket) {}",
            "s3::types::Bucket",
        ),
        (
            "std::process",
            "use std::{self as s, fmt}; fn f() { s::process::exit(1); }",
            "s::process::exit",
        ),
        ("std::fmt", "use core::fmt::Debug;", "core::fmt::Debug"),
        (
            "std::rc",
            "fn f(a: alloc::rc::Rc<u8>) {}",
            "alloc::rc::Rc<u8>",
        ),
        ("std::boxed", "fn f(a: Box<u8>) {}", "Box<u8>"),
        (
            "crate::db",
            "mod db { pub fn load() {} } macro_rules! m { () => { $crate::db::load() } }",
            "$crate::db::load",
        ),
    ] {
        assert_eq!(found(rule().no_use(name), code), [expected], "{name}");
    }
}

/// The code found in `src/user.rs`, next to modules that pass on names.
fn found_in_user(decision: Decision, code: &str) -> Vec<String> {
    let findings = check(decision.in_files("src/user.rs"))
        .file(
            "src/lib.rs",
            "mod all; mod db; mod prelude; mod user; mod web; pub use web::W;",
        )
        .file("src/all.rs", "pub use crate::db;")
        .file("src/db.rs", "pub mod secret; pub fn load() {}")
        .file("src/db/secret.rs", "pub fn load() {}")
        .file(
            "src/prelude.rs",
            "pub use crate::web::W; pub use sqlx::PgPool;",
        )
        .file(
            "src/web.rs",
            "pub use axum::Json; pub use crate::db::load as go; pub struct W;",
        )
        .file("src/user.rs", code)
        .run();
    findings.iter().map(|f| f.code().to_owned()).collect()
}

#[test]
fn a_ban_goes_through_other_modules() {
    let uses = |name, code| found_in_user(rule().no_use(name), code);
    let secret = "use crate::db; fn f() { db::secret::load(); }";
    assert_eq!(uses("crate::db::secret", secret), ["db::secret::load"]);
    // Both what the code says and what it stands for.
    let json = "use crate::web::Json; fn f(a: Json) {}";
    assert_eq!(uses("crate::web", json), ["crate::web::Json"]);
    assert_eq!(uses("axum", json), ["crate::web::Json"]);
    let all = "fn f() { crate::all::db::load(); }";
    assert_eq!(uses("crate::db", all), ["crate::all::db::load"]);
    let prelude = "use crate::prelude::*; struct D(W, PgPool);";
    assert_eq!(uses("crate::web", prelude), ["W"]);
    assert_eq!(uses("sqlx", prelude), ["PgPool"]);
    assert_eq!(uses("crate::prelude", prelude), ["crate::prelude::*"]);
    assert_eq!(uses("crate::web", "use super::*; struct D(W);"), ["W"]);
}

#[test]
fn banned_calls_are_found_under_every_name() {
    let calls = |name, code| found_in_user(rule().no_call(name), code);
    let go = "use crate::web; fn f() { web::go(); }";
    assert_eq!(calls("crate::web::go", go), ["web::go()"]);
    assert_eq!(calls("crate::db::load", go), ["web::go()"]);
    let all = "use crate::all::db; fn f() { db::load(); }";
    assert_eq!(calls("crate::db::load", all), ["db::load()"]);
    for (name, code) in [
        ("std::mem::transmute", "core::mem::transmute(1)"),
        ("std::mem::drop", "drop(1)"),
        ("std::boxed::Box::leak", "Box::leak(1)"),
        ("std::println!", "println!(\"a\")"),
        ("std::env!", "env!(\"HOME\")"),
        ("core::mem::transmute", "std::mem::transmute(1)"),
    ] {
        let found = found(rule().no_call(name), &format!("fn f() {{ {code} }}"));
        assert_eq!(found, [code], "{name}");
    }
}

#[test]
fn a_guess_does_not_make_everything_a_use() {
    let code = "fn f(b: Vec<u8>) -> String { println!(); Some(1); String::new() }";
    for (import, expected) in [
        ("use crate::prelude::*;", "crate::prelude::*"),
        ("use super::*;", "super::*"),
        ("use diesel::prelude::*;", "diesel::prelude::*"),
    ] {
        let findings = check(rule().no_use("diesel").in_files("src/web.rs"))
            .file(
                "src/lib.rs",
                "mod prelude; mod web; use diesel::prelude::*;",
            )
            .file("src/prelude.rs", "pub use diesel::prelude::*;")
            .file("src/web.rs", &format!("{import} {code}"))
            .run();
        let found: Vec<_> = findings.iter().map(|f| f.code()).collect();
        assert_eq!(found, [expected]);
    }
    let charge = "use stripe::*; fn f() { Charge::new(1); String::new(); }";
    let found = found(rule().no_use("stripe::Charge"), charge);
    assert_eq!(found, ["Charge::new"]);
}

#[test]
fn a_module_may_use_its_own_names() {
    let code =
        "mod db { struct S; fn a() {} fn b(s: S) { a(); self::a(); } impl S { fn c(s: Self) {} } }
        fn f() { self::db::a(); }";
    assert_eq!(found(rule().no_use("crate::db"), code), ["self::db::a"]);
    assert_eq!(found(rule().no_use("crate"), code), [""; 0]);
    let inside = "mod db { mod a; use a::X; use super::Y; use crate::Z; }";
    let found = found(rule().no_use("crate"), inside);
    assert_eq!(found, ["super::Y", "crate::Z"]);
}

#[test]
fn two_packages_with_one_name_both_count() {
    let shop = |folder: &str| format!("{folder}/Cargo.toml");
    for (decision, expected) in [
        (rule().no_use("shop"), 2),
        (rule().no_use("shop::a"), 1),
        (rule().no_call("shop::a::go"), 1),
        (rule().layers(["shop::a", "shop::b"]), 1),
        (rule().no_module_loops("shop"), 1),
        // One uses a layer before it, and the other leaves one out.
        (rule().strict_layers(["shop::b", "shop::c", "shop::a"]), 2),
    ] {
        check(decision.in_files("shop"))
            .file(&shop("shop"), "[package]\nname = \"shop\"")
            .file(
                &shop("tool"),
                "[package]\nname = \"tool\"\n[dependencies]\nshop = \"1\"",
            )
            .file("shop/src/lib.rs", "mod a; mod b; mod c;")
            .file("shop/src/a.rs", "pub fn go() { crate::b::no(); }")
            .file("shop/src/b.rs", "fn f() { crate::a::go(); } pub fn no() {}")
            .file("shop/src/c.rs", "")
            .finds(expected);
    }
}

#[test]
fn words_that_only_look_like_a_ban_are_fine() {
    let code = "fn check() {}
        #[serde(default, skip)] struct A;
        #[tracing(log)] struct B;
        #[arg(value_parser = check)] struct C;";
    assert_eq!(found(rule().no_call("default"), code), [""; 0]);
    assert_eq!(found(rule().no_use("log"), code), [""; 0]);
    let macros = "fn f() { panic!(); vec![1]; std::panic::catch_unwind(g); }";
    let found_panic = found(rule().no_use("std::panic"), macros);
    assert_eq!(found_panic, ["std::panic::catch_unwind"]);
    assert_eq!(found(rule().no_call("check"), code), ["check"]);
}

#[test]
fn bans_syntax() {
    let code = "
        static mut COUNT: u8 = 0;
        static SAFE: u8 = 0;
        macro_rules! m { () => {} }
        unsafe trait T {}
        unsafe impl T for S {}
        unsafe fn g() {}
        async fn h() { async { 1 }; }
        fn f(s: Box<dyn Show>) {
            loop { a(); }
            while b() {}
            while let Some(x) = c() {}
            for y in 0..3 {}
            list[0];
            1 as u8;
            unsafe { d() };
            async move || 2;
        }
        unsafe extern \"C\" { fn e(); }
        #[unsafe(no_mangle)] fn k() {}
        extern \"C\" { fn g(); }";
    let cases: [(Syntax, &[&str]); 9] = [
        (
            Syntax::Async,
            &[
                "async fn h() { async { 1 }; }",
                "async { 1 }",
                "async move || 2",
            ],
        ),
        (Syntax::Cast, &["1 as u8"]),
        (Syntax::Dyn, &["dyn Show"]),
        (Syntax::Index, &["list[0]"]),
        (Syntax::Loop, &["loop { a(); }"]),
        (Syntax::MacroRules, &["macro_rules! m { () => {} }"]),
        (Syntax::StaticMut, &["static mut COUNT: u8 = 0;"]),
        (
            Syntax::Unsafe,
            &[
                "unsafe trait T {}",
                "unsafe impl T for S {}",
                "unsafe fn g() {}",
                "unsafe { d() }",
                "unsafe extern \"C\" { fn e(); }",
                "#[unsafe(no_mangle)]",
            ],
        ),
        (
            Syntax::While,
            &["while b() {}", "while let Some(x) = c() {}"],
        ),
    ];
    for (syntax, expected) in cases {
        assert_eq!(
            found(rule().no_syntax(syntax), code),
            expected,
            "{syntax:?}"
        );
    }
}

#[test]
fn bans_recursion() {
    let code = "fn a() { b() } fn b() { a() } fn c() { c() } fn d() { a() }";
    assert_eq!(found(rule().no_recursion(), code), ["b()", "c()"]);
}

#[test]
fn recursion_counts_if_any_part_of_it_is_in_the_files() {
    let paths = |decision: Decision| {
        let findings = check(decision.no_recursion())
            .file("src/lib.rs", "mod a; mod b;")
            .file("src/a.rs", "pub fn go() { crate::b::go() }")
            .file("src/b.rs", "pub fn go() { crate::a::go() }")
            .run();
        let paths = findings.iter().map(|f| f.path().to_owned());
        paths.collect::<Vec<_>>()
    };
    assert_eq!(paths(rule()), ["src/a.rs"]);
    assert_eq!(paths(rule().in_files("src/b.rs")), ["src/b.rs"]);
    assert_eq!(paths(rule().except_in("src/a.rs")), ["src/b.rs"]);
    assert_eq!(paths(rule().in_files("src/lib.rs")), [""; 0]);
}

#[test]
fn recursion_through_a_tree_is_found() {
    let sum = "enum Sum { Add(Box<Sum>, Box<Sum>), Neg { inner: Box<Sum> }, One }
        impl Sum { fn eval(&self) -> i64 { match self { CASE, _ => 1 } } }";
    for case in [
        "Sum::Add(a, _) => a.eval()",
        "Self::Add(_, b) => b.eval()",
        "Sum::Neg { inner } => inner.eval()",
        "Sum::Neg { inner: x } => x.eval()",
    ] {
        let found = found(rule().no_recursion(), &sum.replace("CASE", case));
        assert_eq!(found.len(), 1, "{case}");
    }
    let node = "struct Node { children: Vec<Node> }
        impl Node { fn walk(&self) { for child in LIST { child.walk(); } } }";
    for list in ["&self.children", "self.children.iter()"] {
        let found = found(rule().no_recursion(), &node.replace("LIST", list));
        assert_eq!(found, ["child.walk()"], "{list}");
    }
}

#[test]
fn a_test_with_the_same_name_does_not_hide_recursion() {
    let code = "#[cfg(test)] fn walk() { step() } #[cfg(not(test))] fn walk() { step() }
        fn step() { walk() }";
    assert_eq!(found(rule().no_recursion(), code), ["step()"]);
}

#[test]
fn bans_text_in_any_file() {
    let files = ["a.sql", "migrations/b.sql", "docs/c.md"];
    let find = |decision: Decision| {
        let decision = decision.no_text("DROP (TABLE|INDEX)");
        let check = check(decision).file("src/lib.rs", "");
        let check = files.iter().fold(check, |c, p| c.file(p, "DROP TABLE a;"));
        let findings = check.run();
        let paths = findings.iter().map(|f| f.path().to_owned());
        paths.collect::<Vec<_>>()
    };
    assert_eq!(find(rule()), files);
    let sql = rule().in_files("**/*.sql");
    assert_eq!(find(sql), ["a.sql", "migrations/b.sql"]);
    let two = rule().in_files("migrations").in_files("migrations/b.sql");
    assert_eq!(find(two), ["migrations/b.sql"], "only once");
    let most = rule().except_in("docs").except_in("a.sql");
    assert_eq!(find(most), ["migrations/b.sql"]);
}

/// Uses of each layer from each layer, as the path of the user and what it uses.
fn layer_uses(decision: Decision) -> Vec<String> {
    let all = "use crate::web::A; use crate::jobs::B; use crate::db::C;";
    let findings = check(decision)
        .file("src/lib.rs", &format!("mod web; mod jobs; mod db; {all}"))
        .file("src/web.rs", &format!("mod user; pub struct A; {all}"))
        .file("src/web/user.rs", "use crate::db::C;")
        .file("src/jobs.rs", &format!("pub struct B; {all}"))
        .file("src/db.rs", &format!("pub struct C; {all}"))
        .run();
    let uses = findings.iter();
    uses.map(|f| format!("{} {}", f.path(), f.code())).collect()
}

const LAYERS: [&str; 3] = ["crate::web", "crate::jobs", "crate::db"];

#[test]
fn layers_go_down() {
    let expected = [
        "src/db.rs crate::web::A",
        "src/db.rs crate::jobs::B",
        "src/jobs.rs crate::web::A",
    ];
    assert_eq!(layer_uses(rule().layers(LAYERS)), expected);
}

#[test]
fn strict_layers_cannot_skip_one() {
    let expected = [
        "src/db.rs crate::web::A",
        "src/db.rs crate::jobs::B",
        "src/jobs.rs crate::web::A",
        "src/web.rs crate::db::C",
        "src/web/user.rs crate::db::C",
    ];
    assert_eq!(layer_uses(rule().strict_layers(LAYERS)), expected);
}

#[test]
fn modules_inside_a_file_are_layers_too() {
    let code = "mod web { pub struct A; } mod db { use crate::web::A; }";
    let layers = rule().layers(["crate::web", "crate::db"]);
    assert_eq!(found(layers, code), ["crate::web::A"]);
}

#[test]
fn a_file_in_two_layers_counts_for_both() {
    let decision = rule().layers(["crate::web", "crate::db"]);
    let check = check(decision)
        .file("src/lib.rs", "mod web; mod db;")
        .file(
            "src/web.rs",
            "#[path = \"db/pool.rs\"] mod pool; pub struct A;",
        )
        .file("src/db.rs", "mod pool;")
        .file("src/db/pool.rs", "use crate::web::A;");
    check.finds(1);
}

#[test]
fn a_layer_can_pass_on_what_is_below_it() {
    let layers = rule().strict_layers(["crate::web", "crate::service", "crate::db"]);
    let code = "
        mod db { pub struct User; }
        mod service { pub use crate::db::User; }
        mod web { use crate::service::User; }";
    assert_eq!(found(layers, code), [""; 0]);
}

#[test]
fn a_prelude_does_not_hide_a_layer() {
    let layers = rule().layers(["crate::web", "crate::db"]);
    let code = "
        mod web { pub struct Page; }
        mod prelude { pub use crate::web::Page; }
        mod db { use crate::prelude::*; struct Row(Page); }";
    assert_eq!(found(layers, code), ["Page"]);
}

#[test]
fn a_library_can_be_a_layer() {
    let layers = rule().strict_layers(["crate::web", "crate::db", "sqlx"]);
    let code = "mod web { fn f() { sqlx::query(); } } mod db { fn f() { sqlx::query(); } }";
    assert_eq!(found(layers, code).len(), 1);
}

#[test]
fn some_functions_must_be_called() {
    let code = "
        fn check_permission() {}
        fn good() { check_permission(); }
        fn helper() { good(); }
        fn bad() { other(); }
        trait T { fn declared(); }";
    let expected = ["fn check_permission() {}", "fn bad() { other(); }"];
    assert_eq!(found(rule().must_call("check_permission"), code), expected);
}

#[test]
fn some_calls_need_another_one() {
    let code = "
        use glob::glob as search;
        fn escape(text: &str) -> String { text.into() }
        fn prepare(text: &str) -> String { escape(text) }
        fn good() { search(&escape(NAME)); }
        fn good_through_another() { let all = || search(&prepare(NAME)); }
        fn bad() { search(NAME); }
        static ALL: Paths = search(NAME);
        fn log() { warn!(NAME); }";
    let without = |name, other| found(rule().no_call_without(name, other), code);
    assert_eq!(without("glob::glob", "escape"), ["search(NAME)"; 2]);
    assert_eq!(without("glob::glob", "crate::escape"), ["search(NAME)"; 2]);
    assert_eq!(without("warn!", "escape"), ["warn!(NAME)"]);
}

/// An error of a check has to matter. To clean up, it is enough to try.
#[test]
fn a_call_can_need_one_that_fails() {
    let code = |line: &str| {
        format!(
            "fn other(x: X) -> Result<(), E> {{ go(x) }} fn work(x: X) {{}}
            fn helper(x: X) {{ let _ = other(x); }}
            fn late(x: X) -> Result<(), E> {{ look(x)?; other(x) }}
            fn f(x: X) -> Result<(), E> {{ {line} }}"
        )
    };
    for (line, is_fine) in [
        ("other(x)?; work(x); Ok(())", true),
        ("let _ = other(x); work(x); Ok(())", false),
        ("other(x).ok(); work(x); Ok(())", false),
        ("helper(x); work(x); Ok(())", false),
        ("work(x); other(x)", true),
        ("work(x); let _ = other(x); Ok(())", true),
        ("work(x); other(x).ok(); Ok(())", true),
        ("work(x); helper(x); Ok(())", true),
        ("work(x); late(x)", true),
        ("work(x); let _ = late(x); Ok(())", false),
        ("work(x); if x.old { let _ = other(x); } Ok(())", false),
        (
            "work(x); list.iter().for_each(|x| { let _ = other(x); }); Ok(())",
            true,
        ),
    ] {
        let found = found(
            rule().no_call_without("crate::work", "crate::other"),
            &code(line),
        );
        assert_eq!(found.is_empty(), is_fine, "{line}: {found:?}");
    }
    let functions = found(
        rule().must_call("crate::other"),
        &code("let _ = other(x); Ok(())"),
    );
    let functions: Vec<&str> = functions.iter().map(|code| &code[..8]).collect();
    assert_eq!(functions, ["fn other", "fn work(", "fn helpe", "fn f(x: "]);
}

/// Nobody can get around a rule with a `pub use`.
#[test]
fn a_function_that_must_be_called_is_the_real_one() {
    let code = "
        mod auth { pub fn check(name: &str) {} #[cfg(any())] pub use crate::log as check; }
        fn log(name: &str) {}
        fn good() { crate::auth::check(A); }
        fn bad() { log(A); }";
    let expected = rule().must_call("crate::auth::check");
    let bad = found(expected, code);
    assert!(!bad.iter().any(|code| code.contains("fn good")), "{bad:?}");
    assert!(bad.iter().any(|code| code.contains("fn bad")), "{bad:?}");
    let expected = rule().no_call_without("log", "crate::auth::check");
    assert_eq!(found(expected, code), ["log(A)"]);
}

#[test]
fn functions_have_a_longest_length() {
    let code = "#[test_attribute]\nfn three() {\n  a();\n}\nfn four() {\n  a();\n  b();\n}";
    let found = |lines| found(rule().max_function_lines(lines), code).len();
    assert_eq!([found(4), found(3), found(2)], [0, 1, 2]);
}

#[test]
fn names_have_to_fit() {
    let code = "struct UserHandler; enum State {} trait Handler {} type Alias = u8;
        fn get_user() {} fn user() {}";
    let types = found(rule().type_names("Handler$"), code);
    assert_eq!(types, ["enum State {}"]);
    let functions = found(rule().function_names("^(get|set)_"), code);
    assert_eq!(functions, ["fn user() {}"]);
}

#[test]
fn names_that_somebody_else_chose_are_fine() {
    let code = "fn main() {} extern \"C\" { fn puts(); }
        impl Display for A { fn fmt(&self) {} }
        trait Own { fn own(); }";
    let functions = found(rule().function_names("^get_"), code);
    assert_eq!(functions, ["fn own();"]);
}

#[test]
fn one_decision_can_have_several_checks() {
    let decision = rule().no_syntax(Syntax::Loop).no_syntax(Syntax::While);
    let code = "fn f() { loop {} while a() {} }";
    assert_eq!(found(decision, code), ["loop {}", "while a() {}"]);
}

#[test]
fn code_that_breaks_two_checks_is_reported_once() {
    let decision = rule().function_names("^get_").max_function_lines(1);
    assert_eq!(found(decision, "fn user() {\n}").len(), 1);
}

#[test]
fn a_folder_has_everything_in_it() {
    let code = "fn f() { loop {} }";
    let paths = [
        "src/lib.rs",
        "src/web.rs",
        "src/web/user.rs",
        "src/web/admin/user.rs",
        "src/web_old.rs",
        "src/website/a.rs",
        "lib/src/web/a.rs",
    ];
    let find = |decision: Decision| found_in(decision.no_syntax(Syntax::Loop), code, &paths);
    let web = &paths[1..4];
    assert_eq!(find(rule().in_files("src/web")), web);
    assert_eq!(find(rule().in_files("src/web/")), web);
    assert_eq!(find(rule().in_files("src/web/*.rs")), ["src/web/user.rs"]);
    assert_eq!(find(rule().in_files("**/web")).len(), 4);
    assert_eq!(find(rule().in_files("src/web*")).len(), 5);
    assert_eq!(find(rule().in_files("**")), paths);
    assert_eq!(find(rule().in_files("**/")), paths);
    let two = rule().in_files("src/lib.rs").in_files("src/website");
    assert_eq!(find(two), ["src/lib.rs", "src/website/a.rs"]);
    let most = rule().in_files("src").except_in("src/web*");
    assert_eq!(find(most), ["src/lib.rs"]);
    assert_eq!(find(rule().except_in("src")), ["lib/src/web/a.rs"]);
}

#[test]
fn test_code_only_counts_if_you_say_so() {
    let code = "#[cfg(test)] mod tests { fn f() { loop {} } }";
    let decision = || rule().no_syntax(Syntax::Loop);
    assert_eq!(found(decision(), code), [""; 0]);
    assert_eq!(found(decision().with_tests(), code), ["loop {}"]);
}

#[test]
#[should_panic(expected = "this decision checks nothing")]
fn a_decision_needs_a_check() {
    check(rule()).file("src/lib.rs", "").finds(0);
}

#[test]
#[should_panic(expected = "bad file pattern \"src/{a\"")]
fn a_broken_file_pattern_panics() {
    let _ = rule().in_files("src/{a");
}

#[test]
#[should_panic(expected = "leaves out every file")]
fn a_decision_for_no_file_panics() {
    let _ = rule().except_in("**");
}

#[test]
#[should_panic(expected = "bad regular expression")]
fn a_broken_name_pattern_panics() {
    let _ = rule().type_names("(");
}

#[test]
#[should_panic(expected = "bad regular expression")]
fn a_broken_text_pattern_panics() {
    let _ = rule().no_text("(");
}

#[test]
#[should_panic(expected = "one file or folder at a time")]
fn a_list_of_files_panics() {
    let _ = rule().in_files("src/a.rs, src/b.rs");
}

#[test]
#[should_panic(expected = "Write my_lib")]
fn a_name_with_a_dash_panics() {
    let _ = rule().no_use("tree-sitter");
}

#[test]
#[should_panic(expected = "at least two")]
fn one_layer_panics() {
    let _ = rule().layers(["crate::web"]);
}

#[test]
#[should_panic(expected = "crate::web::db is inside crate::web")]
fn a_layer_inside_another_panics() {
    let _ = rule().layers(["crate::web::db", "crate::web"]);
}

#[test]
#[should_panic(expected = "Start with crate::")]
fn a_name_that_depends_on_the_file_panics() {
    let _ = rule().no_use("super::db");
}

/// Each circle as its notes, such as `my_app::a uses my_app::b.`
fn loops(parent: &'static str, files: &[(&str, &str)]) -> Vec<Vec<String>> {
    let start = check(rule().no_module_loops(parent));
    let check = files
        .iter()
        .fold(start, |check, (path, code)| check.file(path, code));
    let notes = |finding: &zeroday::sdk::Finding| {
        let notes = finding.steps().iter().filter_map(|step| step.note());
        notes.map(|note| note.replace("my_app::", "")).collect()
    };
    check.run().iter().map(notes).collect()
}

#[test]
fn bans_modules_that_need_each_other() {
    let lib = "mod a; mod b; mod c { use crate::a::A; } pub struct Error;";
    let files = |a, b| [("src/lib.rs", lib), ("src/a.rs", a), ("src/b.rs", b)];
    let circle = [["a uses b.", "b uses a."]];
    for (a, b) in [
        ("use crate::b::B;", "use crate::a::A;"),
        ("fn f() { super::b::g(); }", "impl Show for crate::a::A {}"),
        (
            "use super::*; fn f() { b::g(); }",
            "pub fn g() {} mod deep { use crate::a::A; }",
        ),
    ] {
        assert_eq!(loops("crate", &files(a, b)), circle, "{a} {b}");
    }
    for (a, b) in [
        ("use crate::b::B; use crate::Error;", "use crate::Error;"),
        (
            "use crate::b::B;",
            "#[cfg(test)] mod tests { use crate::a::A; }",
        ),
        (
            "use crate::b::B;",
            "// crate::a\nfn f() { \"crate::a::A\"; other::a::A; }",
        ),
        ("use self::x::X; mod x { use super::Y; }", ""),
    ] {
        assert_eq!(loops("crate", &files(a, b)), [[""; 0]; 0], "{a} {b}");
    }
}

#[test]
fn finds_long_circles_and_those_deeper_inside() {
    let lib = "mod a { use crate::b::B; } mod b { use crate::c::C; } mod c { use crate::a::A; }";
    let long = [["a uses b.", "b uses c.", "c uses a."]];
    assert_eq!(loops("crate", &[("src/lib.rs", lib)]), long);

    let web = "mod x { use super::y::Y; } mod y { use crate::web::x::X; }";
    let files = [("src/lib.rs", "mod web;"), ("src/web.rs", web)];
    assert_eq!(loops("crate", &files), [[""; 0]; 0]);
    let circle = [["web::x uses web::y.", "web::y uses web::x."]];
    assert_eq!(loops("crate::web", &files), circle);
    assert_eq!(loops("my_app::web", &files), circle);
}

/// The circle starts in `a`, but what counts is that `b` is part of it.
#[test]
fn a_circle_counts_if_any_part_of_it_is_in_the_files() {
    use zeroday::rules::Adjust;

    let files = |rule: Box<dyn zeroday::sdk::Plugin>| {
        let check = check(rule)
            .file("src/lib.rs", "mod a; mod b;")
            .file("src/a.rs", "use crate::b::g; pub fn f() { g(); }")
            .file("src/b.rs", "use crate::a::f; pub fn g() { f(); }");
        let found = check.run();
        found
            .iter()
            .map(|f| f.path().to_owned())
            .collect::<Vec<_>>()
    };
    for circles in [|| rule().no_module_loops("crate"), || rule().no_recursion()] {
        assert_eq!(files(Box::new(circles())), ["src/a.rs"]);
        assert_eq!(
            files(Box::new(circles().in_files("src/b.rs"))),
            ["src/b.rs"]
        );
        let except = Adjust::except_in(circles(), "src/a.rs");
        assert_eq!(files(Box::new(except)), ["src/b.rs"]);
    }
}

/// `a` never names `c`, so it does not matter where `B` comes from.
#[test]
fn a_pub_use_is_a_use_of_the_module_that_has_it() {
    let lib =
        "mod a { use crate::b::C; } mod b { pub use crate::c::C; } mod c { use crate::a::A; }";
    let expected = [["a uses b.", "b uses c.", "c uses a."]];
    assert_eq!(loops("crate", &[("src/lib.rs", lib)]), expected);
}

/// `crate::Pool` says nothing about `db`, but that is where it comes from.
#[test]
fn a_pub_use_in_the_parent_does_not_hide_a_circle() {
    let circle = [["db uses web.", "web uses db."]];
    for (lib, web) in [
        ("pub use db::Pool;", "use crate::Pool;"),
        ("use db::*;", "use super::*; fn f(pool: Pool) {}"),
    ] {
        let lib = format!("pub mod db; pub mod web; {lib}");
        let web = format!("{web} pub fn title() {{}}");
        let db = "pub struct Pool; fn f() { crate::web::title(); }";
        let files = [
            ("src/lib.rs", &*lib),
            ("src/db.rs", db),
            ("src/web.rs", &web),
        ];
        assert_eq!(loops("crate", &files), circle, "{lib}");
    }
}

#[test]
fn a_circle_in_the_library_and_the_program_is_reported_once() {
    let mods = "mod db; mod web;";
    let files = [
        ("src/lib.rs", mods),
        ("src/main.rs", mods),
        ("src/db.rs", "use crate::web::W; pub struct D;"),
        ("src/web.rs", "use crate::db::D; pub struct W;"),
    ];
    assert_eq!(loops("crate", &files).len(), 1);
}

#[test]
fn limits_of_a_rule_can_change() {
    use zeroday::rules::{Adjust, SqlInjection, Unwrap, with_limits};
    use zeroday::sdk::{Limits, Plugin};

    let rule = SqlInjection.with_limits(|limits| limits.max_steps(80));
    let rule = rule
        .in_files("src")
        .with_limits(|limits| limits.dismiss_at(0.9));
    let new = Limits::new().max_steps(80).dismiss_at(0.9);
    assert_eq!(rule.limits(), new);
    let rules = with_limits(
        |limits| limits.max_functions(5),
        zeroday::plugins![rule, Unwrap],
    );
    assert_eq!(rules[0].limits(), new.max_functions(5));
    assert_eq!(rules[1].limits(), Limits::new().max_functions(5));
}

#[test]
fn the_message_of_a_rule_can_change() {
    use zeroday::rules::{Adjust, SqlInjection, Unwrap};

    let messages = |rule: Box<dyn zeroday::sdk::Plugin>| {
        let code = "fn f(Query(p): Query<P>) { x.unwrap(); sqlx::query(&p.name); }";
        let found = check(rule).file("src/lib.rs", code).run();
        let messages = found.iter().map(|f| f.message().to_owned());
        messages.collect::<Vec<_>>()
    };
    let unwrap = || Unwrap.with_message("use expect").in_files("src");
    assert_eq!(messages(Box::new(unwrap())), ["use expect"]);
    let sql = SqlInjection.in_files("src").with_message("use bind");
    assert_eq!(messages(Box::new(sql)), ["use bind"]);
    // The last one wins, also around a rule that was changed before.
    let again = unwrap().with_message("use ?");
    assert_eq!(messages(Box::new(again)), ["use ?"]);
    let around = Adjust::with_message(unwrap(), "use ok_or");
    assert_eq!(messages(Box::new(around)), ["use ok_or"]);
}

#[test]
fn rules_can_be_for_some_files_only() {
    use zeroday::rules::{Adjust, SqlInjection, Unwrap, leave_out};

    let run = |rule: Box<dyn zeroday::sdk::Plugin>| {
        let code = "fn f() { x.unwrap(); }";
        let files = ["src/a.rs", "src/gen/b.rs", "src/web/c.rs"].iter();
        let check = files.fold(check(rule), |check, path| check.file(path, code));
        let found = check.run();
        found
            .iter()
            .map(|f| f.path().to_owned())
            .collect::<Vec<_>>()
    };
    let only = Unwrap.in_files("src/gen").in_files("src/web");
    assert_eq!(run(Box::new(only)), ["src/gen/b.rs", "src/web/c.rs"]);
    let except = Unwrap.in_files("src").except_in("src/gen");
    assert_eq!(run(Box::new(except)), ["src/a.rs", "src/web/c.rs"]);
    let rules = zeroday::plugins![Unwrap.in_files("src/{gen,web}")];
    let mut rules = leave_out("src/gen", rules);
    assert_eq!(run(rules.remove(0)), ["src/web/c.rs"]);

    // Its examples are not in there, and that is fine.
    check(SqlInjection.in_files("src/web")).examples_fit();
}
