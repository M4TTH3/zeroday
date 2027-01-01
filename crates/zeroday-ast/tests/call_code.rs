//! What a piece of code calls.

use zeroday_ast::{Callable, NodeId, Tree};

/// Each call in some code, as `what name(receiver | args) types`.
fn calls(code: &str) -> Vec<String> {
    let tree = zeroday_rust::read(format!("fn f() {{ {code}; }}"));
    let text = |tree: &Tree, id: NodeId| tree.text(tree.node(id).span).to_owned();
    let all = |tree: &Tree, ids: &[NodeId]| {
        let all: Vec<String> = ids.iter().map(|&id| text(tree, id)).collect();
        all.join(", ")
    };
    let found = tree.nodes().filter_map(|id| {
        let call = tree.call(id)?;
        let name = tree.last_name(id).unwrap_or("-");
        let receiver = call.receiver.map_or(String::new(), |id| text(&tree, id));
        let (args, types) = (all(&tree, call.args), all(&tree, call.types));
        Some(format!(
            "{:?} {name}({receiver} | {args}) {types}",
            call.what
        ))
    });
    let mut found: Vec<String> = found.collect();
    found.sort();
    found
}

#[test]
fn a_function_a_method_and_a_macro() {
    assert_eq!(calls("db::load(a, b)"), ["Function load( | a, b) "]);
    assert_eq!(calls("list.get::<User>(a)"), ["Method get(list | a) User"]);
    assert_eq!(calls("log::info!(a, b)"), ["Macro info( | a, b) "]);
}

#[test]
fn a_call_in_another_one() {
    assert_eq!(
        calls("load(a).name(b)"),
        ["Function load( | a) ", "Method name(load(a) | b) "]
    );
}

#[test]
fn what_is_called_can_have_no_name() {
    assert_eq!(calls("(self.run)(a)"), ["Function run( | a) "]);
    assert_eq!(calls("all[0](a)"), ["Function -( | a) "]);
}

#[test]
fn other_code_calls_nothing() {
    assert!(calls("let a = &b.c + d[0]").is_empty());
}

#[test]
fn only_one_of_these_is_it() {
    let tree = zeroday_rust::read("fn f() { a(); b.c(); d!(); }".to_owned());
    let found = tree.nodes().filter_map(|id| tree.call(id));
    for call in found {
        let is = [call.is_function(), call.is_method(), call.is_macro()];
        let expected = [Callable::Function, Callable::Method, Callable::Macro];
        assert_eq!(is, expected.map(|what| what == call.what));
    }
}
