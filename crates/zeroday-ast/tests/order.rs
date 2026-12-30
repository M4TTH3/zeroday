//! Checks in which order code can run. The code comes from the Rust reader.

use zeroday_ast::{ExitKind, FileId, Kind, NodeId, Order, Place, Project, Tree};

/// The first call or macro with this name.
fn find(tree: &Tree, name: &str) -> NodeId {
    let mut nodes = tree.nodes();
    nodes.find(|&id| calls(tree, id) == Some(name)).unwrap()
}

/// The name of a call or macro.
fn calls(tree: &Tree, id: NodeId) -> Option<&str> {
    match tree.kind(id) {
        Kind::Call { .. } | Kind::Macro { .. } | Kind::MethodCall { .. } => {
            let name = tree.kind(tree.name_node(id)).name()?;
            Some(tree.text(name))
        }
        _ => None,
    }
}

fn function(tree: &Tree) -> NodeId {
    let mut nodes = tree.nodes();
    let is_function = |&id: &NodeId| matches!(tree.kind(id), Kind::Function { .. });
    nodes.find(is_function).unwrap()
}

/// Some code in a file of its own, and its number.
fn project(code: String) -> (Project, FileId) {
    let tree = zeroday_rust::read(code);
    let project = Project::new(vec![("src/lib.rs".to_owned(), tree)], Vec::new());
    let file = project.find("src/lib.rs").unwrap();
    (project, file)
}

/// The calls on some ways, from top to bottom.
fn shown(tree: &Tree, mut nodes: Vec<NodeId>) -> Vec<&str> {
    nodes.sort_by_key(|&id| (tree.node(id).span.end, id));
    nodes.iter().filter_map(|&id| calls(tree, id)).collect()
}

fn name(kind: ExitKind) -> &'static str {
    match kind {
        ExitKind::End => "end",
        ExitKind::Return => "return",
        ExitKind::Error => "error",
        ExitKind::Panic => "panic",
        _ => "?",
    }
}

/// What can run after `a()`, up to `z()`, and how the function ends then. And what can run
/// before it, back to `z()`.
fn around_a(body: &str) -> [String; 2] {
    let own = "fn stop() -> ! { loop {} } macro_rules! own_bail { () => {} }";
    let (project, file) = project(format!("fn f(x: X) {{ {body} }} {own}"));
    let tree = &project.file(file).tree;
    assert_eq!(tree.unread(), [], "{body}");
    let root = function(tree);
    let order = Order::of(&project, Place { file, node: root });
    let a = find(tree, "a");
    let stop = |id: NodeId| calls(tree, id) == Some("z");
    let after = order.after(tree, a, &stop).unwrap();
    let mut exits: Vec<&str> = after.exits.iter().map(|&(_, kind)| name(kind)).collect();
    exits.sort_unstable();
    exits.dedup();
    let mut all = shown(tree, after.nodes);
    all.push("|");
    all.extend(exits);
    let before = order.before(tree, a, &stop).unwrap();
    let mut back = Vec::from_iter(before.from_start.then_some("(start)"));
    back.extend(shown(tree, before.nodes));
    [all.join(" "), back.join(" ")]
}

#[test]
fn what_comes_after() {
    for (body, expected) in [
        ("a(); b(); c()", "b c | end"),
        ("b(a(), c()); d();", "c b d | end"),
        ("a(); z(); b();", "|"),
        ("a(); if x { z(); } b();", "b | end"),
        ("a(); if x { z(); } else { z(); } b();", "|"),
        ("if x { a(); } else { b(); } c();", "c | end"),
        ("if a() { b(); } c();", "b c | end"),
        ("a()?; b();", "b | end error"),
        ("a(); return b(); c();", "b | return"),
        ("a(); if x { return; } b();", "b | end return"),
        ("a(); panic!(); b();", "panic | panic"),
        ("a(); bail!(\"no\"); b();", "bail | error"),
        ("a(); ensure!(b()); c();", "b ensure c | end error"),
        ("a(); return Err(b()); c();", "b Err | error"),
        ("a(); Err(b())?; c();", "b Err | error"),
        ("a(); Err(b())", "b Err | error"),
        (
            "a(); if x { Ok(b()) } else { Err(c()) }",
            "b Ok c Err | end error",
        ),
        ("a(); std::process::exit(1); b();", "exit | panic"),
        (
            "a(); use std::process; process::abort(); b();",
            "abort | panic",
        ),
        ("a(); use std::process::exit; exit(1); b();", "exit | panic"),
        // Functions and macros of the project itself.
        ("a(); stop(); b();", "stop | panic"),
        ("a(); exit(1); b();", "exit b | end"),
        ("a(); own_bail!(); b();", "own_bail b | end"),
        // Only one of the arms runs.
        ("match x { 1 => a(), _ => b() } c();", "c | end"),
        (
            "a(); match x { 1 if b() => c(), 2 => d(), _ => z() } e();",
            "b c d e | end",
        ),
        ("a(); match x { 1 if b() => z(), _ => c() }", "b c | end"),
        (
            "match x { 1 if a() => b(), 2 => c(), _ => d() }",
            "b c d | end",
        ),
        // What is on the right does not always run.
        ("a(); x && z(); b();", "b | end"),
        ("a(); z() && x; b();", "|"),
        (
            "let Some(y) = a() else { return b(); }; c();",
            "b c | end return",
        ),
        (
            "let y = if let Some(y) = a() { b() } else { c() }; d();",
            "b c d | end",
        ),
        // The next round of a loop.
        ("loop { b(); a(); c(); }", "b a c |"),
        ("loop { b(); a(); break; } c();", "c | end"),
        (
            "loop { b(); a(); if x { continue; } c(); break; }",
            "b a c | end",
        ),
        ("while b() { a(); } c();", "b a c | end"),
        ("for y in b() { a(); } c();", "a c | end"),
        ("a(); for y in x { z(); } b();", "b | end"),
        ("'o: loop { loop { a(); break 'o; } b(); } c();", "c | end"),
        ("'o: loop { b(); loop { a(); continue 'o; } c(); }", "b a |"),
        ("'o: { a(); if x { break 'o; } b(); } c();", "b c | end"),
        // These run later or never.
        ("a(); let f = || b(); c();", "c | end"),
        ("a(); spawn(async { b() }); fn g() { c(); }", "spawn | end"),
        ("a(); #[cfg(unix)] z(); b();", "b | end"),
        // It waits for `b` and `d` at the same time.
        (
            "a(); select! { y = b() => c(), _ = d() => z() } e();",
            "b c d select e | end",
        ),
        (
            "select! { y = b() => a(), _ = d() => c() } e();",
            "select e | end",
        ),
        (
            "select! { y = a() => b(), _ = d() => c() } e();",
            "a b d c select e | end",
        ),
        (
            "a(); loop { select! { y = b() => break, _ = z() => c() } }",
            "b | end",
        ),
        ("a(); unsafe { b(); } c();", "b c | end"),
    ] {
        assert_eq!(around_a(body)[0], expected, "{body}");
    }
}

#[test]
fn what_comes_before() {
    for (body, expected) in [
        ("b(); a(); c();", "(start) b"),
        ("b(); z(); a();", ""),
        ("if x { z(); } a();", "(start)"),
        ("if x { z(); } else { z(); } a();", ""),
        ("if x { return z(); } a();", "(start)"),
        ("if x { b(); return; } a();", "(start)"),
        ("if !z() { return; } a();", ""),
        ("match x { 1 => z(), _ => return } a();", ""),
        ("match x { 1 => z(), _ => b() } a();", "(start) b"),
        ("loop { a(); b(); }", "(start) a b"),
        ("z(); loop { a(); b(); }", "a b"),
        ("while z() { a(); }", ""),
        ("for y in z() { a(); }", "a"),
        ("for y in x { z(); } a();", "(start)"),
        ("x && z(); a();", "(start)"),
        ("z() && a();", ""),
        ("a(z());", ""),
        ("return; a();", ""),
        // The name of a function runs nothing.
        ("z(a());", "(start)"),
        ("z; a();", "(start)"),
        ("select! { y = z() => a(), _ = d() => c() }", ""),
        ("select! { y = b() => a(), _ = z() => c() }", "(start) b"),
    ] {
        assert_eq!(around_a(body)[1], expected, "{body}");
    }
}

#[test]
fn a_closure_has_its_own_order() {
    let (project, file) = project("fn f() { b(); let g = |y| { c()?; a(); d() }; e(); }".into());
    let tree = &project.file(file).tree;
    let of = |node| Order::of(&project, Place { file, node });
    let a = find(tree, "a");
    let root = Order::root_of(tree, a).unwrap();
    assert!(matches!(tree.kind(root), Kind::Closure { .. }));
    let order = of(root);
    let after = |from, stop| order.after(tree, from, stop).unwrap();
    assert_eq!(shown(tree, after(a, &|_| false).nodes), ["d"]);
    let before = order.before(tree, a, &|_| false).unwrap();
    assert_eq!(shown(tree, before.nodes), ["c"]);
    assert!(before.from_start);
    // Nothing comes before the closure itself.
    assert_eq!(order.before(tree, root, &|_| false), None);
    // From its start to its end, without a call of `a`.
    let without = after(root, &|id: NodeId| calls(tree, id) == Some("a"));
    assert_eq!(shown(tree, without.nodes), ["c"]);
    assert_eq!(without.stops, [a]);
    let kinds: Vec<ExitKind> = without.exits.iter().map(|&(_, kind)| kind).collect();
    assert_eq!(kinds, [ExitKind::Error]);
    // For the function around it, it is one piece.
    let outside = of(function(tree));
    let after = outside.after(tree, a, &|_| false).unwrap();
    assert_eq!(shown(tree, after.nodes), ["e"]);
    // It does not know code of other functions.
    let other = tree.inside(tree.root()).next().unwrap();
    assert_eq!(outside.after(tree, other, &|_| false), None);
}

#[test]
fn a_closure_can_be_one_call() {
    let (project, _) = project("fn f() { let g = || a(); }".into());
    let tree = &project.file(project.find("src/lib.rs").unwrap()).tree;
    let root = Order::root_of(tree, find(tree, "a")).unwrap();
    assert!(matches!(tree.kind(root), Kind::Closure { .. }));
}

/// The code at each end of a function with this body.
fn ends(body: &str) -> Vec<String> {
    let (project, file) = project(format!("fn f(x: X) -> Y {{ {body} }}"));
    let tree = &project.file(file).tree;
    let node = function(tree);
    let order = Order::of(&project, Place { file, node });
    let exits = order.after(tree, node, &|_| false).unwrap().exits;
    let text = |id: NodeId| tree.text(tree.node(id).span);
    let exits = exits
        .iter()
        .map(|&(id, kind)| format!("{}: {}", name(kind), text(id)));
    exits.collect()
}

#[test]
fn each_last_value_is_an_exit() {
    for (body, expected) in [
        ("a()", vec!["end: a()"]),
        ("a();", vec!["end: { a(); }"]),
        (
            "match x { 1 => a(), 2 => Err(b()), _ => return c() }",
            vec!["end: a()", "error: Err(b())", "return: return c()"],
        ),
        (
            "if x { a() } else if y { { b() } } else { c(); }",
            vec!["end: a()", "end: b()", "end: { c(); }"],
        ),
        ("if x { a(); }", vec!["end: if x { a(); }"]),
        ("loop { break a(); }", vec!["end: loop { break a(); }"]),
        ("loop { a(); }", vec![]),
        ("panic!()", vec!["panic: panic!()"]),
        ("x?", vec!["error: x?", "end: x?"]),
    ] {
        assert_eq!(ends(body), expected, "{body}");
    }
}

/// Written by somebody who wants us to run out of memory.
#[test]
fn a_lot_of_code_is_no_problem() {
    let count = 5_000;
    for (before, one, after) in [
        ("", "#[cfg(unix)] b(); ".to_owned(), ""),
        ("match x {", "1 if b() => {}, ".to_owned(), "_ => {} }"),
        ("loop {", "if b() { break; } ".to_owned(), "}"),
        ("x", " && b()".to_owned(), ";"),
        ("select! {", "_ = b() => b(), ".to_owned(), "};"),
    ] {
        let body = format!("a(); {before}{} {after} c();", one.repeat(count));
        let (project, file) = project(format!("fn f(x: X) {{ {body} }}"));
        let tree = &project.file(file).tree;
        let node = function(tree);
        let order = Order::of(&project, Place { file, node });
        let ways = order.after(tree, find(tree, "a"), &|_| false).unwrap();
        assert!(ways.nodes.contains(&find(tree, "c")), "{one}");
    }
}
