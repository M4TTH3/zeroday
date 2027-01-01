//! Rust code as core steps.

use std::path::Path;
use std::sync::Arc;

use zeroday_ast::steps::{Reader, StepKind};
use zeroday_ast::{Kind, Libraries, Library, NodeId, Order, Place, Project};

fn project(code: &str) -> Project {
    project_with(code, zeroday_libraries::known())
}

fn project_with(code: &str, libraries: Arc<Libraries>) -> Project {
    let tree = zeroday_rust::read(code.to_owned());
    let files = vec![("src/lib.rs".to_owned(), tree)];
    Project::new(files, Vec::new(), libraries)
}

/// Every function and every condition of a project, with the steps of each.
fn check_all(path: &str, project: &Project, found: &mut Vec<String>) {
    for (file, one) in project.files() {
        let tree = &one.tree;
        let Some(language) = tree.language() else {
            continue;
        };
        for node in tree.nodes() {
            let line = tree.line(tree.node(node).span.start);
            for reader in [Reader::Order, Reader::Data] {
                let body = match *tree.kind(node) {
                    Kind::If { condition, .. } | Kind::While { condition, .. } => {
                        let node = condition;
                        language.question(project, Place { file, node }, reader)
                    }
                    ref kind if Order::is_root(kind) => {
                        language.body(project, Place { file, node }, reader)
                    }
                    _ => None,
                };
                for mistake in body.iter().flat_map(|body| body.mistakes(one)) {
                    found.push(format!("{path}:{line} {reader:?} {mistake}"));
                }
            }
        }
    }
}

fn files(folder: &Path, found: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(&path, found);
        } else if path.extension().is_some_and(|end| end == "rs") {
            let code = std::fs::read_to_string(&path).unwrap();
            found.push((path.display().to_string(), code));
        }
    }
}

#[test]
fn all_code_of_zeroday_can_be_cut_into_steps() {
    let mut all = Vec::new();
    files(&Path::new(env!("CARGO_MANIFEST_DIR")).join(".."), &mut all);
    let mut found = Vec::new();
    for (path, code) in all {
        check_all(&path, &project(&code), &mut found);
    }
    assert!(
        found.is_empty(),
        "{}\n{}",
        found.len(),
        found[..found.len().min(40)].join("\n")
    );
}

/// The threads of a scan have 32 MB, and the ones of a test only 2 MB.
#[test]
fn long_and_deep_code_has_steps() {
    let long = 5_000;
    let codes = [
        format!("fn f() {{ a{} }}", " + a".repeat(long)),
        format!("fn f() {{ a{}; }}", " && a".repeat(long)),
        format!("fn f() {{ a{} }}", ".b(c)?".repeat(long)),
        format!("fn f() {{ if a {{}}{} }}", " else if a {}".repeat(long)),
        format!("fn f() {{ {} }}", "if a { b(); }".repeat(long)),
        format!("fn f() {{ {} }}", "#[cfg(a)] b();".repeat(long)),
        format!(
            "fn f() {{ {} }}",
            "for a in b { if c { break; } }".repeat(long)
        ),
        format!("fn f() {{ {}a{} }}", "(".repeat(long), ")".repeat(long)),
        format!("fn f() {{ {}a{} }}", "{ ".repeat(long), " }".repeat(long)),
        format!(
            "fn f() {{ {}a{} }}",
            "loop { ".repeat(long),
            " }".repeat(long)
        ),
    ];
    for code in codes {
        let project = project(&code);
        let mut found = Vec::new();
        check_all("", &project, &mut found);
        assert_eq!(found, [""; 0]);
    }
}

/// Each name has all the parts above it, so 180 patterns with a name in each need 180 * 180 / 2 of
/// them if nobody makes them shorter.
#[test]
fn a_name_in_a_deep_pattern_has_only_a_few_parts() {
    let depth = 180;
    let names = |last: &str| {
        let open = (0..depth).fold(String::new(), |all, name| all + &format!("(a{name}, "));
        format!("{open}{last}{}", ")".repeat(depth))
    };
    for code in [
        format!("fn f() {{ let {} = b; }}", names("_")),
        format!("fn f(mut c: C) {{ {} = b; }}", names("c")),
    ] {
        let project = project(&code);
        let (file, one) = project.files().next().unwrap();
        let is_root = |&node: &NodeId| Order::is_root(one.tree.kind(node));
        let node = one.tree.nodes().find(is_root).unwrap();
        let language = one.tree.language().unwrap();
        let place = Place { file, node };
        let body = language.body(&project, place, Reader::Data).unwrap();
        assert_eq!(body.mistakes(one), [""; 0]);
        let steps = body.blocks.iter().flat_map(|block| &block.steps);
        let parts = steps.map(|step| match &step.kind {
            StepKind::Copy { from: spot, .. } | StepKind::Ref { of: spot, .. } => spot.parts.len(),
            _ => 0,
        });
        let parts: Vec<usize> = parts.collect();
        assert!(parts.iter().sum::<usize>() > depth, "{parts:?}");
        assert!(parts.iter().max() < Some(&20), "{parts:?}");
    }
}

/// A language that has this wrong would lose what somebody writes to another name of the same value.
#[test]
fn the_step_for_a_new_name_has_to_be_about_it() {
    let project = project("fn f(b: B) { let a = b; }");
    let (file, one) = project.files().next().unwrap();
    let find = |is_it: fn(&Kind) -> bool| {
        let mut all = one.tree.nodes();
        all.find(|&node| is_it(one.tree.kind(node))).unwrap()
    };
    let node = find(|kind| matches!(kind, Kind::Function { .. }));
    let line = find(|kind| matches!(kind, Kind::Let { .. }));
    let language = one.tree.language().unwrap();
    let body = language.body(&project, Place { file, node }, Reader::Data);
    let mut body = body.unwrap();
    let names = body.names.clone();
    let steps = body.blocks.iter_mut().flat_map(|block| &mut block.steps);
    for step in steps {
        if let StepKind::Copy { to, .. } = step.kind
            && names[to.index()].is_some()
        {
            step.node = line;
        }
    }
    let expected = "the step for the new variable in line 1 is not about its name";
    assert!(body.mistakes(one).contains(&expected.to_owned()));
}

/// Each of these takes less than 0.1 seconds, and took many seconds when each name or value went
/// through all that came before it.
#[test]
fn many_names_and_values_are_fast() {
    let many = 20_000;
    let versions = 5_000;
    let codes = [
        format!("fn f() {{ let ({0}) = ({0}); }}", "a, ".repeat(many)),
        format!(
            "fn f(a: A) {{ {} }}",
            "#[cfg(b)] let a = a;".repeat(versions)
        ),
    ];
    for code in codes {
        let project = project(&code);
        let start = zeroday_rust::thread_time();
        let (file, one) = project.files().next().unwrap();
        let language = one.tree.language().unwrap();
        for node in one.tree.nodes() {
            language.body(&project, Place { file, node }, Reader::Data);
        }
        let time = zeroday_rust::thread_time() - start;
        let start: String = code.chars().take(40).collect();
        assert!(time.as_secs() < 2, "{start} {time:?}");
    }
}

/// The steps of each function and closure, without the lines that only say that some code is done.
fn steps(code: &str, reader: Reader) -> String {
    steps_in(&project(code), reader)
}

fn steps_in(project: &Project, reader: Reader) -> String {
    let (file, one) = project.files().next().unwrap();
    let language = one.tree.language().unwrap();
    // Any other code has steps too, but those are not what the tests are about.
    let is_root = |&node: &NodeId| {
        let text = one.tree.text(one.tree.node(node).span);
        Order::is_root(one.tree.kind(node)) || text.starts_with("stream!")
    };
    let bodies = one.tree.nodes().filter(is_root).filter_map(|node| {
        let place = Place { file, node };
        let body = language.body(project, place, reader)?;
        assert_eq!(body.mistakes(one), [""; 0], "{}", one.tree.source());
        let text = body.text(one);
        let lines = text.lines().filter_map(|line| {
            let (start, what) = line.split_at(5);
            match (start.trim(), what.starts_with("done ")) {
                ("", true) => None,
                (start, true) => Some(start),
                _ => Some(line.trim_end()),
            }
        });
        Some(lines.collect::<Vec<_>>().join("\n"))
    });
    bodies.collect::<Vec<_>>().join("\n\n")
}

#[track_caller]
fn check(code: &str, expected: &str) {
    check_for(Reader::Order, code, expected);
}

#[track_caller]
fn check_for(reader: Reader, code: &str, expected: &str) {
    let steps = steps(code, reader);
    assert_eq!(steps, expected.trim(), "{code}\n\n{steps}");
}

#[test]
fn a_question_mark_ends_the_function_if_there_is_an_error() {
    check(
        r#"fn load(id: u32) -> Result<User, Error> {
    let row = find(id)?;
    Ok(User::from(row))
}"#,
        r#"
b0:  id = input 0
     _1 = copy id
     _2 = call find(_1)
     branch _2 is ok: b2, else b1
b1:  _3 = copy _2.error
     _4 = call into(_3)
     _5 = make {error: _4}
     end error _5
b2:  mark find(id)? went well
     _6 = copy _2.ok
     row = copy _6
     _8 = copy row
     _9 = call User::from(_8)
     _10 = make {ok: _9}
     mark last value Ok(User::from(row))
     end _10
"#,
    );
}

#[test]
fn an_if_has_two_ways_that_meet() {
    check(
        r#"fn f(a: u8) -> u8 {
    if a > 1 { one(a) } else { 2 }
}"#,
        r#"
b0:  a = input 0
     _1 = copy a
     _2 = const 1
     _3 = op _1 > _2
     branch _3 is true: b1, else b2
b1:  mark a > 1 is true
     _4 = copy a
     _5 = call one(_4)
     mark last value one(a)
     _7 = copy _5
     goto b4
b2:  mark a > 1 is false
     goto b3
b3:  _6 = const 2
     mark last value 2
     _7 = copy _6
     goto b4
b4:
     end _7
"#,
    );
}

#[test]
fn each_part_of_a_condition_is_a_question() {
    check(
        r#"fn f(a: bool, b: bool) {
    if a && !b { run(); }
}"#,
        r#"
b0:  a = input 0
     b = input 1
     _2 = copy a
     branch _2 is true: b1, else b2
b1:  mark a is true
     _3 = copy b
     branch _3 is true: b3, else b4
b2:  mark a is false
     goto b7
b3:  mark b is true
     goto b6
b4:  mark b is false
     goto b5
b5:  mark !b is true
     mark a && !b is true
     _4 = call run()
     goto b8
b6:  mark !b is false
     goto b7
b7:  mark a && !b is false
     goto b8
b8:
     mark last value if a && !b { run(); }
     end
"#,
    );
    check(
        r#"fn f(a: bool, b: bool) -> bool {
    let c = a || b;
    !c
}"#,
        r#"
b0:  a = input 0
     b = input 1
     _2 = copy a
     branch _2 is true: b1, else b2
b1:  mark a is true
     goto b6
b2:  mark a is false
     goto b3
b3:  _3 = copy b
     branch _3 is true: b4, else b5
b4:  mark b is true
     goto b6
b5:  mark b is false
     goto b7
b6:  mark a || b is true
     _4 = const true
     goto b8
b7:  mark a || b is false
     _4 = const false
     goto b8
b8:
     c = copy _4
     _6 = copy c
     branch _6 is true: b9, else b10
b9:  mark c is true
     goto b12
b10: mark c is false
     goto b11
b11: mark !c is true
     goto b13
b12: mark !c is false
     goto b13
b13: _7 = op ! _6
     mark last value !c
     end _7
"#,
    );
}

#[test]
fn an_arm_is_tried_if_the_one_before_it_does_not_fit() {
    check(
        r#"fn f(shape: Shape) -> u8 {
    match shape {
        Shape::Circle(size, ..) if size > 1 => size,
        Shape::Box { width, .. } | Shape::Line { width } => width,
        _ => 0,
    }
}"#,
        r#"
b0:  shape = input 0
     _1 = ref shape
     branch _1 is like Shape::Circle(size, ..): b1, else b2
b1:
     size = copy _1.Shape::Circle.0
     mark Shape::Circle(size, ..) is true
     _3 = copy size
     _4 = const 1
     _5 = op _3 > _4
     branch _5 is true: b3, else b4
b2:  mark Shape::Circle(size, ..) is false
     goto b5
b3:  mark size > 1 is true
     _6 = copy size
     mark last value size
     _12 = copy _6
     goto b13
b4:  mark size > 1 is false
     goto b5
b5:  branch _1 is like Shape::Box { width, .. } | Sha..: b6, else b10
b6:
     branch b7 or b8
b7:  _7 = copy _1.Shape::Box.width
     width = copy _7
     goto b9
b8:  _9 = copy _1.Shape::Line.width
     width = copy _9
     goto b9
b9:  mark Shape::Box { width, .. } | Sha.. is true
     _10 = copy width
     mark last value width
     _12 = copy _10
     goto b13
b10: mark Shape::Box { width, .. } | Sha.. is false
     goto b11
b11:
     _11 = const 0
     mark last value 0
     _12 = copy _11
     goto b13
b12: end never
b13:
     end _12
"#,
    );
}

#[test]
fn a_loop_goes_back_until_something_leaves_it() {
    check(
        r#"fn f(all: Vec<u8>) {
    for one in all {
        if one == 0 { continue; }
        run(one);
    }
}"#,
        r#"
b0:  all = input 0
     _1 = copy all
     goto b1
b1:  _2 = call next(_1)
     branch _2 is ok: b2, else b7
b2:
     one = copy _2.some
     _4 = copy one
     _5 = const 0
     _6 = op _4 == _5
     branch _6 is true: b3, else b4
b3:  mark one == 0 is true
     goto b1
b4:  mark one == 0 is false
     goto b6
b5:
     goto b6
b6:
     _7 = copy one
     _8 = call run(_7)
     goto b1
b7:
     mark last value for one in all { if one == 0 {..
     end
"#,
    );
    check(
        r#"fn f() -> u8 {
    'outer: loop {
        while ask() { break 'outer 1; }
    }
}"#,
        r#"
b0:  goto b1
b1:  _1 = call ask()
     branch _1 is true: b2, else b3
b2:  mark ask() is true
     _2 = const 1
     _0 = copy _2
     goto b6
b3:  mark ask() is false
     goto b5
b4:
     goto b1
b5:
     goto b1
b6:
     mark last value 'outer: loop { while ask() { b..
     end _0
"#,
    );
    check(
        r#"fn f(a: u8) -> u8 {
    'done: {
        if a == 1 { break 'done 2; }
        3
    }
}"#,
        r#"
b0:  a = input 0
     _2 = copy a
     _3 = const 1
     _4 = op _2 == _3
     branch _4 is true: b1, else b2
b1:  mark a == 1 is true
     _5 = const 2
     _1 = copy _5
     goto b5
b2:  mark a == 1 is false
     goto b4
b3:
     goto b4
b4:
     _6 = const 3
     _1 = copy _6
     goto b5
b5:
     mark last value 'done: { if a == 1 { break 'do..
     end _1
"#,
    );
}

#[test]
fn a_write_goes_to_the_place_that_the_code_names() {
    check(
        r#"fn f(mut user: User, name: String) {
    user.name = name;
    user.names[0] += 1;
    let all = &mut user.names;
    *all = more();
    (user.a, _) = two();
}"#,
        r#"
b0:  user = input 0
     name = input 1
     _2 = copy name
     _3 = ref user
     _4 = ref _3.name
     replace _4 = _2
     _5 = const 1
     _6 = ref user
     _7 = ref _6.names
     _8 = const 0
     _9 = ref _7[_8]
     add _9 += _5
     _10 = ref user
     _11 = ref _10.names
     _12 = ref mut _11
     all = copy _12
     _14 = call more()
     _15 = ref all
     _16 = ref _15.*
     replace _16 = _14
     _17 = call two()
     _18 = ref user
     _19 = ref _18.a
     _20 = copy _17.0
     replace _19 = _20
     mark last value { user.name = name; user.names..
     end
"#,
    );
}

#[test]
fn a_pattern_takes_a_value_apart() {
    check(
        r#"fn f((a, .., z): (A, B, C), old: Old) {
    let Old { ref mut name, age: Some(age) } = old else { return };
    let [first, _] = name;
    let (c, d) = (first, age);
}"#,
        r#"
b0:  _0 = input 0
     a = copy _0.0
     z = copy _0.last-0
     old = input 1
     _4 = ref old
     branch _4 is like Old { ref mut name, age: Some(..: b3, else b1
b1:  mark let Old { ref mut name, age: S.. is false
     end return
b2:
     end never
b3:  mark let Old { ref mut name, age: S.. is true
     _5 = copy _4.Old.name
     name = ref mut _5
     _7 = copy _4.Old.age
     age = copy _7.some
     _9 = ref name
     first = copy _9[?]
     _11 = copy first
     _12 = copy age
     _13 = make (_11, _12)
     c = copy _11
     d = copy _12
     mark last value { let Old { ref mut name, age:..
     end
"#,
    );
}

#[test]
fn a_new_value_knows_its_parts() {
    check(
        r#"fn f(name: String, old: User) -> User {
    let all = ([1, 2], name, 1..3);
    User { name: all.1, age: -all.0[1] as u8, ..old }
}"#,
        r#"
b0:  name = input 0
     old = input 1
     _2 = const 1
     _3 = const 2
     _4 = make [_2, _3]
     _5 = copy name
     _6 = const 1
     _7 = const 3
     _8 = make range {0: _6, 1: _7}
     _9 = make (_4, _5, _8)
     all = copy _9
     _11 = ref all
     _12 = copy _11.1
     _13 = ref all
     _14 = ref _13.0
     _15 = const 1
     _16 = copy _14[_15]
     _17 = op - _16
     _18 = op as _17
     _19 = copy old
     _20 = make User {name: _12, age: _18, .._19}
     mark last value User { name: all.1, age: -all...
     end _20
"#,
    );
}

#[test]
fn a_closure_is_a_body_of_its_own() {
    check(
        r#"fn f(name: String) {
    let add = |more: u8| run(&name, more);
    add(1);
}"#,
        r#"
b0:  name = input 0
     _1 = function [name]
     add = copy _1
     _3 = const 1
     _4 = call value add(_3)
     mark last value { let add = |more: u8| run(&na..
     end

b0:  more = input 0
     _2 = ref name
     _3 = ref _2
     _4 = copy more
     _5 = call run(_3, _4)
     mark last value run(&name, more)
     end _5
"#,
    );
}

/// So the function around it cannot have a step for its code.
#[test]
fn a_step_about_a_closure_inside_is_a_mistake() {
    let project = project("fn f() { let run = || stop(); }");
    let (file, one) = project.files().next().unwrap();
    let tree = &one.tree;
    let find = |text: &str| {
        let mut all = tree.nodes();
        let node = all.find(|&node| tree.text(tree.node(node).span).starts_with(text));
        node.unwrap()
    };
    let place = Place {
        file,
        node: find("fn f"),
    };
    let mut body = tree
        .language()
        .and_then(|language| language.body(&project, place, Reader::Order))
        .unwrap();
    assert_eq!(body.mistakes(one), [""; 0]);
    body.blocks[0].end.node = find("stop()");
    let expected = ["b0 has a step about line 1, which is somewhere else"];
    assert_eq!(body.mistakes(one), expected);
}

#[test]
fn an_async_block_is_a_body_of_its_own() {
    check(
        r#"async fn f(one: Job) {
    let later = async { one.await };
    later.await;
}"#,
        r#"
b0:  one = input 0
     _1 = function [one]
     later = copy _1
     _3 = copy later
     _4 = call await(_3)
     mark last value { let later = async { one.awai..
     end

b0:  _1 = copy one
     _2 = call await(_1)
     mark last value one.await
     end _2
"#,
    );
}

/// A name has a value even if no `#[cfg]` fits, because the code after it reads the name.
#[test]
fn only_one_of_two_builds_runs_a_line() {
    check(
        r#"fn f(a: u8) {
    #[cfg(unix)]
    let b = a;
    #[cfg(not(unix))]
    let b = 2;
    run(b);
}"#,
        r#"
b0:  a = input 0
     b = const ()
     _2 = const ()
     _3 = const ()
     branch b1 or b2
b1:  _4 = copy a
     b = copy _4
     goto b3
b2:  _5 = const 2
     b = copy _5
     goto b3
b3:  _6 = copy b
     _7 = call run(_6)
     mark last value { #[cfg(unix)] let b = a; #[cf..
     end
"#,
    );
}

/// Only some builds have the first input, so the second one can be the first.
#[test]
fn an_input_after_two_others_can_have_three_numbers() {
    let steps = steps(
        "fn f(#[cfg(a)] a: A, #[cfg(b)] b: B, c: C) {}",
        Reader::Order,
    );
    for expected in ["a = input 0\n", "b = input 0 or 1\n", "c = input 0 to 2\n"] {
        assert!(steps.contains(expected), "{expected} in {steps}");
    }
}

#[test]
fn an_input_that_some_builds_do_not_have_moves_the_others() {
    check(
        r#"fn f(#[cfg(unix)] a: u8, b: u8) {
    #[cfg(test)]
    run(b);
}"#,
        r#"
b0:  a = const ()
     branch b2 or b1
b1:  a = input 0
     goto b2
b2:  b = input 0 or 1
     branch b4 or b3
b3:  _2 = copy b
     _3 = call run(_2)
     goto b5
b4:  _3 = const ()
     goto b5
b5:
     mark last value { #[cfg(test)] run(b); }
     end
"#,
    );
}

#[test]
fn one_branch_of_a_select_runs() {
    check(
        r#"async fn f() {
    select! {
        one = first() => run(one),
        _ = second() => return,
    }
}"#,
        r#"
b0:  goto b1
b1:  branch b2 or b8
b2:  _0 = call first()
     branch _0 is like one: b3, else b4
b3:
     one = copy _0
     mark one = first() is true
     mark one = first() is true
     branch b1 or b6
b4:  mark one = first() is false
     goto b5
b5:  mark one = first() is false
     goto b7
b6:  _2 = copy one
     _3 = call run(_2)
     mark last value run(one)
     _5 = copy _3
     goto b15
b7:  goto b1
b8:  _4 = call second()
     branch _4 is like _: b9, else b10
b9:
     mark _ = second() is true
     mark _ = second() is true
     branch b1 or b12
b10: mark _ = second() is false
     goto b11
b11: mark _ = second() is false
     goto b14
b12:
     end return
b13:
     _5 = const ()
     goto b15
b14: goto b1
b15:
     end _5
"#,
    );
}

#[test]
fn a_check_ends_the_function_if_it_fails() {
    check(
        r#"fn f(a: u8) -> Result<()> {
    ensure!(a > 1, "{a} is small");
    if a > 9 { bail!("large"); }
    assert!(a != 2);
    panic!()
}"#,
        r#"
b0:  a = input 0
     _1 = copy a
     _2 = const 1
     _3 = op _1 > _2
     branch _3 is true: b1, else b2
b1:  mark a > 1 is true
     _8 = copy a
     _9 = const 9
     _10 = op _8 > _9
     branch _10 is true: b4, else b5
b2:  mark a > 1 is false
     goto b3
b3:  _4 = const "{a} is small"
     _5 = ref a
     _6 = unknown [_4, _5]
     _7 = make {error: _6}
     end error _7
b4:  mark a > 9 is true
     _11 = const "large"
     _12 = call bail!(_11)
     _13 = make {error: _12}
     end error _13
b5:  mark a > 9 is false
     goto b7
b6:
     goto b7
b7:
     _14 = copy a
     _15 = const 2
     _16 = op _14 != _15
     branch _16 is true: b8, else b9
b8:  mark a != 2 is true
     _17 = call panic!()
     end crash
b9:  mark a != 2 is false
     goto b10
b10:
     end crash
b11:
     end _17
"#,
    );
}

#[test]
fn a_question_in_a_macro_is_like_any_other() {
    check(
        r#"fn f(a: Option<u8>) {
    if matches!(a, Some(b) if b > 1) { run(); }
}"#,
        r#"
b0:  a = input 0
     _1 = ref a
     branch _1 is like Some(b): b1, else b2
b1:
     b = copy _1.some
     mark Some(b) is true
     _3 = copy b
     _4 = const 1
     _5 = op _3 > _4
     branch _5 is true: b3, else b4
b2:  mark Some(b) is false
     goto b5
b3:  mark b > 1 is true
     mark a, Some(b) if b > 1 is true
     mark matches!(a, Some(b) if b > 1) is true
     _6 = call run()
     goto b7
b4:  mark b > 1 is false
     goto b5
b5:  mark a, Some(b) if b > 1 is false
     goto b6
b6:  mark matches!(a, Some(b) if b > 1) is false
     goto b7
b7:
     mark last value if matches!(a, Some(b) if b > ..
     end
"#,
    );
}

/// Small pieces of code, each with the steps that could go wrong.
#[test]
fn small_code_has_the_right_steps() {
    for (code, expected) in [
        // The `n` is not all.
        (
            "fn f(a: A) { let Some(n @ Some(m)) = a else { return }; }",
            "n = copy _1.some\n     m = copy _1.some.some\n",
        ),
        // Counted from the end, also if nothing is before the `..`.
        ("fn f(a: A) { let T(.., b) = a; }", "b = copy _1.T.last-0\n"),
        // An empty list is a question.
        (
            "fn f(a: A) { match a { [] => 1, _ => 2 }; }",
            "branch _1 is like []:",
        ),
        // What comes before the dot is the first input.
        (
            "fn f(a: A, c: C) { a.b(c); }",
            "_2 = ref a\n     _3 = copy c\n     _4 = call .b(_2, _3)\n",
        ),
        (
            "fn f(a: A, c: C) { let (b, (d, e)) = (a, (c, 1)); }",
            "b = copy _2\n     d = copy _3\n     e = copy _4\n",
        ),
        ("fn f(a: A) { let b = Some(a); }", "make {some: _1}\n"),
        // Only once, also if it is used twice.
        ("fn f(a: A) { let b = || a + a; }", "function [a]\n"),
        // The comment does not say how to take the `b`.
        (
            "fn f(a: A) { let ( // no ref
            b, ref c) = a; }",
            "b = copy _1.0\n     c = ref _1.1\n",
        ),
        // The macro can leave the loop, which has no value then.
        (
            "macro_rules! stop { () => { break } }
            fn f(a: bool) { let b = loop { if a { break 1; } stop!(); }; }",
            "_4 = call stop!()\n     goto b7\nb7:  _1 = const ()\n",
        ),
    ] {
        let steps = steps(code, Reader::Order);
        assert!(steps.contains(expected), "{code}\n{expected}\n{steps}");
    }
}

/// A condition on its own gives yes or no.
#[test]
fn a_condition_can_have_steps_of_its_own() {
    let project = project("fn f(a: bool) { if !a { b(); } }");
    let (file, one) = project.files().next().unwrap();
    let tree = &one.tree;
    let text = |node: &NodeId| tree.text(tree.node(*node).span);
    let node = tree.nodes().find(|node| text(node) == "!a").unwrap();
    let language = tree.language().unwrap();
    let question = language.question(&project, Place { file, node }, Reader::Order);
    let question = question.unwrap();
    assert_eq!(question.mistakes(one), [""; 0]);
    let expected = "\
b0:  _1 = copy a
     branch _1 is true: b1, else b2
b1:  mark a is true
     goto b4
b2:  mark a is false
     goto b3
b3:  mark !a is true
     _3 = const true
     end value _3
b4:  mark !a is false
     goto b5
b5:  _2 = const false
     end value _2
";
    assert_eq!(question.text(one), expected);
}

/// How many values some code has.
#[test]
fn code_knows_its_value() {
    let code = "fn f(a: A, b: bool) {
        let c = a.b.c(1);
        let d = !b;
        let e = b && c;
        if b || d { run(|| g(e)); }
        while b {}
        return d;
    }";
    let project = project(code);
    let (file, one) = project.files().next().unwrap();
    let tree = &one.tree;
    let find = |text: &str| {
        let mut all = tree.nodes();
        let node = all.find(|&node| tree.text(tree.node(node).span) == text);
        node.unwrap_or_else(|| panic!("{text}"))
    };
    let is_root = |&node: &NodeId| Order::is_root(tree.kind(node));
    let node = tree.nodes().find(is_root).unwrap();
    let language = tree.language().unwrap();
    let place = Place { file, node };
    let body = language.body(&project, place, Reader::Data).unwrap();
    for (code, count) in [
        ("a.b", 1),
        ("a.b.c(1)", 1),
        ("c", 1),
        ("1", 1),
        ("!b", 1),
        ("b && c", 1),
        ("|| g(e)", 1),
        ("run(|| g(e))", 1),
        // These give nothing.
        ("while b {}", 0),
        ("return d", 0),
        // Only the answers count here.
        ("b || d", 0),
        // It is in the closure.
        ("g(e)", 0),
    ] {
        let node = find(code);
        let values: Vec<_> = body.values_of(node).collect();
        assert_eq!(values.len(), count, "{code}");
        let made = values.iter().filter_map(|&var| body.made_by(var));
        assert!(
            made.map(|step| step.node).all(|made| made == node),
            "{code}"
        );
    }
}

/// Checks the steps for both readers, for code where they do not agree yet.
#[track_caller]
fn check_both(code: &str, order: &str, data: &str) {
    check_for(Reader::Order, code, order);
    check_for(Reader::Data, code, data);
}

// What the two old readers did not agree on, see `Difference`.

/// `Ready`, `AssertEqual` and `MaybeSkipped`.
#[test]
fn a_macro_may_not_run_or_end_the_function() {
    check_both(
        r#"fn f(a: u8) { debug!("{a}"); assert_eq!(a, 1); ready!(ask(a)); }"#,
        r#"
b0:  a = input 0
     branch b2 or b1
b1:  _1 = const "{a}"
     _2 = ref a
     goto b3
b2:  _1 = const ()
     _2 = const ()
     goto b3
b3:  _3 = call debug!(_1, _2)
     _4 = ref a
     _5 = const 1
     _6 = op _4 == _5
     branch _6 is true: b4, else b5
b4:  mark assert_eq!(a, 1) is true
     _7 = copy a
     _8 = call ask(_7)
     branch b6 or b7
b5:  mark assert_eq!(a, 1) is false
     end crash
b6:  _9 = copy _8.inside
     mark last value { debug!("{a}"); assert_eq!(a,..
     end
b7:
     end return
"#,
        r#"
b0:  a = input 0
     _1 = const "{a}"
     _2 = ref a
     _3 = call debug!(_1, _2)
     _4 = ref a
     _5 = const 1
     _6 = call assert_eq!(_4, _5)
     _7 = copy a
     _8 = call ask(_7)
     _9 = call ready!(_8)
     mark last value { debug!("{a}"); assert_eq!(a,..
     end
"#,
    );
}

/// `OneOfSeveral` and `MissingPart`.
#[test]
fn one_of_two_lines_with_a_cfg_runs() {
    check_both(
        r#"fn f() { #[cfg(unix)] a(); #[cfg(not(unix))] b(); c(#[cfg(unix)] d()); }"#,
        r#"
b0:  _0 = const ()
     _1 = const ()
     branch b1 or b2
b1:  _2 = call a()
     _0 = copy _2
     goto b3
b2:  _3 = call b()
     _1 = copy _3
     goto b3
b3:  branch b5 or b4
b4:  _4 = call d()
     goto b6
b5:  _4 = const ()
     goto b6
b6:  _5 = call c(_4)
     mark last value { #[cfg(unix)] a(); #[cfg(not(..
     end
"#,
        r#"
b0:  branch b2 or b1
b1:  _0 = call a()
     goto b3
b2:  _0 = const ()
     goto b3
b3:  branch b5 or b4
b4:  _1 = call b()
     goto b6
b5:  _1 = const ()
     goto b6
b6:  _2 = call d()
     _3 = call c(_2)
     mark last value { #[cfg(unix)] a(); #[cfg(not(..
     end
"#,
    );
}

/// Brackets can be around one pattern, a tuple or a list.
#[test]
fn brackets_do_not_always_take_a_value_apart() {
    for (code, expected) in [
        (
            "match a { (E::A(b, c) | E::B(b, c)) => 1, _ => 2 };",
            "b = copy _1.E::A.0\n     c = copy _1.E::A.1\n",
        ),
        ("let ((b, c)) = a;", "b = copy _1.0\n     c = copy _1.1\n"),
        ("let (b,) = a;", "b = copy _1.0\n"),
        // The rest is a list too, and not one of the items.
        (
            "let [b, c @ ..] = a;",
            "b = copy _1[?]\n     c = copy _1[..]\n",
        ),
        ("a[1..].b();", "_4 = ref _1[..]\n     _5 = call .b(_4)\n"),
        ("a[..].b();", "_3 = ref _1\n     _4 = call .b(_3)\n"),
        ("a[1].b();", "_3 = ref _1[_2]\n     _4 = call .b(_3)\n"),
    ] {
        let steps = steps(&format!("fn f(a: A) {{ {code} }}"), Reader::Order);
        assert!(steps.contains(expected), "{code}\n{steps}");
    }
}

/// On the left of a `=`, they look like calls and new values to the parser.
#[test]
fn a_pattern_can_be_on_the_left() {
    for (pattern, expected) in [
        ("W(a, b)", "a = copy _2.W.0\n     b = copy _2.W.1\n"),
        ("W(a)", "a = copy _2.W.inside\n"),
        (
            "S { x: a, b, .. }",
            "a = copy _2.S.x\n     b = copy _2.S.b\n",
        ),
        ("Some(a)", "a = copy _2.some\n"),
        ("Err((_, b))", "b = copy _2.error.1\n"),
        ("(.., a, _)", "a = copy _2.last-1\n"),
        (
            "[a, .., c.d]",
            "_5 = copy _2[?]\n     a = copy _2[?]\n     replace _4 = _5\n",
        ),
    ] {
        let code = format!("fn f(mut a: A, mut b: A) {{ {pattern} = e(); }}");
        let steps = steps(&code, Reader::Order);
        assert!(steps.contains(expected), "{code}\n{steps}");
        assert_eq!(steps.matches("call").count(), 1, "{steps}");
    }
}

/// With a `#[cfg]`, both `a` are the same variable. A reference would lead to the new one.
#[test]
fn a_cfg_can_replace_what_it_takes_apart() {
    for (code, expected) in [
        (
            "fn f(a: A) { #[cfg(unix)] let (a, b) = a; c(a, b); }",
            "_2 = copy a\n     a = copy _2.0\n     b = copy _2.1\n",
        ),
        // Here they are two.
        (
            "fn f(a: A) { let (a, b) = a; c(a, b); }",
            "_1 = ref a\n     a#2 = copy _1.0\n     b = copy _1.1\n",
        ),
    ] {
        let steps = steps(code, Reader::Order);
        assert!(steps.contains(expected), "{steps}");
    }
}

/// Each of the two can be what the block gives.
#[test]
fn a_block_can_end_with_several_cfgs() {
    check_both(
        "fn f(x: A) -> A { #[cfg(unix)] { x } #[cfg(not(unix))] { b() } }",
        "
b0:  x = input 0
     _1 = const ()
     _2 = const ()
     _3 = const ()
     branch b1 or b2
b1:  _4 = copy x
     _1 = copy _4
     _2 = copy _4
     goto b3
b2:  _5 = call b()
     _1 = copy _5
     _3 = copy _5
     goto b3
b3:
     mark last value { #[cfg(unix)] { x } #[cfg(not..
     end _1
",
        "
b0:  x = input 0
     _1 = const ()
     branch b2 or b1
b1:  _2 = copy x
     _1 = copy _2
     goto b3
b2:  _2 = const ()
     goto b3
b3:  branch b5 or b4
b4:  _3 = call b()
     _1 = copy _3
     goto b6
b5:  _3 = const ()
     goto b6
b6:
     mark last value { #[cfg(unix)] { x } #[cfg(not..
     end _1
",
    );
    // With a `;`, a line gives nothing.
    let code = "fn f(x: A) -> A { #[cfg(unix)] a(x); #[cfg(not(unix))] b() }";
    let steps = steps(code, Reader::Order);
    for expected in ["_1 = copy _4\n", "_2 = copy _5\n", "end _2"] {
        assert!(steps.contains(expected), "{steps}");
    }
}

/// In `let ok = !a();`, somebody asks for the answer of `a()`.
#[test]
fn a_not_is_a_question() {
    check_both(
        r#"fn f() { let ok = !a(); }"#,
        r#"
b0:  _0 = call a()
     branch _0 is true: b1, else b2
b1:  mark a() is true
     goto b4
b2:  mark a() is false
     goto b3
b3:  mark !a() is true
     goto b5
b4:  mark !a() is false
     goto b5
b5:  _1 = op ! _0
     ok = copy _1
     mark last value { let ok = !a(); }
     end
"#,
        r#"
b0:  _0 = call a()
     branch _0 is true: b1, else b2
b1:  mark a() is true
     goto b4
b2:  mark a() is false
     goto b3
b3:  mark !a() is true
     goto b5
b4:  mark !a() is false
     goto b5
b5:  _1 = op ! _0
     ok = copy _1
     mark last value { let ok = !a(); }
     end
"#,
    );
}

/// Its input is read like the one of `matches!` because of its name, but it can also leave.
#[test]
fn an_own_macro_with_such_a_name_can_leave() {
    check(
        r#"macro_rules! need_matches { ($x:expr, $y:pat) => { if !matches!($x, $y) { return; } } }
fn f(a: A) { need_matches!(a, Some(_)); c(); }"#,
        r#"
b0:  a = input 0
     branch b5 or b1
b1:  _1 = ref a
     mark Some(_) is true
     goto b4
b2:  mark Some(_) is false
     goto b3
b3:  end never
b4:
     _2 = const ()
     goto b6
b5:  _2 = const ()
     goto b6
b6:  _3 = call need_matches!(_2)
     branch b7 or b8
b7:  _4 = unknown []
     end return _4
b8:  _5 = call c()
     mark last value { need_matches!(a, Some(_)); c..
     end
"#,
    );
}

/// `AnyExit`, and `EndlessHasEnd`.
#[test]
fn nobody_reads_how_your_own_macro_leaves() {
    check_both(
        r#"macro_rules! stop { ($x:expr) => { return $x } }
fn f() { loop { stop!(a()); b(); } }"#,
        r#"
b0:  goto b1
b1:  branch b3 or b2
b2:  _1 = call a()
     goto b4
b3:  _1 = const ()
     goto b4
b4:  _2 = call stop!(_1)
     goto b5
b5:  end return _2
b6:  _3 = call b()
     goto b1
b7:
     end
"#,
        r#"
b0:  goto b1
b1:  _1 = call a()
     _2 = call stop!(_1)
     branch b2 or b3 or b4
b2:  end return _2
b3:  _0 = const ()
     goto b7
b4:  _3 = call b()
     mark endless
     branch b6 or b5
b5:  _0 = const ()
     goto b7
b6:  goto b1
b7:
     mark last value loop { stop!(a()); b(); }
     end _0
"#,
    );
}

/// `MacroRunsHere`.
#[test]
fn a_macro_in_a_function_may_run_there() {
    check_both(
        r#"fn f() { macro_rules! stop { () => { return a() } } b(); }"#,
        r#"
b0:
     _0 = call b()
     mark last value { macro_rules! stop { () => { ..
     end"#,
        r#"
b0:  branch b2 or b1
b1:  _0 = call a()
     end return _0
b2:
     _1 = call b()
     mark last value { macro_rules! stop { () => { ..
     end"#,
    );
}

/// Nothing leaves in the middle of a pattern.
#[test]
fn an_own_macro_in_a_pattern_does_not_leave() {
    check_both(
        r#"macro_rules! t { ("a") => { K::A }; ($x:expr) => { return $x } }
fn f(k: K) { match k { t!("a") => a(), _ => b() } }"#,
        r#"
b0:  k = input 0
     _1 = ref k
     branch _1 is like t!("a"): b1, else b2
b1:
     mark t!("a") is true
     _2 = call a()
     mark last value a()
     _4 = copy _2
     goto b5
b2:  mark t!("a") is false
     goto b3
b3:
     _3 = call b()
     mark last value b()
     _4 = copy _3
     goto b5
b4:  end never
b5:
     end _4"#,
        r#"
b0:  k = input 0
     _1 = ref k
     branch b1 or b3
b1:  branch _1 is like t!("a"): b2, else b4
b2:
     _2 = call a()
     mark last value a()
     _4 = copy _2
     goto b5
b3:
     _3 = call b()
     mark last value b()
     _4 = copy _3
     goto b5
b4:  end never
b5:
     end _4"#,
    );
}

/// `AnyArm`.
#[test]
fn any_arm_can_come_first() {
    check_both(
        r#"fn f(a: A) { match a { A::B(c) if d(c) => e(), f => g(f) } }"#,
        r#"
b0:  a = input 0
     _1 = ref a
     branch _1 is like A::B(c): b1, else b2
b1:
     c = copy _1.A::B.inside
     mark A::B(c) is true
     _3 = copy c
     _4 = call d(_3)
     branch _4 is true: b3, else b4
b2:  mark A::B(c) is false
     goto b5
b3:  mark d(c) is true
     _5 = call e()
     mark last value e()
     _9 = copy _5
     goto b7
b4:  mark d(c) is false
     goto b5
b5:
     f = copy _1
     _7 = copy f
     _8 = call g(_7)
     mark last value g(f)
     _9 = copy _8
     goto b7
b6:  end never
b7:
     end _9
"#,
        r#"
b0:  a = input 0
     _1 = ref a
     branch b1 or b5
b1:  branch _1 is like A::B(c): b2, else b6
b2:
     c = copy _1.A::B.inside
     _3 = copy c
     _4 = call d(_3)
     branch _4 is true: b3, else b4
b3:  mark d(c) is true
     _5 = call e()
     mark last value e()
     _9 = copy _5
     goto b7
b4:  mark d(c) is false
     goto b5
b5:
     f = copy _1
     _7 = copy f
     _8 = call g(_7)
     mark last value g(f)
     _9 = copy _8
     goto b7
b6:  end never
b7:
     end _9
"#,
    );
}

/// `OneRound`.
#[test]
fn a_select_waits_once_or_again() {
    check_both(
        r#"async fn f() { select! { a = b() => c(a), _ = d() => e() } }"#,
        r#"
b0:  goto b1
b1:  branch b2 or b8
b2:  _0 = call b()
     branch _0 is like a: b3, else b4
b3:
     a = copy _0
     mark a = b() is true
     mark a = b() is true
     branch b1 or b6
b4:  mark a = b() is false
     goto b5
b5:  mark a = b() is false
     goto b7
b6:  _2 = copy a
     _3 = call c(_2)
     mark last value c(a)
     _6 = copy _3
     goto b14
b7:  goto b1
b8:  _4 = call d()
     branch _4 is like _: b9, else b10
b9:
     mark _ = d() is true
     mark _ = d() is true
     branch b1 or b12
b10: mark _ = d() is false
     goto b11
b11: mark _ = d() is false
     goto b13
b12: _5 = call e()
     mark last value e()
     _6 = copy _5
     goto b14
b13: goto b1
b14:
     end _6
"#,
        r#"
b0:  goto b1
b1:  branch b16 or b9 or b2
b2:  _0 = call b()
     branch b1 or b3
b3:  branch _0 is like a: b4, else b5
b4:
     a = copy _0
     mark a = b() is true
     mark a = b() is true
     _2 = copy a
     _3 = call c(_2)
     _4 = copy _3
     goto b8
b5:  mark a = b() is false
     goto b6
b6:  mark a = b() is false
     goto b7
b7:  _4 = const ()
     goto b8
b8:
     _8 = copy _4
     goto b17
b9:  _5 = call d()
     branch b1 or b10
b10: branch _5 is like _: b11, else b12
b11:
     mark _ = d() is true
     mark _ = d() is true
     _6 = call e()
     _7 = copy _6
     goto b15
b12: mark _ = d() is false
     goto b13
b13: mark _ = d() is false
     goto b14
b14: _7 = const ()
     goto b15
b15:
     _8 = copy _7
     goto b17
b16: _8 = const ()
     goto b17
b17:
     mark last value select! { a = b() => c(a), _ =..
     end _8
"#,
    );
}

/// `ThenIsIf`.
#[test]
fn a_then_is_an_if() {
    check_both(
        r#"fn f(a: bool) -> Option<u8> { a.then(|| b()) }"#,
        r#"
b0:  a = input 0
     _1 = ref a
     _2 = function []
     _3 = call .then(_1, _2)
     mark last value a.then(|| b())
     end _3

b0:  _0 = call b()
     mark last value b()
     end _0
"#,
        r#"
b0:  a = input 0
     _1 = copy a
     branch _1 is true: b1, else b2
b1:  mark a is true
     _2 = function []
     _3 = call value _2()
     _4 = copy _3
     goto b4
b2:  mark a is false
     goto b3
b3:  _4 = const ()
     goto b4
b4:
     mark last value a.then(|| b())
     end _4

b0:  _0 = call b()
     mark last value b()
     end _0
"#,
    );
}

/// `StreamIsLater`.
#[test]
fn a_stream_can_have_its_own_steps() {
    check_both(
        r#"fn f() { stream! { yield a()?; } }"#,
        r#"
b0:  branch b4 or b1
b1:  _0 = call a()
     branch _0 is ok: b3, else b2
b2:  _1 = copy _0.error
     _2 = call into(_1)
     _3 = make {error: _2}
     end error _3
b3:  mark a()? went well
     _4 = copy _0.ok
     _5 = call yield(_4)
     _6 = const ()
     goto b5
b4:  _6 = const ()
     goto b5
b5:  _7 = call stream!(_6)
     mark last value stream! { yield a()?; }
     end _7

b0:  branch b4 or b1
b1:  _0 = call a()
     branch _0 is ok: b3, else b2
b2:  _1 = copy _0.error
     _2 = call into(_1)
     _3 = make {error: _2}
     end error _3
b3:  mark a()? went well
     _4 = copy _0.ok
     _5 = call yield(_4)
     _6 = const ()
     goto b5
b4:  _6 = const ()
     goto b5
b5:  _7 = call stream!(_6)
     mark last value stream! { yield a()?; }
     end _7
"#,
        r#"
b0:  _0 = function []
     mark last value stream! { yield a()?; }
     end _0

b0:  _0 = call a()
     branch _0 is ok: b2, else b1
b1:  _1 = copy _0.error
     _2 = call into(_1)
     _3 = make {error: _2}
     end error _3
b2:  mark a()? went well
     _4 = copy _0.ok
     _5 = call yield(_4)
     _6 = const ()
     end value _6
"#,
    );
}

#[test]
fn your_own_macro_can_leave_too() {
    check(
        r#"macro_rules! stop { ($x:expr) => { if $x { return; } else { break; } } }
fn f(a: bool) {
    loop { stop!(a); }
}"#,
        r#"
b0:  a = input 0
     goto b1
b1:  branch b3 or b2
b2:  _2 = ref a
     goto b4
b3:  _2 = const ()
     goto b4
b4:  _3 = call stop!(_2)
     branch b5 or b6
b5:  _4 = unknown []
     end return _4
b6:  _1 = const ()
     goto b8
b7:
     goto b1
b8:
     mark last value loop { stop!(a); }
     end _1
"#,
    );
}

/// Only if the macro gives back something of its input, and not if it only looks at it.
#[test]
fn a_macro_gives_back_what_it_got() {
    for (rules, expected) in [
        ("($x:expr) => { return $x }", "end return _1"),
        (
            "($x:expr) => { return Err($x) }",
            "_2 = make {error: _1}\n     end error _2",
        ),
        (
            "($x:expr) => { let y = format!(\"{}\", $x); return match y { 1 => 2, y => y } }",
            "end return _1",
        ),
        ("($x:expr) => { inner!($x) }", "end return _1"),
        (
            "($x:expr) => { if $x { return None; } }",
            "_2 = unknown []\n     end return _2",
        ),
        (
            "($x:expr) => { log($x); return $crate::NONE; }",
            "_2 = unknown []\n     end return _2",
        ),
        // The error of an input is no text that somebody put there.
        (
            "($x:expr) => { match $x { Ok(y) => y, Err(e) => return Err(e.into()) } }",
            "_2 = unknown []\n     end error _2",
        ),
        ("($x:expr) => { $x? }", "_2 = unknown []\n     end error _2"),
        // Only the second rule does, and the call uses the first one.
        (
            "($x:expr) => { return 1 }; ($x:expr, $y:expr) => { return $x }",
            "_2 = unknown []\n     end return _2",
        ),
    ] {
        let inner = "macro_rules! inner { ($x:expr) => { return $x } }";
        let code = format!("macro_rules! own {{ {rules} }} {inner} fn f() {{ own!(a()); b(); }}");
        let steps = steps(&code, Reader::Order);
        assert!(steps.contains(expected), "{code}\n{steps}");
    }
}

/// Each way out of a loop sets its value, also the one in a macro, and one without a value.
#[test]
fn every_way_out_gives_a_loop_its_value() {
    for body in [
        "stop!(a); if a { break 1; }",
        "if a { break 1; } stop!(a);",
        "stop!(a); if a { break; }",
        "if a { break; } stop!(a);",
    ] {
        let code = format!(
            "macro_rules! stop {{ ($x:expr) => {{ if $x {{ break; }} }} }}
            fn f(a: bool) {{ let b = loop {{ {body} }}; }}"
        );
        for (reader, ways) in [(Reader::Order, 2), (Reader::Data, 3)] {
            // `steps` also looks for mistakes, such as a way where nobody sets `_1`.
            let steps = steps(&code, reader);
            assert!(steps.contains("b = copy _1\n"), "{steps}");
            let sets = steps.matches(" _1 = ").count();
            assert_eq!(sets, ways, "{body}\n{steps}");
        }
    }
}

/// Nobody gets to the second block. A rule can still ask about the code in it.
#[test]
fn code_after_a_return_has_steps_but_nobody_gets_there() {
    check(
        r#"fn f() {
    return run();
    other();
}"#,
        r#"
b0:  _0 = call run()
     end return _0
b1:  _1 = call other()
     end
"#,
    );
}

/// Nobody knows if `quote!` runs what is in it. This is real code from a macro.
#[test]
fn a_name_from_a_macro_that_may_not_run_has_a_value() {
    let steps = steps(
        "fn f(a: u8) { quote!(let #b = #a; let #b = match #b { Ok(c) => c };); quote!(#b); }",
        Reader::Order,
    );
    assert!(
        steps.starts_with("b0:  a = input 0\n     b = const ()\n"),
        "{steps}"
    );
}

#[test]
fn a_continue_can_leave_a_loop_inside() {
    check(
        r#"fn f(all: Vec<Vec<u8>>) {
    'out: for some in all {
        for one in some {
            if one == 1 { continue 'out; }
        }
    }
}"#,
        r#"
b0:  all = input 0
     _1 = copy all
     goto b1
b1:  _2 = call next(_1)
     branch _2 is ok: b2, else b10
b2:
     some = copy _2.some
     _4 = copy some
     goto b3
b3:  _5 = call next(_4)
     branch _5 is ok: b4, else b9
b4:
     one = copy _5.some
     _7 = copy one
     _8 = const 1
     _9 = op _7 == _8
     branch _9 is true: b5, else b6
b5:  mark one == 1 is true
     goto b1
b6:  mark one == 1 is false
     goto b8
b7:
     goto b8
b8:
     goto b3
b9:
     goto b1
b10:
     mark last value 'out: for some in all { for on..
     end
"#,
    );
}

#[test]
fn simple_code_is_one_step_after_another() {
    check(
        r#"fn f(a: u8) {
    let b;
    b = a;
    unsafe { run(b) };
    yield b;
}"#,
        r#"
b0:  a = input 0
     b = const ()
     _2 = copy a
     b = copy _2
     _3 = copy b
     _4 = call run(_3)
     _5 = copy b
     _6 = call yield(_5)
     mark last value { let b; b = a; unsafe { run(b..
     end
"#,
    );
}

// Macros of a library file

/// The steps of a function that uses a `check!` with this meaning.
fn steps_with(call: &'static str, meaning: &'static str, code: &str, reader: Reader) -> String {
    let file = Library::rust("billing").macro_means(call, meaning);
    for meaning in file.macros() {
        assert_eq!(meaning.code(zeroday_rust::language()).err(), None);
    }
    let libraries = Libraries::new(zeroday_libraries::rust());
    let libraries = libraries.with_yours(vec![file]).unwrap();
    let project = project_with(code, Arc::new(libraries));
    let mut found = Vec::new();
    check_all("", &project, &mut found);
    assert_eq!(found, [""; 0], "{code}");
    steps_in(&project, reader)
}

#[test]
fn a_macro_runs_the_code_that_it_means() {
    let all = [
        // The message is only read if the check says no.
        (
            "billing::check!($ok, $message..)",
            "if !$ok { return Err($message); }",
            "billing::check!(a && g(), \"no {b}\", b + 1); last();",
            r#"
b0:  a = input 0
     b = input 1
     _2 = copy a
     branch _2 is true: b1, else b2
b1:  mark a is true
     _3 = call g()
     branch _3 is true: b3, else b4
b2:  mark a is false
     goto b5
b3:  mark g() is true
     mark a && g() is true
     _11 = call last()
     mark last value { billing::check!(a && g(), "n..
     end
b4:  mark g() is false
     goto b5
b5:  mark a && g() is false
     goto b6
b6:  _4 = const "no {b}"
     _5 = ref b
     _6 = copy b
     _7 = const 1
     _8 = op _6 + _7
     _9 = unknown [_4, _5, _8]
     _10 = make {error: _9}
     end error _10
"#,
        ),
        (
            "billing::check!($ok)",
            "if $ok { } else { return Ok(()); }",
            "billing::check!(a); last();",
            r#"
b0:  a = input 0
     b = input 1
     _2 = copy a
     branch _2 is true: b1, else b2
b1:  mark a is true
     _5 = call last()
     mark last value { billing::check!(a); last(); ..
     end
b2:  mark a is false
     goto b3
b3:  _3 = const ()
     _4 = make {ok: _3}
     end return _4
"#,
        ),
        // Nobody knows if the first pattern fits.
        (
            "billing::wait!($x)",
            "match $x { Poll::Ready(value) => value, Poll::Pending => return Poll::Pending }",
            "let c = billing::wait!(b);",
            r#"
b0:  a = input 0
     b = input 1
     _2 = ref b
     branch b1 or b2
b1:  _3 = copy _2.inside
     c = copy _3
     mark last value { let c = billing::wait!(b); }
     end
b2:
     end return
"#,
        ),
        (
            "billing::get!($x)",
            "match $x { Err(error) => return Err(error), Ok(value) => Some(value) }",
            "let c = billing::get!(b);",
            r#"
b0:  a = input 0
     b = input 1
     _2 = ref b
     branch _2 is ok: b2, else b1
b1:  _3 = copy _2.error
     _4 = make {error: _3}
     end error _4
b2:  _5 = copy _2.ok
     _6 = make {some: _5}
     c = copy _6
     mark last value { let c = billing::get!(b); }
     end
"#,
        ),
        (
            "billing::get!($x, $other)",
            "{ match $x { None => $other, Some(_) => $x } }",
            "let c = billing::get!(a, b);",
            r#"
b0:  a = input 0
     b = input 1
     _2 = ref a
     branch _2 is ok: b2, else b1
b1:  _3 = ref b
     _4 = copy _3
     goto b3
b2:  _4 = copy _2
     goto b3
b3:
     c = copy _4
     mark last value { let c = billing::get!(a, b);..
     end
"#,
        ),
        // Both are read once, and the answer is the one of the macro.
        (
            "billing::same!($left, $right)",
            "if $left != $right { return $left; } else { $right }",
            "let c = billing::same!(a, b);",
            r#"
b0:  a = input 0
     b = input 1
     _2 = ref a
     _3 = ref b
     _4 = op _2 != _3
     branch _4 is true: b1, else b2
b1:  mark billing::same!(a, b) is true
     end return _2
b2:  mark billing::same!(a, b) is false
     c = copy _3
     mark last value { let c = billing::same!(a, b)..
     end
"#,
        ),
        (
            "billing::check!($ok, $_, $message..)",
            "if cfg!(debug_assertions) { if !$ok { panic!($message) } }",
            "billing::check!(a, b, \"no\"); last();",
            r#"
b0:  a = input 0
     b = input 1
     _2 = ref b
     branch b5 or b1
b1:  _3 = copy a
     branch _3 is true: b2, else b3
b2:  mark a is true
     goto b5
b3:  mark a is false
     goto b4
b4:  _4 = const "no"
     end crash
b5:
     _5 = call last()
     mark last value { billing::check!(a, b, "no");..
     end
"#,
        ),
        // The one without a name runs first. The others run once each, as the code has them.
        (
            "billing::pick!($x, $y, $_)",
            "{ $y; $x; $y }",
            "let c = billing::pick!(g(), h(), i());",
            r#"
b0:  a = input 0
     b = input 1
     _2 = call i()
     _3 = call h()
     _4 = call g()
     c = copy _3
     mark last value { let c = billing::pick!(g(), ..
     end
"#,
        ),
        // Only the first pattern that fits counts.
        (
            "billing::pick!($x)",
            "match $x { Some(y) => y, None => return None, _ => panic!() }",
            "let c = billing::pick!(b);",
            r#"
b0:  a = input 0
     b = input 1
     _2 = ref b
     branch _2 is ok: b1, else b2
b1:  _3 = copy _2.some
     c = copy _3
     mark last value { let c = billing::pick!(b); }
     end
b2:  branch _2 is ok: b4, else b3
b3:  _4 = const billing::pick!(b)
     end return _4
b4:
     end crash
"#,
        ),
        // The second `y` is only for its own branch.
        (
            "billing::pick!($x, $other)",
            "match $x { Some(y) => { match $other { Some(y) => y, _ => None }; y }, _ => None }",
            "let c = billing::pick!(a, b);",
            r#"
b0:  a = input 0
     b = input 1
     _2 = ref a
     branch _2 is ok: b1, else b5
b1:  _3 = copy _2.some
     _4 = ref b
     branch _4 is ok: b2, else b3
b2:  _5 = copy _4.some
     _7 = copy _5
     goto b4
b3:  _6 = const billing::pick!(a, b)
     _7 = copy _6
     goto b4
b4:  _9 = copy _3
     goto b6
b5:  _8 = const billing::pick!(a, b)
     _9 = copy _8
     goto b6
b6:
     c = copy _9
     mark last value { let c = billing::pick!(a, b)..
     end
"#,
        ),
        // With two comparisons, nobody knows which one an answer of the macro is about.
        (
            "billing::same!($a, $b)",
            "{ if $a == $b { return } if $b != $a { return } }",
            "billing::same!(a, b);",
            r#"
b0:  a = input 0
     b = input 1
     _2 = ref a
     _3 = ref b
     _4 = op _2 == _3
     branch _4 is true: b1, else b2
b1:
     end return
b2:  _5 = op _3 != _2
     branch _5 is true: b3, else b4
b3:
     end return
b4:
     mark last value { billing::same!(a, b); }
     end
"#,
        ),
        // An input can leave too.
        (
            "billing::check!($ok, $x)",
            "if $ok { $x } else { return }",
            "billing::check!(g()?, return b); last();",
            r#"
b0:  a = input 0
     b = input 1
     _2 = call g()
     branch _2 is ok: b2, else b1
b1:  _3 = copy _2.error
     _4 = call into(_3)
     _5 = make {error: _4}
     end error _5
b2:  mark g()? went well
     _6 = copy _2.ok
     branch _6 is true: b3, else b4
b3:  mark g()? is true
     _7 = copy b
     end return _7
b4:  mark g()? is false
     goto b5
b5:
     end return
b6:  _8 = const ()
     _9 = call last()
     end
"#,
        ),
        // It always leaves.
        (
            "billing::stop!($x)",
            "return $x",
            "billing::stop!(Err(b)); last();",
            r#"
b0:  a = input 0
     b = input 1
     _2 = copy b
     _3 = make {error: _2}
     end error _3
b1:  _4 = call last()
     end
"#,
        ),
    ];
    for (call, meaning, code, expected) in all {
        let code = format!("fn f(a: bool, b: u8) {{ {code} }}");
        let steps = steps_with(call, meaning, &code, Reader::Order);
        assert_eq!(steps, expected.trim(), "{meaning}\n\n{steps}");
    }
}

/// Nothing here may panic, because this is what a user writes.
#[test]
fn code_that_a_macro_cannot_mean_is_a_mistake() {
    let other = "there. The code can only have the inputs, `if`, `else`, `match`, `return`, \
                 `panic!`, `==`, `!=`, `!`, `Ok`, `Err`, `Some`, `None`, blocks and names such as \
                 `Poll::Pending`. For any error, write `Err($message)`";
    let no = |code: &str| format!("zeroday cannot use `{code}` {other}");
    let nobody = |code: &str| {
        format!("nobody gets the `{code}`. Write `return {code}` to leave the function")
    };
    let side = |code: &str| {
        format!("zeroday cannot compare something with `{code}`. It can only compare inputs")
    };
    for (code, error) in [
        ("$x.is_empty()", no("$x.is_empty()")),
        ("if $x.is_empty() { return }", no("$x.is_empty()")),
        ("if $x && $x { return }", no("$x && $x")),
        ("let y = $x; y", no("let y = $x;")),
        (
            "match $x { Ok(y) if y => y, _ => $x }",
            no("Ok(y) if y => y"),
        ),
        ("match $x { Some(Ok(y)) => y, _ => $x }", no("Ok(y)")),
        ("match $x { 1 => $x, _ => $x }", no("1")),
        ("todo!($x)", no("todo!($x)")),
        ("return Err(Error::new($x))", no("Error::new($x)")),
        ("if $x != \"bills\" { return }", side("\"bills\"")),
        ("if 3 == $x { return }", side("3")),
        ("if $x == MAX { return }", side("MAX")),
        // Somebody forgot the `return`.
        ("if !$x { Err(()) }", nobody("Err(())")),
        ("if !$x { Err(()); }", nobody("Err(())")),
        (
            "if $x { if $x { Ok(()) } else { return } }",
            nobody("Ok(())"),
        ),
        (
            "match $x { Ok(_) => Some(3), _ => return }; $x",
            nobody("Some(3)"),
        ),
        ("Ok($x, $x)", no("Ok($x, $x)")),
        ("return $x..", no("$x..")),
        ("match $x {}", no("match $x {}")),
        ("y", "nobody says what `y` is".to_owned()),
        (
            "{ match $x { Some(y) => y, _ => $x }; y }",
            "nobody says what `y` is".to_owned(),
        ),
        (
            "if $ok { return }",
            "the macro has no input called `$ok`".to_owned(),
        ),
        (
            "return",
            "nothing uses `$x`. Write `$_` if that is right".to_owned(),
        ),
        (
            "if $x { return $rest }",
            "the macro has no input called `$rest`".to_owned(),
        ),
        ("if $x {", "this is no complete Rust code".to_owned()),
        ("$x } fn g() {", "this is no complete Rust code".to_owned()),
    ] {
        let file = Library::rust("billing").macro_means("billing::check!($x)", code);
        let found = file.wrong_code(zeroday_rust::language());
        let expected = format!(
            "in the library file billing, `billing::check!($x)` cannot mean `{code}`, because {error}"
        );
        assert_eq!(found, Some(expected));
    }
    let call = "billing::check!($x, $rest..)";
    let file = Library::rust("billing").macro_means(call, "if $rest { return $x }");
    let found = file.wrong_code(zeroday_rust::language()).unwrap();
    let error = "`$rest..` can be several, and an `if` asks only one";
    assert!(found.ends_with(error), "{found}");
}

/// A scan only looks at those of the user, so a typo in ours would make a plain call of the macro.
#[test]
fn our_library_files_say_what_a_macro_means_once_and_in_code_that_we_can_read() {
    let files = zeroday_libraries::rust();
    let wrong = files
        .iter()
        .filter_map(|file| file.wrong_code(zeroday_rust::language()));
    assert_eq!(wrong.collect::<Vec<_>>(), [""; 0]);
    let lines = files.iter().flat_map(|file| file.lines());
    let names = lines.filter_map(|line| {
        let macro_line = line.strip_prefix("macro ")?;
        Some(macro_line.split_once('!')?.0.to_owned())
    });
    let mut names: Vec<String> = names.collect();
    let count = names.len();
    names.sort();
    names.dedup();
    assert!(count > 8, "{names:?}");
    assert_eq!(names.len(), count);
}

/// Code after a `#[cfg(..)]` is not in every build, and only `if cfg!(..)` can say that.
#[test]
fn a_macro_cannot_mean_code_with_an_attribute() {
    for code in [
        "{ #[cfg(unix)] if $x { return } }",
        "{ if $x { #[cfg(unix)] return; } }",
        "{ #[cfg(unix)] { if $x { return } } }",
        "match $x { #[cfg(unix)] Some(y) => y, _ => return }",
    ] {
        let file = Library::rust("billing").macro_means("billing::check!($x)", code);
        let found = file.wrong_code(zeroday_rust::language());
        assert!(found.is_some(), "{code}");
    }
}

/// Somebody can have such a file by mistake, or from somebody else.
#[test]
fn strange_code_for_a_macro_is_only_a_mistake() {
    let deep = |open: &str, close: &str| {
        let count = 10_000;
        format!("{}$x{}", open.repeat(count), close.repeat(count))
    };
    for code in [
        "$".to_owned(),
        "$$x".to_owned(),
        "é".to_owned(),
        "if $x { é } else { \"😀".to_owned(),
        "$x\0".to_owned(),
        "/* $x".to_owned(),
        "return $x }} fn g() {{".to_owned(),
        "}".repeat(10_000),
        deep("{", "}"),
        deep("Ok(", ")"),
        deep("if !", " { return }"),
        deep("return ", ""),
        deep("match $x { _ => ", " }"),
    ] {
        let short: String = code.chars().take(40).collect();
        let code: &'static str = code.leak();
        let file = Library::rust("billing").macro_means("billing::check!($x)", code);
        let found = file.wrong_code(zeroday_rust::language());
        assert!(found.is_some(), "{short}");
    }
}
