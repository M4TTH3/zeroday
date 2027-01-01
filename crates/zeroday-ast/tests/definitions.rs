//! What somebody wrote down about a function or a type.

use zeroday_ast::{Kind, Lent, NodeId, Tree};

fn text(tree: &Tree, id: NodeId) -> &str {
    tree.text(tree.node(id).span)
}

/// The first node that a question has an answer for.
fn first<T>(tree: &Tree, question: impl Fn(NodeId) -> Option<T>) -> Option<T> {
    tree.nodes().find_map(question)
}

/// How the first input of a function is lent.
fn lent(input: &str) -> Lent {
    let tree = zeroday_rust::read(format!("impl A {{ fn f({input}) {{}} }}"));
    first(&tree, |id| tree.input(id)).unwrap().lent
}

#[test]
fn what_a_function_can_do_with_an_input() {
    for (input, expected) in [
        ("name: String", Lent::Own),
        ("mut name: String", Lent::Own),
        ("name: Option<&str>", Lent::Own),
        // Nobody knows what the `T` is.
        ("name: T", Lent::Own),
        ("name: impl AsRef<str>", Lent::Own),
        ("name: &str", Lent::ToRead),
        ("name: &'a str", Lent::ToRead),
        ("name: &mut String", Lent::ToWrite),
        ("name: &'a mut String", Lent::ToWrite),
        ("(a, b): &mut (u8, u8)", Lent::ToWrite),
        ("name: Option<&mut String>", Lent::Unknown),
    ] {
        assert_eq!(lent(input), expected, "{input}");
    }
}

#[test]
fn how_a_method_gets_its_value() {
    for (input, expected) in [
        ("self", Lent::Own),
        ("mut self", Lent::Own),
        ("&self", Lent::ToRead),
        ("&'a self", Lent::ToRead),
        ("&mut self", Lent::ToWrite),
        ("&'a mut self", Lent::ToWrite),
        ("self: Box<Self>", Lent::Own),
        ("self: &Self", Lent::ToRead),
        ("self: &mut Self", Lent::ToWrite),
        ("self: Pin<&mut Self>", Lent::Unknown),
    ] {
        assert_eq!(lent(input), expected, "{input}");
    }
}

#[test]
fn a_closure_does_not_have_to_say_it() {
    for (code, expected) in [
        ("|a| a", Lent::Unknown),
        ("|&a| a", Lent::Unknown),
        ("|a: u8| a", Lent::Own),
        ("|a: &mut u8| a", Lent::ToWrite),
    ] {
        let tree = zeroday_rust::read(format!("fn f() {{ {code}; }}"));
        let input = first(&tree, |id| tree.input(id)).unwrap();
        assert_eq!(input.lent, expected, "{code}");
    }
}

/// The inputs, the result and the body of the last function or closure.
fn parts_of_function(code: &str) -> (Vec<String>, Option<String>, Option<String>) {
    let tree = zeroday_rust::read(code.to_owned());
    let is_one = |id: &NodeId| {
        let kind = tree.kind(*id);
        matches!(kind, Kind::Function { .. } | Kind::Closure { .. })
    };
    let last = tree.nodes().filter(is_one).last().unwrap();
    let text = |id: NodeId| text(&tree, id).to_owned();
    let inputs = tree.inputs(last).iter().map(|&id| text(id));
    (
        inputs.collect(),
        tree.result(last).map(text),
        tree.body(last).map(text),
    )
}

#[test]
fn what_a_function_says() {
    let (inputs, result, body) = parts_of_function("fn f(&self, a: u8) -> u8 { a }");
    assert_eq!(inputs, ["&self", "a: u8"]);
    assert_eq!(result.as_deref(), Some("u8"));
    assert_eq!(body.as_deref(), Some("{ a }"));

    let (inputs, result, body) = parts_of_function("const F: F = |a| a + 1;");
    assert_eq!(inputs, ["a"]);
    assert_eq!(result, None);
    assert_eq!(body.as_deref(), Some("a + 1"));

    let (inputs, _, body) = parts_of_function("trait A { fn f(); }");
    assert!(inputs.is_empty());
    assert_eq!(body, None);
}

#[test]
fn what_a_type_has() {
    for (code, expected) in [
        ("struct A { b: u8, c: u8 }", &["b: u8", "c: u8"][..]),
        ("struct A(u8, Text);", &["u8", "Text"]),
        ("struct A;", &[]),
        ("enum A { B, C(u8) }", &["B", "C(u8)"]),
    ] {
        let tree = zeroday_rust::read(code.to_owned());
        let parts = first(&tree, |id| tree.parts(id).filter(|_| is_type(&tree, id)));
        let parts = parts.unwrap().iter().map(|&id| text(&tree, id));
        assert_eq!(parts.collect::<Vec<_>>(), expected, "{code}");
    }
}

fn is_type(tree: &Tree, id: NodeId) -> bool {
    matches!(tree.kind(id), Kind::TypeDef { .. })
}

#[test]
fn what_another_name_stands_for() {
    let other = |code: &str| {
        let tree = zeroday_rust::read(code.to_owned());
        first(&tree, |id| tree.aliased_type(id)).map(|id| text(&tree, id).to_owned())
    };
    assert_eq!(
        other("type Users = Vec<User>;").as_deref(),
        Some("Vec<User>")
    );
    assert_eq!(other("struct Users(Vec<User>);"), None);
}

#[test]
fn other_code_has_nothing_of_this() {
    let tree = zeroday_rust::read("const A: u8 = 1;".to_owned());
    for id in tree.nodes() {
        assert!(tree.inputs(id).is_empty());
        assert!(tree.input(id).is_none());
        assert!(tree.result(id).is_none() && tree.body(id).is_none());
        assert!(tree.parts(id).is_none() && tree.aliased_type(id).is_none());
    }
}
