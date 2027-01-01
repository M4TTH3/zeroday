//! Checks in which order code can run. The code comes from the Rust reader.

use std::collections::HashSet;

use zeroday_ast::{
    Answer, ExitKind, FileId, Kind, Known, NodeId, Order, Place, Project, Tree, Unread,
};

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
    let project = Project::new(
        vec![("src/lib.rs".to_owned(), tree)],
        Vec::new(),
        zeroday_libraries::known(),
    );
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
    // Nobody can read a macro that calls its input.
    assert_eq!(tree.unread().is_empty(), !body.contains("$f!"), "{body}");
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

/// Only knows whether `a()` is true or went well.
struct Said {
    a: NodeId,
    is: bool,
    /// The `a()?` or `a().unwrap()`.
    around: NodeId,
    unwraps: bool,
}

impl Known for Said {
    fn can_be(&self, answer: Answer) -> bool {
        let is_known = match answer.only_no_error {
            true => self.around == answer.question,
            false => self.a == answer.question,
        };
        !is_known || answer.is == self.is
    }

    fn panics(&self, code: NodeId) -> bool {
        !self.is && self.unwraps && self.around == code
    }
}

/// The same as in [`around_a`] if `a()` said this, and then what can run in the next round.
fn after_said(body: &str, is: bool) -> [String; 2] {
    let (project, file) = project(format!("fn f(x: X) {{ {body} }}"));
    let tree = &project.file(file).tree;
    let root = function(tree);
    let order = Order::of(&project, Place { file, node: root });
    let a = find(tree, "a");
    let around = tree.around(a).next().unwrap();
    let known = Said {
        a,
        is,
        around,
        unwraps: calls(tree, around) == Some("unwrap"),
    };
    let stop = |id: NodeId| calls(tree, id) == Some("z");
    let ways = order.after_if(tree, a, &known, &stop);
    ways.unwrap().map(|after| {
        let mut exits: Vec<&str> = after.exits.iter().map(|&(_, kind)| name(kind)).collect();
        exits.sort_unstable();
        exits.dedup();
        let mut all = shown(tree, after.nodes);
        all.push("|");
        all.extend(exits);
        all.join(" ")
    })
}

#[test]
fn what_comes_after_an_answer() {
    for (body, is, now, later) in [
        ("if a() { b(); } c();", true, "b c | end", "|"),
        ("if a() { b(); } c();", false, "c | end", "|"),
        ("if a() { z(); } c();", true, "|", "|"),
        ("a()?; b();", true, "b | end", "|"),
        ("a()?; b();", false, "| error", "|"),
        ("a()?", true, "| end", "|"),
        ("a().unwrap(); b();", true, "unwrap b | end", "|"),
        ("a().unwrap(); b();", false, "unwrap | panic", "|"),
        ("a(); b();", false, "b | end", "|"),
        ("while !a() { b(); } c();", true, "c | end", "|"),
        ("while !a() { b(); } c();", false, "b", "a b c | end"),
        (
            "loop { b(); if a() { return; } }",
            false,
            "|",
            "b a | return",
        ),
        ("loop { b(); if a() { return; } }", true, "| return", "|"),
        (
            "loop { b(); a()?; if x { break; } z(); }",
            true,
            "| end",
            "|",
        ),
    ] {
        let now = match now.contains('|') {
            true => now.to_owned(),
            false => format!("{now} |"),
        };
        assert_eq!(after_said(body, is), [now, later.to_owned()], "{body}");
    }
}

/// The function `f` in some code, for a test that needs its order.
fn with_order(body: &str, test: impl FnOnce(&Tree, &Order)) {
    let (project, file) = project(format!("fn f(x: X) {{ {body} }}"));
    let tree = &project.file(file).tree;
    let node = function(tree);
    test(tree, &Order::of(&project, Place { file, node }));
}

/// Which calls have the same value as `a()`, if only `z()` changes it.
#[test]
fn a_value_stays_the_same_until_a_change() {
    for (body, expected) in [
        ("b(); a(); c();", "b a c"),
        ("b(); z(); c(); a();", "z c a"),
        ("b(); z(); c(); z(); d(); a();", "z d a"),
        ("b(); a(); z(); c();", "b a"),
        // Here, two ways meet.
        ("b(); if x { z(); c(); } a();", "a"),
        ("b(); if x { z(); return; } a();", "b a"),
        ("b(); if x { z(); } else { c(); } d(); a();", "d a"),
        ("b(); match x { 1 => z(), 2 => c(), _ => {} } a();", "a"),
        ("b(); if x { z(); a(); } c();", "z a"),
        ("b(); x && z(); a();", "a"),
        // The end of a loop leads back to its start.
        ("b(); loop { c(); a(); z(); }", "c a"),
        ("b(); loop { a(); z(); break; }", "b a"),
        ("b(); while c() { d(); a(); z(); } e();", "c d a e"),
        ("b(); loop { loop { a(); if x { break; } } z(); }", "a"),
        ("z(); loop { b(); a(); c(); }", "z b a c"),
        ("b(); loop { if x { z(); break; } } a();", "z a"),
        (
            "b(); loop { if x { z(); break; } if y { break; } c(); } a();",
            "a",
        ),
        ("b(); 'one: loop { loop { z(); continue 'one; } } a();", ""),
        // It can run at any time.
        ("b(); let c = || z(); a();", "a"),
        ("b(); return; a();", ""),
    ] {
        with_order(body, |tree, order| {
            let mut all: Vec<NodeId> = tree
                .nodes()
                .filter(|&id| calls(tree, id).is_some())
                .collect();
            all.sort_by_key(|&id| tree.node(id).span.end);
            let changes = all
                .iter()
                .copied()
                .filter(|&id| calls(tree, id) == Some("z"));
            let values = order.values(tree, changes);
            let a = find(tree, "a");
            let same = all.iter().filter(|&&id| {
                let is_inside = Order::root_of(tree, id) != Some(function(tree));
                !is_inside && values.is_same(order, tree, id, a)
            });
            let same = same.filter_map(|&id| calls(tree, id));
            assert_eq!(same.collect::<Vec<_>>().join(" "), expected, "{body}");
        });
    }
}

/// The same answers as from [`Order::answers_for`], but it starts with the last one.
#[test]
fn points_on_the_way_can_be_sorted_first() {
    for body in [
        "if x { a(); }",
        "if x && y { b(); } a();",
        "if x { return; } if y || z { return; } while v { if w { a(); } }",
        "if x { if y { b(); } else { a(); } } else { c(); }",
        "loop { if x { break; } b(); } a();",
        "match x { 1 => b(), 2 if y => c(), _ => a() }",
        "let Some(k) = x else { return }; if k { panic!(); } a();",
        "return; if x { a(); }",
    ] {
        with_order(body, |tree, order| {
            let all: Vec<(u32, Answer)> = order.answers().collect();
            let passed = order.passed(all.iter().map(|&(point, _)| point));
            for node in tree.nodes().filter(|&id| calls(tree, id).is_some()) {
                let answer = |at| all.iter().find(|(point, _)| *point == at).unwrap().1;
                let mut found: Vec<Answer> = passed.before(order, tree, node).map(answer).collect();
                found.reverse();
                assert_eq!(found, order.answers_for(tree, node), "{body}");
            }
        });
    }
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
        ("a(); assert!(b()); c();", "b assert c | end panic"),
        // The text is only made if it is needed.
        (
            "a(); assert_eq!(b(), 1, \"{}\", z()); c();",
            "b assert_eq c | end",
        ),
        // A release build does not have it.
        ("a(); debug_assert!(z()); b();", "debug_assert b | end"),
        ("a(); todo!(); b();", "todo | panic"),
        ("a(); unimplemented!(); b();", "unimplemented | panic"),
        ("a(); unreachable!(); b();", "unreachable | panic"),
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
        (
            "a(); std::panic::resume_unwind(x); b();",
            "resume_unwind | panic",
        ),
        // Functions and macros of the project itself.
        ("a(); stop(); b();", "stop | panic"),
        ("a(); exit(1); b();", "exit b | end"),
        ("a(); own_bail!(); b();", "own_bail b | end"),
        (
            "macro_rules! leave { () => { return }; } a(); b();",
            "b | end",
        ),
        // Something else with a known name.
        (
            "#[cfg(unix)] use libc::exit; #[cfg(windows)] use other::exit; a(); exit(1); b();",
            "exit b | end",
        ),
        (
            "#[cfg(unix)] fn halt() -> ! {} #[cfg(windows)] fn halt() {} a(); halt(); b();",
            "halt b | end",
        ),
        ("a(); other::panic!(1); b();", "panic b | end"),
        ("use other::panic; a(); panic!(1); b();", "panic b | end"),
        ("use own::Err; a(); return Err(1); b();", "Err | return"),
        // Each branch is a way out.
        (
            "a(); return match x { Ok(y) => b(y), Err(y) => Err(y) }; c();",
            "b Err | error return",
        ),
        ("a(); return if x { b() } else { c() };", "b c | return"),
        ("a(); return { Err(b()) };", "b Err | error"),
        ("a(); ready!(b()); c();", "b ready c | end return"),
        // These never run.
        ("a(); if false { b(); } c();", "c | end"),
        ("a(); while false { b(); } c();", "c | end"),
        // Only one of the arms runs.
        ("match x { 1 => a(), _ => b() } c();", "c | end"),
        (
            "a(); match x { Some(y) if z() => {} _ => {} } b();",
            "b | end",
        ),
        (
            "a(); match x { y @ 1..=5 if z() => {} _ => {} } b();",
            "b | end",
        ),
        ("a(); match x { y if z() => {} _ => {} } b();", "|"),
        ("a(); assert_eq!(b(), z()); c();", "b |"),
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
        ("a(); x || z(); b();", "b | end"),
        ("a(); z() && x; b();", "|"),
        ("x[b()] = a();", "b | end"),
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
        ("while true { b(); a(); break; } c();", "c | end"),
        ("for y in b() { a(); } c();", "a c | end"),
        ("a(); for y in x { z(); } b();", "b | end"),
        ("'o: loop { loop { a(); break 'o; } b(); } c();", "c | end"),
        ("'o: loop { b(); loop { a(); continue 'o; } c(); }", "b a |"),
        ("'o: { a(); if x { break 'o; } b(); } c();", "b c | end"),
        ("loop { 'o: { a(); break; } b(); } c();", "c | end"),
        // These run later or never.
        ("a(); let f = || b(); c();", "c | end"),
        ("a(); spawn(async { b() }); fn g() { c(); }", "spawn | end"),
        ("a(); static X: u8 = b(); c();", "c | end"),
        ("a(); #[cfg(unix)] z(); b();", "b | end"),
        // Only one of them is compiled.
        (
            "#[cfg(unix)] { a(); } #[cfg(not(unix))] { b(); } c();",
            "c | end",
        ),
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
        // An own macro can do it too.
        (
            "macro_rules! next { () => { continue } } loop { c(); a(); next!(); b(); }",
            "c a next |",
        ),
    ] {
        assert_eq!(around_a(body)[0], expected, "{body}");
    }
}

/// Macros of the project itself, with what comes after `a()` and how the function ends then.
#[test]
fn an_own_macro_can_leave_the_function() {
    for (rules, body, expected) in [
        ("() => { return }", "own!(); b();", "own | return"),
        (
            "() => { return; }",
            "if x { own!(); } b();",
            "own b | end return",
        ),
        (
            "($x:expr) => {{ return Err($x); }}",
            "own!(1); b();",
            "own | error",
        ),
        (
            "($x:expr) => { b(); return $x }",
            "own!(1); b();",
            "own | return",
        ),
        ("($x:expr) => { $x? }", "own!(1); b();", "own b | end error"),
        ("() => { panic!(\"no\") }", "own!(); b();", "own | panic"),
        ("() => { || return }", "own!(); b();", "own b | end"),
        (
            "($x:expr) => { if $x { return Err(1); } else { return; } }",
            "own!(1); b();",
            "own | error return",
        ),
        // It depends on the rule, or on what we could not read.
        (
            "() => {}; ($x:expr) => { return $x }",
            "own!(1); b();",
            "own | return",
        ),
        (
            "($x:expr) => { return $x }; () => {}",
            "own!(); b();",
            "own b | end",
        ),
        (
            "($x:ty) => { return 1 }; ($($x:tt)*) => {}",
            "own!(1); b();",
            "own b | end return",
        ),
        (
            "() => { return 1 }; ($x:expr) => { return $x }",
            "own!(1); b();",
            "own | return",
        ),
        ("($($x:tt)*) => { $($x)* }", "own!(x); b();", "own b | end"),
        ("", "own!(); b();", "own b | end"),
        (
            "($f:ident) => { $f!(1); return }",
            "own!(c); b();",
            "own | return",
        ),
        (
            "($f:ident) => { $f!(1); if x { return } }",
            "own!(c); b();",
            "own b | end return",
        ),
        // `$( .. )?` and `$( .. )*` can be empty.
        (
            "($x:expr $(, $r:expr)?) => { log($x); $( return $r; )? }",
            "own!(1); b();",
            "own b | end return",
        ),
        (
            "($x:expr $(, $r:expr)*) => {{ $( log($x); return Err($r); )* }}",
            "own!(1); b();",
            "own b | end error",
        ),
        (
            "($($r:expr),*) => { $( { log($r); return $r } );* }",
            "own!(1); b();",
            "own b | end return",
        ),
        (
            "($($x:expr, $($r:expr)?)+) => { $( log($x); $( return $r; )? )+ }",
            "own!(1); b();",
            "own b | end return",
        ),
        (
            "($($x:expr, $($r:expr)?)*) => { $( $( return $r; )? log($x); )* $( log($x); )* }",
            "own!(1); b();",
            "own b | end return",
        ),
        (
            "($($r:expr)?) => { $( panic!($r); )? }",
            "own!(1); b();",
            "own b | end panic",
        ),
        // This one is always there.
        (
            "($($r:expr),+) => { $( return $r; )+ }",
            "own!(1); b();",
            "own | return",
        ),
        (
            "($r:expr $(, $x:expr)*) => { $( log($x); )* return $r; }",
            "own!(1); b();",
            "own | return",
        ),
        (
            "($r:expr $(, $x:expr)?) => { return $r $(.with($x))?; }",
            "own!(1); b();",
            "own | return",
        ),
        (
            "($x:expr, $($p:pat, $r:expr),*) => { match $x { $( $p => return $r, )* } }",
            "own!(1, 2, 3); b();",
            "own | return",
        ),
        // With other macros.
        (
            "($x:expr) => { inner!($x) }",
            "own!(1); b();",
            "own | error",
        ),
        (
            "($x:expr) => { b(); inner!(1, $x); }",
            "own!(1); b();",
            "own | error",
        ),
        ("() => { own!() }", "own!(); b();", "own b | end"),
        (
            "($($x:tt)*) => { ensure!($($x)*) }",
            "own!(b(), \"{}\", c()); d();",
            "b c own d | end error",
        ),
        // In a loop, it can go on after it or in the next round.
        ("() => { continue }", "loop { own!(); b(); } c();", "own |"),
        (
            "() => { continue }",
            "while x { own!(); b(); } c();",
            "own c | end",
        ),
        (
            "() => { break }",
            "loop { own!(); b(); } c();",
            "own c | end",
        ),
        (
            "() => { if x { continue; } }",
            "loop { own!(); b(); } c();",
            "own b |",
        ),
        (
            "() => { if x { break; } }",
            "loop { own!(); b(); } c();",
            "own b c | end",
        ),
        // Each arm leaves, so nothing in it goes on.
        (
            "($x:expr) => { return match $x { 1 => 2, _ => 3 } }",
            "own!(1); b();",
            "own | return",
        ),
        // Nobody knows if it runs its input.
        (
            "($x:expr) => { if false { $x } }",
            "own!(z()); b();",
            "own b | end",
        ),
        (
            "($($x:tt)*) => { println!($($x)*) }",
            "own!(\"{}\", z()); b();",
            "|",
        ),
        (
            "($($x:tt)*) => { log::info!($($x)*) }",
            "own!(\"{}\", z()); b();",
            "own b | end",
        ),
    ] {
        let inner = "macro_rules! inner { ($($x:expr),*) => { return Err(1) }; }";
        let body = format!("macro_rules! own {{ {rules} }} {inner} a(); {body}");
        assert_eq!(around_a(&body)[0], expected, "{body}");
    }
}

/// Only one rule of a macro runs. `A` leaves, `B` stays, and `C` is no code before
/// somebody uses it. `D` is no code by itself either, but it surely leaves.
#[test]
fn a_call_of_a_macro_uses_one_rule() {
    for (rules, call, expected) in [
        ("($x:expr) => A; ($x:expr, $y:expr) => B", "1", "A"),
        ("($x:expr) => A; ($x:expr, $y:expr) => B", "1, 2", "B"),
        (
            "($x:expr) => A; ($x:expr, $y:expr) => B",
            "g::<X, Y>(1)",
            "A",
        ),
        (
            "($x:expr) => A; ($x:expr, $y:expr) => B",
            "|p, q| p + q",
            "A",
        ),
        (
            "($x:expr) => A; ($x:expr, $y:expr) => B",
            "|p, q| p, 2",
            "B",
        ),
        ("($x:expr $(,)?) => A; ($x:expr, $y:expr) => B", "1,", "A"),
        ("($x:expr $(,)?) => A; ($x:expr, $y:expr) => B", "1, 2", "B"),
        // Which one it is depends on words, and on what kind of code it is.
        ("(stop $x:expr) => A; (go $x:expr) => B", "stop 1", "A"),
        ("(stop $x:expr) => A; (go $x:expr) => B", "go 1", "B"),
        ("(@in $x:expr) => A; ($x:expr) => B", "1", "B"),
        ("($x:literal) => A; ($x:expr) => B", "\"a\"", "A"),
        ("($x:literal) => A; ($x:expr) => B", "y", "B"),
        ("($x:ident) => A; ($x:expr) => B", "y", "A"),
        ("($x:ident) => A; ($x:expr) => B", "y.z", "B"),
        ("($x:block) => A; ($x:expr) => B", "{ 1 }", "A"),
        ("($x:tt) => A; ($x:tt $y:tt) => B", "(1, 2)", "A"),
        ("($x:tt) => A; ($x:tt $y:tt) => B", "(1, 2) y", "B"),
        ("($x:expr => $y:expr) => A; ($x:expr) => B", "1", "B"),
        // The first one that fits counts.
        ("($x:expr) => A; ($y:expr) => B", "1", "A"),
        // Nobody knows.
        ("($x:ty) => A; ($x:expr) => B", "y", "both"),
        ("($($x:expr),+) => A; ($($x:tt)*) => B", "1, 2", "both"),
        ("($x:expr) => A; ($($x:tt)*) => B", "y: 1", "both"),
        ("($x:expr) => A; ($($x:tt)*) => B", "struct Y {}", "both"),
        // No rule fits, so we do not know enough.
        ("($x:expr) => A; ($x:expr, $y:expr) => B", "", "both"),
        // A rule that is no code says nothing about the others.
        ("($x:expr) => A; ($x:expr, $f:ident) => C", "1", "A"),
        ("($x:expr) => A; ($x:expr, $f:ident) => C", "1, y", "both"),
        ("($x:expr, $f:ident) => C; ($x:expr) => A", "1", "A"),
        ("($x:ty) => A; ($f:ident) => D", "y", "A"),
        ("($x:ty) => A; ($f:ident) => C", "y", "both"),
    ] {
        let rules = rules.replace("=> A", "=> {{ return 1; }}");
        let rules = rules.replace("=> B", "=> { c() }");
        let rules = rules.replace("=> C", "=> { $f!(1); if x { return 1; } }");
        let rules = rules.replace("=> D", "=> {{ if x { $f!(1); } return 1; }}");
        let is_all_read = !rules.contains("$f!");
        let code =
            format!("macro_rules! own {{ {rules} }} fn f(x: X) {{ a(); own!({call}); b(); }}");
        let (project, file) = project(code.clone());
        let tree = &project.file(file).tree;
        let is_rule = |unread: &&Unread| unread.span.end < tree.node(function(tree)).span.start;
        let unread = tree.unread().iter().filter(is_rule).count();
        assert_eq!(unread == 0, is_all_read, "{code}");
        let order = Order::of(
            &project,
            Place {
                file,
                node: function(tree),
            },
        );
        let after = order.after(tree, find(tree, "a"), &|_| false).unwrap();
        let goes_on = after.nodes.contains(&find(tree, "b"));
        let leaves = after
            .exits
            .iter()
            .any(|&(_, kind)| kind == ExitKind::Return);
        let found = match (leaves, goes_on) {
            (true, true) => "both",
            (true, false) => "A",
            _ => "B",
        };
        assert_eq!(found, expected, "{code}");
    }
}

/// Whether `z()` surely ran in the input of a macro.
#[test]
fn a_macro_can_leave_out_its_input() {
    for (code, is_sure) in [
        ("println!(\"{}\", z())", true),
        ("let y = format!(\"{}\", z())", true),
        ("write!(x, \"{}\", z())?", true),
        ("let y = vec![1, z()]", true),
        ("let y = json!({ \"a\": z() })", true),
        ("tokio::join!(b(), z())", true),
        ("dbg!(z())", true),
        ("log::debug!(\"{}\", z())", false),
        ("tracing::info!(id = z(), \"hello\")", false),
        ("warn!(\"{}\", z())", false),
        ("defer! { z(); }", false),
        ("stringify!(z())", false),
        ("cfg_if! { if #[cfg(unix)] { z(); } else { z(); } }", true),
        ("cfg_if! { if #[cfg(unix)] { z(); } else { b(); } }", false),
    ] {
        let before = &around_a(&format!("{code}; a();"))[1];
        assert_eq!(!before.contains("(start)"), is_sure, "{code}: {before}");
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
        ("a(z());", ""),
        ("return; a();", ""),
        // The name of a function runs nothing.
        ("z(a());", "(start)"),
        ("z; a();", "(start)"),
        ("select! { y = z() => a(), _ = d() => c() }", ""),
        ("select! { y = b() => a(), _ = z() => c() }", "(start) b"),
        ("select! { _ = b() => z(), _ = c() => z() } a();", "select"),
        // It is never compiled without `z`.
        (
            "#[cfg(unix)] { #[cfg(unix)] z(); #[cfg(other)] b(); a(); }",
            "b",
        ),
        // No build has both of these.
        (
            "#[cfg(unix)] { #[cfg(unix)] z(); #[cfg(windows)] b(); a(); }",
            "",
        ),
    ] {
        assert_eq!(around_a(body)[1], expected, "{body}");
    }
}

/// Whether `a()` only runs after `z()`.
#[test]
fn a_condition_has_two_answers() {
    for (condition, if_true, if_false) in [
        ("z()", true, true),
        ("x && z()", true, false),
        ("x || z()", false, true),
        ("!(x && z())", false, true),
        ("x && !z()", true, false),
        ("!x || !z()", false, true),
        ("(x || y) && z()", true, false),
        ("x && z() || y && z()", true, false),
        ("x && z() || y", false, false),
        ("x && (y || z())", false, false),
        ("let Some(y) = x && z(y)", true, false),
        ("let Some(y) = z() && y", true, true),
        ("matches!(x, Some(y) if z(y))", true, false),
        ("!matches!(x, Some(y) if y && z(y))", false, true),
        // Here it is a value like others.
        ("{ let y = x && z(); y }", false, false),
        ("check(x && z())", false, false),
    ] {
        let is_after = |body: String| !around_a(&body)[1].contains("(start)");
        for (body, expected) in [
            (format!("if {condition} {{ a(); }}"), if_true),
            (format!("while {condition} {{ a(); }}"), if_true),
            (
                format!("match x {{ y if {condition} => a(), _ => b() }}"),
                if_true,
            ),
            (format!("if {condition} {{}} else {{ a(); }}"), if_false),
            (format!("if {condition} {{ return; }} a();"), if_false),
            (format!("while {condition} {{}} a();"), if_false),
            (
                format!("match x {{ y if {condition} => {{}}, _ => a() }}"),
                if_false,
            ),
        ] {
            assert_eq!(is_after(body.clone()), expected, "{body}");
        }
        if !condition.contains("let ") {
            for body in [
                format!("assert!({condition}); a();"),
                format!("ensure!({condition}, \"no\"); a();"),
            ] {
                assert_eq!(is_after(body.clone()), if_true, "{body}");
            }
        }
    }
}

/// Whether `a()` only runs after `z()`, however this is compiled.
#[test]
fn pieces_with_a_cfg_belong_together() {
    for (before, expected) in [
        ("#[cfg(unix)] z();", false),
        ("#[cfg(unix)] z(); #[cfg(not(unix))] z();", true),
        ("#[cfg(not(unix))] { z(); } #[cfg(unix)] let y = z();", true),
        ("#[cfg(unix)] z(); #[cfg(not(unix))] b();", false),
        ("#[cfg(unix)] z(); #[cfg(windows)] z();", false),
        (
            "#[cfg(unix)] z(); #[cfg(windows)] z(); #[cfg(not(any(unix, windows)))] return;",
            true,
        ),
        (
            "#[cfg(feature = \"a\")] z(); #[cfg(not(feature = \"b\"))] z();",
            false,
        ),
        // Nobody can say what this is.
        ("#[cfg(unix)] z(); #[cfg_attr(windows, cfg(b))] z();", false),
        ("match x { #[cfg(unix)] 1 => z(), _ => z() }", true),
        ("match x { #[cfg(unix)] 1 => b(), _ => z() }", false),
        ("cfg_if! { if #[cfg(unix)] { z(); } else { z(); } }", true),
        ("cfg_if! { if #[cfg(unix)] { z(); } }", false),
    ] {
        let [_, back] = around_a(&format!("{before} a();"));
        assert_eq!(!back.contains("(start)"), expected, "{before}");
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
        // One way to the last one is enough.
        (
            "if x { a(); } else { return b(); } c()",
            vec!["return: return b()", "end: c()"],
        ),
        // It leaves the loop that the macro makes of it, and not the function.
        ("each!(x, { break; }); a()", vec!["end: a()"]),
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
        // Without a limit, there would be millions of arrows.
        assert!(order.len() < 5 * tree.size(), "{one} {}", order.len());
    }
}

/// The answers that are needed to get to `a()`.
fn needed_for_a(body: &str) -> String {
    let (project, file) = project(format!("fn f(x: X) {{ {body} }}"));
    let tree = &project.file(file).tree;
    assert_eq!(tree.unread(), [], "{body}");
    let node = function(tree);
    let order = Order::of(&project, Place { file, node });
    written(tree, &order.answers_for(tree, find(tree, "a")))
}

fn written(tree: &Tree, answers: &[Answer]) -> String {
    let answers = answers.iter().map(|&Answer { question, is, .. }| {
        let no = if is { "" } else { "not " };
        format!("{no}{}", tree.text(tree.node(question).span))
    });
    answers.collect::<Vec<_>>().join(", ")
}

#[test]
fn what_has_to_be_so() {
    for (body, expected) in [
        ("a();", ""),
        ("if x { a(); }", "x"),
        ("if x { b(); } else { a(); }", "not x"),
        ("if x { b(); } a();", ""),
        ("if x { return; } a();", "not x"),
        ("if x { panic!(); } a();", "not x"),
        ("if x { b()?; } a();", ""),
        ("if x { a(); return; } b();", "x"),
        ("if x { return; } if y { a(); }", "not x, y"),
        ("if x { if y { return; } } a();", ""),
        ("if x { return; } else { b(); } a();", "not x"),
        ("if x {} else if y { a(); }", "not x, y"),
        ("if a() { b(); }", ""),
        // Parts of a condition.
        ("if x && y { a(); }", "x, y"),
        ("if x || y { a(); }", "x || y"),
        ("if x && y { return; } a();", "not x && y"),
        ("if x || y { return; } a();", "not x, not y"),
        ("if !x { a(); }", "not x"),
        ("if !(x || !y) { a(); }", "not x, y"),
        ("if x && (y || z) { a(); }", "x, y || z"),
        ("if x && a() {}", "x"),
        ("if x || a() {}", "not x"),
        ("let b = x && a();", "x"),
        ("let b = x || a();", "not x"),
        // Patterns.
        ("if let Some(y) = x { a(); }", "let Some(y) = x"),
        (
            "let Some(y) = x else { return; }; a();",
            "let Some(y) = x else { return; };",
        ),
        (
            "let Some(y) = x else { a(); return; };",
            "not let Some(y) = x else { a(); return; };",
        ),
        ("match x { 1 => a(), _ => {} }", "1"),
        ("match x { 1 => {} 2 => a(), _ => {} }", "not 1, 2"),
        ("match x { 1 => {} 2 => {} _ => a() }", "not 1, not 2"),
        ("match x { 1 => {} y => a() }", "not 1"),
        ("match x { 1 | 2 => return, _ => {} } a();", "not 1 | 2"),
        ("match x { 1 => {} _ => {} } a();", ""),
        ("match x { 1 if y => a(), _ => {} }", "1, y"),
        ("match x { 1 if y => {} _ => a() }", ""),
        ("match x { z if y => {} _ => a() }", "not y"),
        ("match x { #[cfg(unix)] 1 => {} _ => a() }", ""),
        // Checks that end the function.
        ("b()?; a();", "b()?"),
        ("b(a()?);", ""),
        ("assert!(x); a();", "x"),
        ("assert!(x && !y, \"no {}\", z); a();", "x, not y"),
        ("assert!(x, \"{}\", a());", "not x"),
        ("assert_eq!(x, 1); a();", "assert_eq!(x, 1)"),
        ("ensure!(x, Error); a();", "x"),
        ("debug_assert!(x); a();", ""),
        // Loops.
        ("while x { a(); }", "x"),
        ("while x { b(); } a();", "not x"),
        ("while x { if y { break; } } a();", ""),
        ("loop { if x { break; } b(); } a();", "x"),
        ("loop { if x { break; } a(); }", "not x"),
        ("for y in x { if y { continue; } a(); }", "not y"),
        ("for y in x { if y { return; } } a();", ""),
        ("'o: { if x { break 'o; } a(); }", "not x"),
        ("'o: { if x { break 'o; } b(); } a();", ""),
        ("#[cfg(unix)] if x { return; } a();", ""),
        ("while true { a(); }", ""),
        // Two questions about the same code.
        ("if b()? { a(); }", "b()?, b()?"),
        ("if b()? { return; } a();", "b()?, not b()?"),
        ("if let Some(y) = b()? { a(); }", "b()?, let Some(y) = b()?"),
        ("if b()? && y { a(); }", "b()?, b()?, y"),
        ("if b()? || y { a(); }", "b()?, b()? || y"),
        ("if b(y?) { a(); }", "y?, b(y?)"),
        // `matches!` is the same as a `match`.
        ("if matches!(x, Some(_)) { a(); }", "Some(_)"),
        ("if !matches!(x, Some(_)) { a(); }", "not Some(_)"),
        ("if matches!(x, Some(z) if z) { a(); }", "Some(z), z"),
        ("if matches!(x, z if z) { return; } a();", "not z"),
        ("assert_matches!(x, Some(_)); a();", "Some(_)"),
        // What `select!` waits for.
        (
            "select! { Some(y) = b() => a(), else => c() }",
            "Some(y) = b()",
        ),
        // Never runs.
        ("if x { return; a(); }", ""),
    ] {
        assert_eq!(needed_for_a(body), expected, "{body}");
    }
}

#[test]
fn what_has_to_be_so_for_a_value() {
    for (value, if_true, if_false) in [
        ("x", "x", "not x"),
        ("!x", "not x", "x"),
        ("x && !y", "x, not y", "not x && !y"),
        ("x || y", "x || y", "not x, not y"),
        ("matches!(x, Some(_))", "Some(_)", "not Some(_)"),
        ("x.ok()?", "x.ok()?", "not x.ok()?"),
    ] {
        let (project, file) = project(format!("fn f() {{ if z {{ let b = {value}; }} }}"));
        let tree = &project.file(file).tree;
        let node = function(tree);
        let order = Order::of(&project, Place { file, node });
        let of_let = |id| match *tree.kind(id) {
            Kind::Let { value, .. } => value,
            _ => None,
        };
        let node = tree.nodes().find_map(of_let).unwrap();
        for (is, expected) in [(true, if_true), (false, if_false)] {
            let answers = order.answers_if(tree, node, is);
            assert_eq!(written(tree, &answers), format!("z, {expected}"), "{value}");
        }
    }
}

/// Written by somebody who wants us to be slow.
#[test]
fn a_lot_of_questions_are_no_problem() {
    let count = 5_000;
    for (before, one, after) in [
        ("match x {", "1 if b() => {}, ", "_ => {} }"),
        ("match x {", "1 => {}, ", "_ => {} }"),
        ("loop {", "if b() { break; } ", "}"),
        ("if x", " && b()", "{}"),
        ("if x", " || b()", "{}"),
        ("", "if b() { return; } ", ""),
        ("", "if b() { b(); } else { b(); } ", ""),
        ("", "while b() { b(); } ", ""),
        ("", "b()?; ", ""),
    ] {
        let body = format!("a(); {before}{} {after} c();", one.repeat(count));
        let (project, file) = project(format!("fn f(x: X) {{ {body} }}"));
        let tree = &project.file(file).tree;
        let node = function(tree);
        let order = Order::of(&project, Place { file, node });
        let answers = order.answers_for(tree, find(tree, "c"));
        assert!(answers.len() <= count, "{one}");
    }
}

/// Which calls of `x` can be the last one before `a()`, by the number each one gets.
fn last_before_a(body: &str) -> String {
    let (project, file) = project(format!("fn f() {{ {body} }}"));
    let tree = &project.file(file).tree;
    let order = Order::of(
        &project,
        Place {
            file,
            node: function(tree),
        },
    );
    let changes = tree.nodes().filter(|&id| calls(tree, id) == Some("x"));
    let changes: HashSet<NodeId> = changes.collect();
    let last = order
        .last_changes(&changes)
        .unwrap()
        .before(tree, find(tree, "a"));
    let Some(last) = last else {
        return "too many".to_owned();
    };
    let mut last: Vec<&str> = last
        .iter()
        .map(|&id| tree.text(tree.node(id).span))
        .collect();
    last.sort_unstable();
    last.join(" ")
}

#[test]
fn the_last_changes_before_some_code() {
    for (body, expected) in [
        ("x(1); x(2); a(); x(3);", "x(2)"),
        ("x(1); if c { x(2); } a();", "x(1) x(2)"),
        ("x(1); if c { x(2); } else { x(3); } a();", "x(2) x(3)"),
        ("x(1); if c { x(2); return; } a();", "x(1)"),
        ("x(1); a(x(2));", "x(2)"),
        // The end of a loop leads back to its start.
        ("x(1); loop { a(); x(2); x(3); }", "x(1) x(3)"),
        ("x(1); loop { x(2); a(); x(3); }", "x(2)"),
        (
            "x(1); loop { loop { if c { a(); } if d { break; } } x(2); }",
            "x(1) x(2)",
        ),
        // It never runs, or nothing comes before it.
        ("x(1); return; a();", ""),
        ("a(); x(1);", ""),
    ] {
        assert_eq!(last_before_a(body), expected, "{body}");
    }
    let many = |count| "if c { x(1); } ".repeat(count) + "a();";
    assert_eq!(last_before_a(&many(64)).split(' ').count(), 64);
    assert_eq!(last_before_a(&many(65)), "too many");
}

/// Two versions of zeroday understand a function in the same way if they give the same text.
#[test]
fn an_order_can_be_shown() {
    let show = |body: &str| {
        let code = format!("fn f(a: bool) {{ {body} }}");
        let tree = zeroday_rust::read(code);
        let project = Project::new(
            vec![("src/lib.rs".to_owned(), tree)],
            Vec::new(),
            zeroday_libraries::known(),
        );
        let (file, tree) = project
            .files()
            .next()
            .map(|(id, file)| (id, &file.tree))
            .unwrap();
        let is_root = |&node: &NodeId| Order::is_root(tree.kind(node));
        let node = tree.nodes().find(is_root).unwrap();
        Order::of(&project, Place { file, node }).text(tree)
    };
    // Each answer says what it leads to, and each end where it is.
    let text = show("if a { b()? } else { c() }");
    let expected = [
        "start 1@0..44 Function `fn f(a: bool) { if a { b()? } ` -> 1@5..6 Binding `a`",
        "[1@19..20 Path `a` is true, no error false, new true] -> 1@23..26 Call `b()`",
        "[1@19..20 Path `a` is false, no error false, new true] -> 1@37..40 Call `c()`",
        "`b()?` [ends Error at 1@23..27 OrReturn `b()?`] -> ",
        "[ends End at 1@37..40 Call `c()`] -> 1@35..42 Block `{ c() }`",
    ];
    for expected in expected {
        assert!(text.contains(expected), "{expected} in\n{text}");
    }
    // The point between a list and its loop has no code.
    assert!(show("for x in c() {}").contains("Call `c()` -> 1@"));
    assert_ne!(show("b(); c()"), show("c(); b()"));
}
