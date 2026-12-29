//! Methods that another program explains.

use zeroday_ast::{Kind, KnownMethods, NameAt, Place, Project};

const CODE: &str = "
    struct A; impl A { fn go(&self) {} }
    struct B; impl B { fn go(&self) {} }
    trait T { fn run(&self); }
    impl T for A { fn run(&self) {} }
    impl T for B { fn run(&self) {} }
    fn f() { x().go(); x().run(); }
";

/// The lines of the functions that a call in `f` is for sure, and those it may be. `known`
/// has the place of a method and where it is defined.
fn targets(call: &str, known: &[(&str, &[&str])]) -> (Vec<usize>, Vec<usize>) {
    let at = |text: &str| {
        let (before, name) = text.split_once('|').unwrap();
        let start = CODE.find(&format!("{before}{name}")).unwrap();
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
    let files = vec![("a.rs".to_owned(), zeroday_rust::read(CODE.to_owned()))];
    let project = Project::with_known(files, Vec::new(), methods);
    let (file, found) = project.files().next().unwrap();
    let tree = &found.tree;
    let is_it = |&node: &_| {
        let is_call = matches!(tree.kind(node), Kind::MethodCall { .. });
        is_call && tree.text(tree.node(node).span) == call
    };
    let node = tree.nodes().find(is_it).unwrap();
    let place = Place { file, node };
    let line = |place: &Place| tree.line(tree.node(place.node).span.start);
    let sure = project.calls().definitions(&project, place);
    let mut around = tree.around(node);
    let is_function = |id: &_| matches!(tree.kind(*id), Kind::Function { .. });
    let function = Place {
        file,
        node: around.find(is_function).unwrap(),
    };
    let all = project.calls().targets_of(function, |_| true);
    let maybe = all.filter(|found| found.node == node);
    let mut maybe: Vec<usize> = maybe
        .flat_map(|found| found.functions)
        .map(|p| line(&p))
        .collect();
    maybe.sort_unstable();
    (sure.iter().map(line).collect(), maybe)
}

#[test]
fn one_answer_replaces_the_guess() {
    let go = "x().go()";
    assert_eq!(targets(go, &[]), (vec![], vec![2, 3]));
    let of_b: &[(&str, &[&str])] = &[("x().|go", &["impl B { fn |go"])];
    assert_eq!(targets(go, of_b), (vec![3], vec![3]));
    // It is a method of a library.
    assert_eq!(targets(go, &[("x().|go", &[])]), (vec![], vec![]));
    // There is no function at that place, so we know nothing.
    let odd: &[(&str, &[&str])] = &[("x().|go", &["struct |A"])];
    assert_eq!(targets(go, odd), (vec![], vec![2, 3]));
}

#[test]
fn a_trait_stands_for_all_of_its_types() {
    let of_trait: &[(&str, &[&str])] = &[("x().|run", &["trait T { fn |run"])];
    assert_eq!(targets("x().run()", of_trait), (vec![], vec![5, 6]));
}
