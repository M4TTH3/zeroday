//! What a rule can ask about the way that data takes.

use zeroday::check;
use zeroday::sdk::{Findings, Plugin, ProjectCx, Taint, call};

/// Reports every route from `read()` or `load()` to `show(..)`: where it starts, its first and
/// its last step, and how many steps are a guess.
struct Routes;

impl Plugin for Routes {
    fn id(&self) -> &'static str {
        "routes"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let taint = Taint::new()
            .source(call("read"))
            .source(call("load"))
            .sink(call("show").arg(0))
            .every_source();
        for route in cx.taint(taint) {
            let ends = [route.source(), route.first(), route.sink()].map(|code| code.text());
            out.report(route.sink(), format!("{ends:?} {}", route.guesses()));
        }
    }
}

#[track_caller]
fn routes(code: &str, expected: &[(&str, &str, &str, usize)]) {
    let found = check(Routes).file("src/lib.rs", code).run().into_iter();
    let found: Vec<String> = found.map(|one| one.message().to_owned()).collect();
    let expected = expected.iter();
    let expected: Vec<String> = expected
        .map(|&(source, first, last, guesses)| format!("{:?} {guesses}", [source, first, last]))
        .collect();
    assert_eq!(found, expected, "{code}");
}

#[test]
fn a_route_says_exactly_where_it_starts() {
    routes(
        "fn f() { let name = read(); show(name); }",
        &[("read()", "let name = read();", "show(name)", 0)],
    );
    routes(
        "fn f() { show(read()); }",
        &[("read()", "show(read())", "show(read())", 0)],
    );
    routes(
        "fn f() { let name = read() + load(); show(name); }",
        &[
            ("read()", "let name = read() + load();", "show(name)", 0),
            ("load()", "let name = read() + load();", "show(name)", 0),
        ],
    );
}

#[test]
fn a_route_says_how_much_is_a_guess() {
    let one = "fn f() { let name = read(); let name = lib::clean(name); show(name); }";
    let two = "fn f() { let name = read(); let name = lib::clean(name); let name = lib::cut(name); show(name); }";
    let known = "fn f() { let name = read(); let name = clean(name); show(name); }
        fn clean(name: String) -> String { name }";
    for (code, guesses) in [(one, 1), (two, 2), (known, 0)] {
        routes(
            code,
            &[("read()", "let name = read();", "show(name)", guesses)],
        );
    }
}
