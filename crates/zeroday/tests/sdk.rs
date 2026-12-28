//! Checks every method a rule can use.

use zeroday::check;
use zeroday::sdk::{Code, FileCx, Finding, Findings, Kind, Plugin, TextHit};

/// A rule made from a function, which runs on `src/lib.rs`.
struct Rule<F>(F);

impl<F: Fn(FileCx, &mut Findings) + Send + Sync> Plugin for Rule<F> {
    fn id(&self) -> &'static str {
        "rule"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        if cx.path() == "src/lib.rs" {
            (self.0)(*cx, out);
        }
    }
}

fn run(
    files: &[(&str, &str)],
    rule: impl Fn(FileCx, &mut Findings) + Send + Sync + 'static,
) -> Vec<Finding> {
    let add = |check: zeroday::Check, (path, text): &(&str, &str)| check.file(path, text);
    files.iter().fold(check(Rule(rule)), add).run()
}

/// Everything that `find` gives for `src/lib.rs`, as text.
fn found(
    code: &str,
    find: impl for<'a> Fn(FileCx<'a>) -> Vec<Code<'a>> + Send + Sync + 'static,
) -> Vec<String> {
    let rule = move |cx: FileCx, out: &mut Findings| {
        for code in find(cx) {
            out.report(code, "");
        }
    };
    let findings = run(&[("src/lib.rs", code)], rule);
    findings.iter().map(|f| f.code().to_owned()).collect()
}

/// What `look` says about each function in `src/lib.rs`.
fn functions(
    code: &str,
    look: impl for<'a> Fn(Code<'a>) -> String + Send + Sync + 'static,
) -> Vec<String> {
    let rule = move |cx: FileCx, out: &mut Findings| {
        for function in cx.functions() {
            out.report(function, look(function));
        }
    };
    let findings = run(&[("src/lib.rs", code)], rule);
    findings.iter().map(|f| f.message().to_owned()).collect()
}

#[test]
fn calls_match_the_end_of_the_name() {
    let code = "
        use sqlx::query as q;
        struct Store;
        impl Store { fn clean(&self) { self.clean(); } }
        fn f(s: &Store, x: X) { q(1); sqlx::my_query(2); s.clean(); x.clean(); }";
    assert_eq!(found(code, |cx| cx.calls("query")), ["q(1)"]);
    assert_eq!(found(code, |cx| cx.calls("sqlx::query")), ["q(1)"]);
    let clean = ["self.clean()", "s.clean()"];
    assert_eq!(found(code, |cx| cx.calls("Store::clean")), clean);
    assert_eq!(found(code, |cx| cx.calls("crate::Store::clean")), clean);
    let all = found(code, |cx| cx.method_calls("clean"));
    assert_eq!(all, ["self.clean()", "s.clean()", "x.clean()"]);
}

#[test]
fn macros_are_found_by_name() {
    let code = "use log::info as say; fn f() { say!(\"a\"); println!(\"b\"); info(1); }";
    assert_eq!(found(code, |cx| cx.macros("log::info")), ["say!(\"a\")"]);
    assert_eq!(found(code, |cx| cx.macros("println")), ["println!(\"b\")"]);
}

#[test]
fn a_use_is_reported_where_the_name_is_written() {
    let uses = |code: &str| found(code, |cx| cx.uses_of("stripe"));
    assert_eq!(
        uses("use stripe::Charge; fn f(c: Charge) { Charge::new(1); }"),
        ["stripe::Charge"]
    );
    assert_eq!(
        uses("fn f(c: stripe::Charge) { stripe::pay(1); }"),
        ["stripe::Charge", "stripe::pay"]
    );
    let star = "use stripe::*; fn f(a: String, b: Option<u8>) { Some(1); println!(\"a\"); pay(); }";
    assert_eq!(uses(star), ["stripe::*"]);
    assert_eq!(uses("fn f() { stripe_mock::pay(1); }"), [""; 0]);

    let own = "use crate::db::*; mod db { pub fn load() {} } fn f() { load(); db::load(); }";
    let found = found(own, |cx| cx.uses_of("crate::db"));
    assert_eq!(found, ["crate::db::*", "db::load"]);
}

#[test]
fn types_and_functions_are_listed() {
    let code = "struct A; enum B {} trait C { fn c(); } type D = u8; fn d() {}";
    let types = found(code, |cx| cx.types());
    assert_eq!(types, ["struct A;", "enum B {}", "trait C { fn c(); }"]);
    assert_eq!(functions(code, |f| f.name().to_owned()), ["c", "d"]);
}

#[test]
fn code_knows_what_is_around_it() {
    let code = "impl S {\n  fn f() {\n    list.map(|x| x.unwrap());\n  }\n}";
    let functions = found(code, |cx| {
        let calls = cx.method_calls("unwrap").into_iter();
        calls.filter_map(Code::function).collect()
    });
    assert_eq!(functions.len(), 1);
    let lines = functions_lines(code);
    assert_eq!(lines, ["2 3"]);
    let same = found(code, |cx| {
        let call = cx.method_calls("unwrap")[0];
        let again = cx.find(|code| code == call);
        assert_ne!(call.parent(), Some(call));
        assert_eq!(call.around().last(), Some(cx.code()));
        again
    });
    assert_eq!(same, ["x.unwrap()"]);
}

fn functions_lines(code: &str) -> Vec<String> {
    functions(code, |f| format!("{} {}", f.line(), f.line_count()))
}

#[test]
fn everything_with_a_name_gives_it() {
    let code = "use a::b as c; #[derive(Debug)] struct S { x: u8 } fn f(p: P) { c(1); d!(2); p.e(); S { x: 1 }; p; }";
    let names = |wanted: fn(&Kind) -> bool| {
        let rule = move |cx: FileCx, out: &mut Findings| {
            for code in cx.find(|code| wanted(code.kind())) {
                out.report(code, format!("{} {:?}", code.name(), code.full_names()));
            }
        };
        let findings = run(&[("src/lib.rs", code)], rule);
        findings
            .iter()
            .map(|f| f.message().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(|k| matches!(k, Kind::Call { .. })), ["c [\"a::b\"]"]);
    assert_eq!(names(|k| matches!(k, Kind::Macro { .. })), ["d [\"d\"]"]);
    assert_eq!(
        names(|k| matches!(k, Kind::New { .. })),
        ["S [\"my_app::S\"]"]
    );
    assert_eq!(
        names(|k| matches!(k, Kind::TypeDef { .. })),
        ["S [\"my_app::S\"]"]
    );
    assert_eq!(
        names(|k| matches!(k, Kind::Attribute { .. })),
        ["derive [\"derive\"]"]
    );
    assert_eq!(
        names(|k| matches!(k, Kind::MethodCall { .. })),
        ["e [\"P::e\"]"]
    );
    assert_eq!(names(|k| matches!(k, Kind::Field { .. })), [""; 0]);
}

#[test]
fn words_and_attributes_before_a_function_are_known() {
    let code = "#[inline] #[doc(hidden)] pub async fn a() {} pub(crate) unsafe fn b() {}";
    let look = |f: Code| {
        let attributes: Vec<_> = f.attributes().iter().map(|a| a.name()).collect();
        let args = f.attributes().iter().map(|a| a.args().len()).sum::<usize>();
        let words = (f.is_public(), f.is_async(), f.is_unsafe());
        format!("{attributes:?} {args} {words:?}")
    };
    assert_eq!(
        functions(code, look),
        [
            "[\"inline\", \"doc\"] 1 (true, true, false)",
            "[] 0 (false, false, true)",
        ]
    );
}

#[test]
fn calls_lead_to_functions() {
    let files = [
        (
            "src/lib.rs",
            "mod auth; use auth::check as c; fn a(u: User) { b(u); } fn b(u: User) { c(u); } fn d() { sqlx::query(1); }",
        ),
        (
            "src/auth.rs",
            "pub struct User; pub fn check(u: User) { u.check_permission(); }",
        ),
    ];
    let findings = run(&files, |cx, out| {
        for function in cx.functions() {
            let project = cx.project();
            if let Some(route) = project.route_to(function, "check_permission") {
                assert!(project.reaches(function, "check_permission"));
                out.report(function, "").route(&route);
            }
        }
        for call in cx.find(|code| matches!(code.kind(), Kind::Call { .. })) {
            for target in call.targets() {
                out.report(target, "a target");
            }
        }
    });
    let routes: Vec<Vec<&str>> = findings
        .iter()
        .map(|f| f.steps().iter().map(|step| step.code()).collect())
        .collect();
    assert_eq!(routes[0], ["b(u)", "c(u)", "u.check_permission()"]);
    assert_eq!(routes[1], ["c(u)", "u.check_permission()"]);
    let last = findings.last().unwrap();
    assert_eq!((last.path(), last.function()), ("src/auth.rs", "check"));
}

#[test]
#[should_panic(expected = "this is not a function")]
fn only_functions_lead_somewhere() {
    found("fn f() {}", |cx| {
        cx.project().reaches(cx.code(), "a");
        Vec::new()
    });
}

#[test]
fn text_is_found_in_any_file() {
    let files = [
        (
            "src/lib.rs",
            "// TODO\n#[cfg(test)] mod tests { /* TODO */ }\nfn f() { /* TODO: é */ }",
        ),
        ("a/one.sql", "DROP TABLE a;\n  DROP   TABLE a;"),
        ("a/b/two.sql", "DROP TABLE b;"),
        ("three.toml", ""),
    ];
    let find = |files_wanted: &'static str, pattern: &'static str| {
        let findings = run(&files, move |cx, out| {
            for hit in cx.project().find_text(files_wanted, pattern) {
                out.report(hit, "");
            }
        });
        let show = |f: &Finding| format!("{}:{} {}", f.path(), f.line(), f.function());
        findings.iter().map(show).collect::<Vec<_>>()
    };
    let drops = ["a/one.sql:1 ", "a/one.sql:2 "];
    assert_eq!(find("a/*.sql", r"DROP\s+TABLE"), drops);
    assert_eq!(find("**/*.sql", "DROP TABLE").len(), 2);
    assert_eq!(find("*.{sql,toml}", "").len(), 1);
    assert_eq!(find("**/*.rs", "TODO"), ["src/lib.rs:1 ", "src/lib.rs:3 f"]);
    assert_eq!(find("a/*.sql", "(?m)^DROP").len(), 1);
}

#[test]
fn comments_are_listed() {
    let findings = run(
        &[(
            "src/lib.rs",
            "//! a\nfn f() {\n  // b\n  // c\n  \"// d\"; }",
        )],
        |cx, out| {
            for comment in cx.comments() {
                let text = comment.text().to_owned();
                out.report(comment, text);
            }
        },
    );
    let texts: Vec<_> = findings
        .iter()
        .map(|f| (f.message(), f.line(), f.function()))
        .collect();
    assert_eq!(
        texts,
        [("//! a", 1, ""), ("// b", 3, "f"), ("// c", 4, "f")]
    );
}

#[test]
fn the_same_text_on_another_line_has_another_signature() {
    let signatures = |text: &str| -> Vec<String> {
        let findings = run(&[("src/lib.rs", ""), ("a.sql", text)], |cx, out| {
            let hits: Vec<TextHit> = cx.project().find_text("*.sql", "DROP");
            hits.into_iter().for_each(|hit| {
                out.report(hit, "");
            });
        });
        findings.iter().map(|f| f.signature().to_owned()).collect()
    };
    assert_eq!(signatures("DROP  a;\nDROP b;"), ["DROP a;", "DROP b;"]);
}

#[test]
fn questions_keep_what_the_answer_means() {
    let findings = run(&[("src/lib.rs", "fn f() {}")], |cx, out| {
        out.report(cx.code(), "")
            .dismiss_if_yes("a", "Is it fine?")
            .dismiss_if_no("b", "Is it bad?");
    });
    let questions = findings[0].questions().iter();
    let questions: Vec<_> = questions.map(|q| (q.name(), q.safe_answer())).collect();
    assert_eq!(questions, [("a", true), ("b", false)]);
}

mod the_check_itself {
    use super::*;

    fn unwraps() -> zeroday::Check {
        check(zeroday::rules::Unwrap).file("src/lib.rs", "fn f() { a.unwrap(); b.unwrap(); }")
    }

    #[test]
    #[should_panic(expected = "expected 3 findings, got 2:\n  src/lib.rs:1")]
    fn fails_if_there_are_fewer() {
        unwraps().finds(3);
    }

    #[test]
    #[should_panic(expected = "expected 1 findings, got 2")]
    fn fails_if_there_are_more() {
        unwraps().finds(1);
    }

    #[test]
    #[should_panic(expected = "src/b.rs: could not read line 1")]
    fn fails_if_the_code_is_broken() {
        unwraps().file("src/b.rs", "fn (").finds(2);
    }

    #[test]
    #[should_panic(expected = "Cargo.toml is not valid")]
    fn fails_if_the_manifest_is_broken() {
        unwraps().file("Cargo.toml", "[").finds(2);
    }

    #[test]
    fn reads_the_name_of_the_package() {
        let name = |manifest: &str| {
            let files = [("src/lib.rs", "fn f() {}"), ("Cargo.toml", manifest)];
            let findings = run(&files, |cx, out| {
                out.report(cx.code(), cx.functions()[0].full_names().concat());
            });
            findings[0].message().to_owned()
        };
        assert_eq!(name("[package]\nname = \"a-b\""), "a_b::f");
        assert_eq!(name("[workspace]"), "my_app::f");
    }
}
