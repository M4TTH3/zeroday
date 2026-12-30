//! `outline`, which shows some code the way a rule sees it.

use crate::support::{Scan, SystemTest};

fn outline<'a>(test: &'a SystemTest, code: &str) -> Scan<'a> {
    let mut command = test.zeroday("outline");
    test.run(command.arg(code))
}

#[test]
fn code_is_shown_as_a_tree() {
    let test = SystemTest::new();
    for (code, expected) in [
        ("text[..200]", "Index(Path text, range(200))\n"),
        ("f(x); // why", "Call(Path f, Path x)\n"),
        ("let a = 1; a?", "Let(Binding a, 1)\nOrReturn(Path a)\n"),
        (
            "fn f() { g() } struct A;",
            "Function f(Block(Call(Path g)))\nTypeDef A\n",
        ),
        ("-1", "Unary(1)\n"),
    ] {
        let result = outline(&test, code);
        assert_eq!((&*result.stdout, result.exit_code), (expected, 0), "{code}");
    }
}

#[test]
fn a_line_of_a_file_can_be_shown() {
    let code = "use a::b;\nfn f() {\n    let x = p\n        .name;\n    b(x)\n    ; c(); d();\n}\n";
    let test = SystemTest::new().file("src/main.rs", code);
    let path = test.repo().join("src/main.rs");
    let show = |line: &str| outline(&test, &format!("{}{line}", path.display())).stdout;
    let all = "Import a::b\nFunction f(Block(Let(Binding x, Field name(Path p)), Call(Path b, Path x), Call(Path c), Call(Path d)))\n";
    assert_eq!(show(""), all);
    assert_eq!(show(":1"), "Import a::b\n");
    assert_eq!(show(":3"), "Let(Binding x, Field name(Path p))\n");
    assert_eq!(show(":4"), "Field name(Path p)\n");
    assert_eq!(show(":5"), "Call(Path b, Path x)\n");
    assert_eq!(show(":6"), "Call(Path c)\nCall(Path d)\n");
}

#[test]
fn code_that_cannot_be_read_is_an_error_or_a_warning() {
    let test = SystemTest::new().file("a.rs", "fn f() {}\n\n");
    let half = outline(&test, "let x = ;");
    assert!(
        half.stdout.contains("Warning: could not read line 1"),
        "{}",
        half.stdout
    );
    let path = test.repo().join("a.rs");
    for (line, expected) in [(":2", "line 2 has no code"), (":9", "line 9 has no code")] {
        let result = outline(&test, &format!("{}{line}", path.display()));
        assert_eq!(result.exit_code, 2);
        assert!(result.stderr.contains(expected), "{}", result.stderr);
    }
    let missing = outline(&test, "src/nothing.rs:1");
    assert_eq!(missing.exit_code, 2);
    assert!(
        missing.stderr.contains("cannot open src/nothing.rs"),
        "{}",
        missing.stderr
    );
}
