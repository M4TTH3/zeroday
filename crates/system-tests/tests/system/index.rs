//! Scans with an index of the code.

use serde_json::json;

use crate::support::SystemTest;

fn shop() -> SystemTest {
    SystemTest::fixture("index").rules("sql-injection")
}

#[test]
fn an_index_replaces_guesses() {
    let test = shop();
    let index = test.repo().join("index.scip");
    let scan = test.scan_with(&["--no-triage", "--index", index.to_str().unwrap()]);
    scan.assert_expected();
    let used = &scan.manifest()["index"];
    assert_eq!(used["files"], 1);
    assert!(used["methods"].as_u64().unwrap() > 5, "{used}");

    // Without it, three more routes are possible.
    let scan = test.scan_with(&["--no-triage"]);
    assert_eq!(scan.issues().len(), 6);
    assert_eq!(scan.manifest()["index"], json!(null));
}

#[test]
fn an_old_index_is_not_used() {
    let test = shop();
    let index = test.repo().join("index.scip");
    let code = std::fs::read_to_string(test.repo().join("src/lib.rs")).unwrap();
    test.write("src/lib.rs", &format!("// new\n{code}"));
    let scan = test.scan_with(&["--no-triage", "--index", index.to_str().unwrap()]);
    assert_eq!(scan.issues().len(), 6);
    let problem = "src/lib.rs is not the same as in the index, so the index was not used for it";
    assert_eq!(scan.problems(), [problem]);
}

#[test]
fn a_file_that_is_no_index_is_an_error() {
    let test = shop();
    for (name, why) in [
        ("src/lib.rs", "not a SCIP file"),
        ("nothing", "No such file"),
    ] {
        let file = test.repo().join(name);
        let scan = test.scan_with(&["--index", file.to_str().unwrap()]);
        assert_eq!(scan.exit_code, 2);
        assert!(scan.stderr.contains(why), "{}", scan.stderr);
    }
}
