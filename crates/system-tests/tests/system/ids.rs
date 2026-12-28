//! An issue keeps its ID until the code it is about changes.

use crate::ONE_UNWRAP;
use crate::support::SystemTest;

fn ids(code: &str) -> Vec<String> {
    SystemTest::new().file("src/lib.rs", code).scan().ids()
}

#[test]
fn id_survives_unrelated_changes() {
    let before = "impl<T> Store<T> {\n    fn get(&self) -> u8 { self.find(a, b).unwrap() }\n}\n";
    for after in [
        "// New.\n\nimpl<T> Store<T> {\n    fn get(&self) -> u8 { self.find(a, b).unwrap() }\n}\n",
        "impl<T> Store<T> {\n    fn get(&self) -> u8 {\n        self\n            .find(\n                a,\n                b,\n            )\n            .unwrap()\n    }\n}\n",
        "impl<T, U> Store<T, U>\nwhere\n    T: Copy,\n{\n    fn get(&self) -> u8 { self.find(a, /* why */ b).unwrap() }\n}\n",
    ] {
        assert_eq!(ids(before), ids(after), "{after}");
    }
}

#[test]
fn id_survives_changes_inside_a_body() {
    let before = ids("fn f() { list.map(|x| { one(x) }).unwrap(); }");
    let after = ids("fn f() { list.map(|x| { two(x) }).unwrap(); }");
    assert_eq!(before, after);
}

#[test]
fn different_code_has_a_different_id() {
    let one = ids(ONE_UNWRAP);
    assert_ne!(one, ids(&ONE_UNWRAP.replace("first", "second")));
    assert_ne!(one, ids(&ONE_UNWRAP.replace("x.unwrap", "y.unwrap")));

    let test = SystemTest::new()
        .file("src/a.rs", ONE_UNWRAP)
        .file("src/b.rs", ONE_UNWRAP);
    let ids = test.scan().ids();
    assert_ne!(ids[0], ids[1]);
}

#[test]
fn same_code_twice_gives_two_issues() {
    let one = ids("fn f() { x.unwrap(); }");
    let two = ids("fn f() { x.unwrap(); x.unwrap(); }");
    assert_eq!(two.len(), 2);
    assert_eq!(one[0], two[0], "the first one keeps its ID");
}

#[test]
fn trait_name_is_part_of_the_function() {
    let test = SystemTest::new().file(
        "src/lib.rs",
        "mod a {\n    impl Show for Cache<u8> {\n        fn show(&self) { x.unwrap(); }\n    }\n}\n",
    );
    let issue = &test.scan().issues()[0];
    assert_eq!(issue["function"], "a::<Cache as Show>::show");
}
