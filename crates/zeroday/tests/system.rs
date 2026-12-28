//! System tests. Each one runs the real program on a small repo.

mod support;

use std::fs;
use std::os::unix::fs::symlink;

use support::SystemTest;

const ONE_UNWRAP: &str = "fn first(x: Option<u8>) -> u8 {\n    x.unwrap()\n}\n";

#[test]
fn finds_unwrap() {
    SystemTest::fixture("unwrap").scan().assert_expected();
}

#[test]
fn output_format() {
    let test = SystemTest::fixture("output_format");
    let scan = test.scan();
    assert_eq!(scan.exit_code, 0, "{}", scan.stderr);
    scan.assert_snapshot("output_format");
}

// Which files are scanned.

#[test]
fn tracked_file_cannot_hide() {
    let test = SystemTest::new()
        .file(".gitignore", "hidden.rs\n")
        .file("src/hidden.rs", ONE_UNWRAP);
    test.git(&["add", "--force", "src/hidden.rs"]);

    assert_eq!(test.scan().issues().len(), 1);
}

#[test]
fn new_file_is_scanned_before_git_add() {
    let test = SystemTest::new().file("src/new.rs", ONE_UNWRAP);
    assert_eq!(test.scan().issues().len(), 1);
}

#[test]
fn ignored_file_is_skipped() {
    let test = SystemTest::new()
        .file(".gitignore", "generated.rs\n")
        .file("src/generated.rs", ONE_UNWRAP)
        .file("src/lib.rs", "");
    let scan = test.scan();
    assert_eq!(scan.issues().len(), 0);
    assert_eq!(scan.manifest()["files_scanned"], 1);
}

#[test]
fn deleted_file_is_not_a_problem() {
    let test = SystemTest::new()
        .file("src/old.rs", ONE_UNWRAP)
        .file("src/lib.rs", "");
    test.git(&["add", "."]);
    fs::remove_file(test.repo().join("src/old.rs")).unwrap();

    let scan = test.scan();
    assert_eq!(scan.exit_code, 0, "{}", scan.stderr);
    assert_eq!(scan.manifest()["problems"].as_array().unwrap().len(), 0);
}

#[test]
fn folder_without_git_is_scanned() {
    let test = SystemTest::new()
        .file("src/lib.rs", ONE_UNWRAP)
        .file("target/CACHEDIR.TAG", "")
        .file("target/debug/built.rs", ONE_UNWRAP);
    fs::remove_dir_all(test.repo().join(".git")).unwrap();

    let scan = test.scan();
    assert_eq!(scan.manifest()["files_scanned"], 1, "{}", scan.stderr);
}

#[test]
fn symlink_is_listed_and_not_followed() {
    let test = SystemTest::new().file("src/lib.rs", "");
    let outside = test.out().with_file_name("outside.rs");
    fs::write(&outside, ONE_UNWRAP).unwrap();
    symlink(&outside, test.repo().join("src/link.rs")).unwrap();

    let scan = test.scan();
    assert_eq!(scan.issues().len(), 0);
    assert_eq!(scan.manifest()["problems"][0]["path"], "src/link.rs");
}

#[test]
fn folder_with_no_rust_is_an_error() {
    let test = SystemTest::new().file("README.md", "hello");
    let scan = test.scan();
    assert_eq!(scan.exit_code, 2);
    assert!(scan.stderr.contains("no Rust files"), "{}", scan.stderr);
}

#[test]
fn broken_file_is_listed() {
    let test = SystemTest::new().file(
        "src/lib.rs",
        "fn fine(x: Option<u8>) { x.unwrap(); }\n\nfn broken( {\n",
    );
    let scan = test.scan();
    let problem = &scan.manifest()["problems"][0];
    assert_eq!(problem["path"], "src/lib.rs");
    assert!(problem["what"].as_str().unwrap().contains("line"));
    assert_eq!(scan.issues().len(), 1, "the readable part is still checked");
    assert!(scan.stdout.contains("not fully checked"), "{}", scan.stdout);
}

// Finding IDs.

#[test]
fn same_code_twice_gives_two_files() {
    let test = SystemTest::new().file(
        "src/lib.rs",
        "fn both(x: Option<u8>) -> u8 {\n    x.unwrap() +\n    x.unwrap()\n}\n",
    );
    assert_eq!(test.scan().issues().len(), 2);
}

#[test]
fn id_survives_moved_and_reformatted_code() {
    let test = SystemTest::new().file("src/lib.rs", ONE_UNWRAP);
    let before: Vec<_> = test.scan().issues().into_keys().collect();

    test.write(
        "src/lib.rs",
        "// A new comment.\n\nfn first(x: Option<u8>) -> u8 {\n    x\n        .unwrap()\n}\n",
    );
    let after: Vec<_> = test.scan().issues().into_keys().collect();
    assert_eq!(before, after);
}

// Pass or fail.

#[test]
fn findings_alone_do_not_fail() {
    let test = SystemTest::new().file("src/lib.rs", ONE_UNWRAP);
    let scan = test.scan();
    assert_eq!(scan.exit_code, 0, "{}", scan.stderr);
    assert!(scan.stdout.contains("1 open"), "{}", scan.stdout);
}

#[test]
fn fail_on_open() {
    let bad = SystemTest::new().file("src/lib.rs", ONE_UNWRAP);
    assert_eq!(bad.scan_with(&["--fail-on", "open"]).exit_code, 1);
    assert_eq!(bad.scan_with(&["--fail-on", "needs_review"]).exit_code, 1);

    let good = SystemTest::new().file("src/lib.rs", "fn fine() {}\n");
    assert_eq!(good.scan_with(&["--fail-on", "open"]).exit_code, 0);
    assert_eq!(good.scan_with(&["--fail-on", "needs_review"]).exit_code, 0);
}

// The output folder.

#[test]
fn old_results_are_replaced() {
    let test = SystemTest::new().file("src/lib.rs", ONE_UNWRAP);
    test.scan();
    fs::write(test.out().join("issues/my notes.txt"), "keep me").unwrap();

    test.write("src/lib.rs", "fn fine() {}\n");
    let scan = test.scan();
    assert_eq!(scan.manifest()["issues"].as_array().unwrap().len(), 0);
    assert_eq!(
        scan.issue_files(),
        ["my notes.txt"],
        "only our own files go"
    );
}

#[test]
fn failed_scan_leaves_no_old_manifest() {
    let test = SystemTest::new().file("src/lib.rs", ONE_UNWRAP);
    test.scan();
    fs::remove_file(test.repo().join("src/lib.rs")).unwrap();

    assert_eq!(test.scan().exit_code, 2);
    assert!(!test.out().join("manifest.json").exists());
}

#[test]
fn foreign_manifest_is_kept() {
    let test = SystemTest::new().file("src/lib.rs", ONE_UNWRAP);
    fs::create_dir(test.out()).unwrap();
    let manifest = test.out().join("manifest.json");
    fs::write(&manifest, r#"{ "name": "my web app" }"#).unwrap();

    let scan = test.scan();
    assert_eq!(scan.exit_code, 2);
    assert!(fs::read_to_string(manifest).unwrap().contains("my web app"));
}

#[test]
fn linked_issues_folder_is_refused() {
    let test = SystemTest::new().file("src/lib.rs", ONE_UNWRAP);
    let elsewhere = test.out().with_file_name("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    fs::create_dir(test.out()).unwrap();
    symlink(&elsewhere, test.out().join("issues")).unwrap();

    assert_eq!(test.scan().exit_code, 2);
    assert_eq!(fs::read_dir(elsewhere).unwrap().count(), 0);
}
