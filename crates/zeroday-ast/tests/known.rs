//! Methods that another program explains.

use zeroday_ast::{Guess, Kind, KnownMethods, NameAt, Place, Project};

const CODE: &str = "
    struct A; impl A { fn go(&self) {} }
    struct B; impl B { fn go(&self) {} }
    trait T { fn run(&self); }
    impl T for A { fn run(&self) {} }
    impl T for B { fn run(&self) {} }
    fn f() { x().go(); x().run(); }
    trait Few: T {} impl Few for A {} fn g<S: Few>(s: S) { s.run(); }
    trait Lone: T {} impl Lone for u8 {} fn h<S: Lone>(l: S) { l.run(); }
";

/// The lines of the functions that a call in `f` is for sure, and those it may be. `known`
/// has the place of a method and where it is defined.
fn targets(call: &str, known: &[(&str, &[&str])]) -> (Vec<usize>, Vec<usize>) {
    targets_in(CODE, call, known)
}

/// `known` has the place of a method and where it is defined.
fn project(code: &str, known: &[(&str, &[&str])]) -> Project {
    let at = |text: &str| {
        let (before, name) = text.split_once('|').unwrap();
        let start = code.find(&format!("{before}{name}")).unwrap();
        NameAt {
            file: 0,
            byte: (start + before.len()) as u32,
        }
    };
    let mut methods = KnownMethods::default();
    for (used, defined) in known {
        let defined: Vec<NameAt> = defined.iter().map(|text| at(text)).collect();
        methods.add(at(used), &defined);
    }
    for byte in 0..code.len() as u32 {
        methods.saw(NameAt { file: 0, byte });
    }
    let files = vec![("a.rs".to_owned(), zeroday_rust::read(code.to_owned()))];
    Project::with_known(files, Vec::new(), methods, zeroday_libraries::known())
}

fn targets_in(code: &str, call: &str, known: &[(&str, &[&str])]) -> (Vec<usize>, Vec<usize>) {
    let project = project(code, known);
    let (file, found) = project.files().next().unwrap();
    let tree = &found.tree;
    let is_it = |&node: &_| {
        let is_call = matches!(tree.kind(node), Kind::MethodCall { .. });
        is_call && tree.text(tree.node(node).span) == call
    };
    let node = tree.nodes().find(is_it).unwrap();
    let place = Place { file, node };
    let line = |place: &Place| tree.line(tree.node(place.node).span.start);
    let sure = project.calls().named_targets(&project, place);
    let mut around = tree.around(node);
    let is_function = |id: &_| matches!(tree.kind(*id), Kind::Function { .. });
    let function = Place {
        file,
        node: around.find(is_function).unwrap(),
    };
    let all = project.calls().targets_of(function, |_| Guess::Any);
    let maybe = all.filter(|found| found.node == node);
    let mut maybe: Vec<usize> = maybe
        .flat_map(|found| found.functions)
        .map(|p| line(&p))
        .collect();
    maybe.sort_unstable();
    (sure.iter().map(line).collect(), maybe)
}

/// How many methods without code `x().run()` can mean.
fn declared(known: &[(&str, &[&str])]) -> usize {
    let project = project(CODE, known);
    let (file, found) = project.files().next().unwrap();
    let tree = &found.tree;
    let is_it = |&node: &_| tree.text(tree.node(node).span) == "x().run()";
    let node = tree.nodes().find(is_it).unwrap();
    let (found, _) = project.calls().declarations(&project, Place { file, node });
    found.len()
}

#[test]
fn one_answer_replaces_the_guess() {
    let go = "x().go()";
    assert_eq!(targets(go, &[]), (vec![], vec![2, 3]));
    let of_b: &[(&str, &[&str])] = &[("x().|go", &["impl B { fn |go"])];
    assert_eq!(targets(go, of_b), (vec![3], vec![3]));
    // It is a method of a library.
    assert_eq!(targets(go, &[("x().|go", &[])]), (vec![], vec![]));
    // It is `A::run`, so nobody has to guess that it is the one of the trait.
    assert_eq!(declared(&[]), 1);
    assert_eq!(declared(&[("x().|run", &["impl T for A { fn |run"])]), 0);
    // There is no function at that place, so we know nothing.
    let odd: &[(&str, &[&str])] = &[("x().|go", &["struct |A"])];
    assert_eq!(targets(go, odd), (vec![], vec![2, 3]));
}

#[test]
fn a_trait_stands_for_all_of_its_types() {
    let of_trait: &[(&str, &[&str])] = &[("x().|run", &["trait T { fn |run"])];
    assert_eq!(targets("x().run()", of_trait), (vec![], vec![5, 6]));
    // The other program does not say that `B` is no `Few`.
    let of_trait: &[(&str, &[&str])] = &[("s.|run", &["trait T { fn |run"])];
    assert_eq!(targets("s.run()", of_trait), (vec![], vec![5]));
    // Neither is a `Lone`, so it knows more than we do.
    let of_trait: &[(&str, &[&str])] = &[("l.|run", &["trait T { fn |run"])];
    assert_eq!(targets("l.run()", of_trait), (vec![], vec![5, 6]));
    // Here, only the other program knows that it is a method of `T`.
    let code = format!("{CODE} other::make!(T);");
    let found = targets_in(&code, "l.run()", of_trait);
    assert_eq!(found, (vec![], vec![5, 6]));
}

/// Whether the call in `last` can only be `A::go`. The index says so, but it has not seen the
/// lines with a `#[cfg(windows)]`.
fn is_sure(code: &str, last: &str) -> bool {
    let types = "struct A; impl A { fn go(&self) {} }\nstruct B; impl B { fn go(&self) {} }";
    let code = format!("{types}\n{code}\nfn last(b: B) {{ {last} }}");
    let mut methods = KnownMethods::default();
    let mut start = 0;
    for line in code.lines() {
        if !line.contains("windows") {
            for byte in start..start + line.len() {
                let byte = byte as u32;
                methods.saw(NameAt { file: 0, byte });
            }
        }
        start += line.len() + 1;
    }
    let at = |byte: usize| NameAt {
        file: 0,
        byte: byte as u32,
    };
    let used = code.rfind(".go()").unwrap() + 1;
    methods.add(at(used), &[at(code.find("go").unwrap())]);
    let project = Project::with_known(
        vec![("a.rs".to_owned(), zeroday_rust::read(code.clone()))],
        Vec::new(),
        methods,
        zeroday_libraries::known(),
    );
    let (file, found) = project.files().next().unwrap();
    let is_it = |&node: &_| found.tree.node(node).span.end as usize == used + 4;
    let is_call = |node: &_| matches!(found.tree.kind(*node), Kind::MethodCall { .. });
    let mut calls = found.tree.nodes().filter(is_it).filter(is_call);
    let node = calls.next().unwrap();
    !project
        .calls()
        .named_targets(&project, Place { file, node })
        .is_empty()
}

#[test]
fn another_type_in_code_that_was_not_seen_counts() {
    let open = "#[cfg(unix)] fn open() -> A { A }";
    let sure = [
        (open, "open().go();"),
        ("#[cfg(windows)] fn other() -> B { B }", "make().go();"),
        ("#[cfg(windows)] fn open() -> B { B }", "make().go();"),
        ("#[cfg(windows)] struct C { b: B }", "make().go();"),
        ("#[cfg(windows)] use x::B as C;", "make().go();"),
        // The types of a function and of a `match` are the same on every computer.
        (
            "fn open() -> A { \n #[cfg(windows)] { return B.into(); } \n A }",
            "make().go();",
        ),
        (
            "fn open() { \n #[cfg(windows)] { let b = B; } \n }",
            "make().go();",
        ),
    ];
    for (code, last) in sure {
        assert!(is_sure(code, last), "{code}");
    }

    let unsure = [
        "#[cfg(unix)] fn open() -> A { A }\n#[cfg(windows)] fn open() -> B { B }",
        "struct S; #[cfg(unix)] impl S { fn open() -> A { A } }
         #[cfg(windows)] impl S { fn open() -> B { B } }",
        "#[cfg(unix)] type Db = A;\n#[cfg(windows)] type Db = B;",
        "mod m { pub use super::B; } #[cfg(unix)] use self::A as Db;
         #[cfg(windows)] use self::m::B as Db;",
        "struct S { #[cfg(unix)] db: A,\n#[cfg(windows)] db: B, }",
        "#[cfg(unix)] struct S { db: A }\n#[cfg(windows)] struct S { db: B }",
        "fn f() { let db = A; \n #[cfg(windows)] let db = B; \n db.x(); }",
        "fn other() -> B { B } fn f() { let db = A; \n #[cfg(windows)] let db = other(); \n }",
        "fn f() { let db = {\n #[cfg(windows)] { B } \n #[cfg(unix)] { A } }; }",
        "fn f(#[cfg(unix)] db: A, \n #[cfg(windows)] db: B) {}",
        "cfg_if! { if #[cfg(unix)] { type Db = A; } else {\n type Db = B; /* windows */ \n} }",
    ];
    for code in unsure {
        assert!(!is_sure(code, "make().go();"), "{code}");
    }
}

/// The index can be about the code as it is for tests, where another type has the name.
#[test]
fn a_type_that_only_tests_use_is_no_answer() {
    let files = [
        (
            "src/lib.rs",
            "#[cfg(test)] mod fake; mod real; fn f() { x().go(); }",
        ),
        (
            "src/fake.rs",
            "pub struct A; impl A { pub fn go(&self) {} }",
        ),
        (
            "src/real.rs",
            "pub struct A; impl A { pub fn go(&self) {} }",
        ),
    ];
    let at = |file: usize| {
        let name = if file == 0 { ".go" } else { " go" };
        let byte = files[file].1.find(name).unwrap() + 1;
        NameAt {
            file,
            byte: byte as u32,
        }
    };
    let is_known = |defined_in: usize| {
        let mut methods = KnownMethods::default();
        for (file, (_, code)) in files.iter().enumerate() {
            for byte in 0..code.len() as u32 {
                methods.saw(NameAt { file, byte });
            }
        }
        methods.add(at(0), &[at(defined_in)]);
        let read = files.map(|(path, code)| (path.to_owned(), zeroday_rust::read(code.to_owned())));
        let project =
            Project::with_known(read.into(), Vec::new(), methods, zeroday_libraries::known());
        let (file, found) = project.files().next().unwrap();
        let is_call = |node: &_| matches!(found.tree.kind(*node), Kind::MethodCall { .. });
        let node = found.tree.nodes().find(is_call).unwrap();
        project.known_method(Place { file, node }).is_some()
    };
    assert!(is_known(2));
    assert!(!is_known(1));
}

/// The condition is in another file, at the `mod`.
#[test]
fn a_file_for_another_system_has_the_same_method() {
    let files = [
        (
            "src/lib.rs",
            "#[cfg(unix)] #[path = \"unix.rs\"] mod sys;
             #[cfg(windows)] #[path = \"windows.rs\"] mod sys;
             fn f() { x().go(); }",
        ),
        (
            "src/unix.rs",
            "pub struct A; impl A { pub fn go(&self) {} }",
        ),
        (
            "src/windows.rs",
            "pub struct A; impl A { pub fn go(&self) {} }",
        ),
    ];
    let at = |file: usize, name: &str| NameAt {
        file,
        byte: (files[file].1.find(name).unwrap() + 1) as u32,
    };
    let mut methods = KnownMethods::default();
    for (file, (_, code)) in files.iter().enumerate().take(2) {
        for byte in 0..code.len() as u32 {
            methods.saw(NameAt { file, byte });
        }
    }
    methods.add(at(0, ".go"), &[at(1, " go")]);
    let read = files.map(|(path, code)| (path.to_owned(), zeroday_rust::read(code.to_owned())));
    let project = Project::with_known(read.into(), Vec::new(), methods, zeroday_libraries::known());
    let (file, found) = project.files().next().unwrap();
    let is_function = |node: &_| matches!(found.tree.kind(*node), Kind::Function { .. });
    let node = found.tree.nodes().find(is_function).unwrap();
    let all = project
        .calls()
        .targets_of(Place { file, node }, |_| Guess::Any);
    let all = all.flat_map(|found| found.functions);
    let mut all: Vec<&str> = all.map(|at| &*project.file(at.file).path).collect();
    all.sort_unstable();
    assert_eq!(all, ["src/unix.rs", "src/windows.rs"]);
}
