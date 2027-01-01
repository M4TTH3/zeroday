//! What some code takes its value from.

use zeroday_ast::{Kind, Through};

/// What is behind the value of `let it = CODE`, and how it takes it. `None` if there is nothing.
fn behind(code: &str) -> Option<(String, String)> {
    let tree = zeroday_rust::read(format!("async fn f() {{ let it = {code}; }}"));
    let value = tree.nodes().find_map(|id| match *tree.kind(id) {
        Kind::Let { value, .. } => value,
        _ => None,
    });
    let (node, through) = tree.behind(value.unwrap())?;
    let text = |span| tree.text(span).to_owned();
    let how = match through {
        Through::Sign(sign) => text(sign),
        Through::Field(name) => format!("field {}", text(name)),
        Through::Item(index) => format!("item {}", text(tree.node(index).span)),
        other => format!("{other:?}"),
    };
    Some((text(tree.node(node).span), how))
}

#[test]
fn code_that_takes_it_from_another_one() {
    for (code, value, how) in [
        ("&user", "user", "Ref { is_mutable: false }"),
        ("&mut user", "user", "Ref { is_mutable: true }"),
        ("*user", "user", "*"),
        ("!is_open", "is_open", "!"),
        ("-size", "size", "-"),
        ("size as u8", "size", "Cast"),
        ("load().await", "load()", "Await"),
        ("load()?", "load()", "OrLeave"),
        ("user.name", "user", "field name"),
        ("pair.0", "pair", "field 0"),
        ("users[at]", "users", "item at"),
    ] {
        let expected = Some((value.to_owned(), how.to_owned()));
        assert_eq!(behind(code), expected, "{code}");
    }
}

#[test]
fn only_one_step_back() {
    let (value, how) = behind("&user.name?").unwrap();
    assert_eq!(
        (&*value, &*how),
        ("user.name?", "Ref { is_mutable: false }")
    );
}

#[test]
fn a_block_can_have_more_in_it() {
    for (code, is_alone) in [
        ("{ user }", true),
        ("{ log(); user }", false),
        ("'a: { user }", false),
    ] {
        let expected = format!("Block {{ is_alone: {is_alone} }}");
        assert_eq!(behind(code), Some(("user".to_owned(), expected)), "{code}");
    }
}

#[test]
fn code_with_a_value_of_its_own() {
    for code in [
        "user",
        "1",
        "[a, b]",
        "(a, b)",
        "a + b",
        "|a| a",
        "User { name }",
        "load(a)",
        "user.name()",
        "format!(\"{a}\")",
        "{ log(); }",
        "if a { b } else { c }",
    ] {
        assert_eq!(behind(code), None, "{code}");
    }
}

#[test]
fn code_without_its_reference() {
    for (code, expected) in [
        ("&user", "user"),
        ("&mut user", "user"),
        ("user", "user"),
        ("*user", "*user"),
        ("&&user", "&user"),
    ] {
        let tree = zeroday_rust::read(format!("fn f() {{ let it = {code}; }}"));
        let value = tree.nodes().find_map(|id| match *tree.kind(id) {
            Kind::Let { value, .. } => value,
            _ => None,
        });
        let found = tree.node(tree.without_ref(value.unwrap())).span;
        assert_eq!(tree.text(found), expected, "{code}");
    }
}
