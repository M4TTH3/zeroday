//! What a scan writes.

use std::fs;
use std::os::unix::fs::symlink;
use std::process::Stdio;

use crate::ONE_UNWRAP;
use crate::support::SystemTest;

#[test]
fn output_format() {
    let test = SystemTest::fixture("output_format").rules("unwrap,raw-query,no-recursion");
    let scan = test.scan();
    assert_eq!(scan.exit_code, 0, "{}", scan.stderr);
    scan.assert_snapshot("output_format");
}

#[test]
fn issues_are_sorted_by_file_and_line() {
    let test = SystemTest::new()
        .rules("unwrap-in-tests,unwrap")
        .file(
            "src/b.rs",
            "fn f() {\n    a.unwrap();\n    b.unwrap();\n}\n",
        )
        .file("src/a.rs", ONE_UNWRAP);
    let issues = test.scan().issues();
    let places: Vec<_> = issues
        .iter()
        .map(|issue| (issue["path"].as_str().unwrap(), issue["line"].as_u64()))
        .collect();
    assert_eq!(places.len(), 6);
    assert!(places.is_sorted(), "{places:?}");
}

/// Two rules can report the same spot. The order is the one in `main.rs`.
#[test]
fn rules_on_one_spot_keep_their_order() {
    let test = SystemTest::new()
        .rules("unwrap-in-tests,unwrap")
        .file("src/lib.rs", ONE_UNWRAP);
    let first = test.scan().ids();
    assert!(first[0].starts_with("unwrap-in-tests-"), "{first:?}");
    assert_eq!(test.scan().ids(), first);
}

#[test]
fn summary_says_what_was_found() {
    let test = SystemTest::new().file("src/lib.rs", ONE_UNWRAP);
    let out = test.out();
    let expected = format!(
        "Scanned 1 file, wrote 1 issue to {}\n  1 open\n",
        out.display()
    );
    assert_eq!(test.scan().stdout, expected);
}

#[test]
fn output_folder_can_be_new_and_deep() {
    let test = SystemTest::new().file("src/lib.rs", ONE_UNWRAP);
    let out = test.outside("a/b/c");
    let mut command = test.command();
    command.arg(test.repo()).arg("--out").arg(&out);
    assert_eq!(test.run(&mut command).exit_code, 0);
    assert!(out.join("manifest.json").exists());
}

#[test]
fn only_our_own_files_are_replaced() {
    let test = SystemTest::new().file("src/lib.rs", ONE_UNWRAP);
    test.scan();
    let theirs = ["backup-202612271530.json", "my notes.txt"];
    for name in theirs {
        fs::write(test.out().join("issues").join(name), "keep me").unwrap();
    }
    let unfinished = test.out().join(".zeroday-unfinished.json");
    fs::write(&unfinished, "from a scan that was stopped").unwrap();

    test.write("src/lib.rs", "fn fine() {}\n");
    let scan = test.scan();
    assert_eq!(scan.exit_code, 0, "{}", scan.stderr);
    assert_eq!(scan.manifest()["issues"].as_array().unwrap().len(), 0);
    assert_eq!(scan.issue_files(), theirs);
    assert!(!unfinished.exists());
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
fn manifest_is_only_there_when_everything_was_written() {
    let test = SystemTest::new().file("src/lib.rs", ONE_UNWRAP);
    let id = &test.scan().ids()[0];
    // A folder in the way of an issue file.
    let blocked = test.out().join("issues").join(format!("{id}.json"));
    fs::remove_file(&blocked).unwrap();
    fs::create_dir(&blocked).unwrap();
    assert_eq!(test.scan().exit_code, 2);
    assert!(!test.out().join("manifest.json").exists());
}

#[test]
fn foreign_manifest_is_kept() {
    let test = SystemTest::new().file("src/lib.rs", ONE_UNWRAP);
    fs::create_dir(test.out()).unwrap();
    let manifest = test.out().join("manifest.json");
    fs::write(&manifest, r#"{ "name": "my web app" }"#).unwrap();

    assert_eq!(test.scan().exit_code, 2);
    assert!(fs::read_to_string(manifest).unwrap().contains("my web app"));
}

#[test]
fn a_file_is_not_a_folder_to_scan() {
    let test = SystemTest::new().file("src/lib.rs", ONE_UNWRAP);
    test.scan();
    let scan = test.scan_folder(&test.repo().join("src/lib.rs"), &[]);
    assert_eq!(scan.exit_code, 2);
    assert!(scan.stderr.contains("is not a folder"), "{}", scan.stderr);
    let old = test.out().join("manifest.json");
    assert!(old.exists(), "a typo does not delete old results");
}

#[test]
fn nobody_has_to_read_the_summary() {
    let test = SystemTest::new().file("src/lib.rs", ONE_UNWRAP);
    let mut command = test.command();
    command.arg(test.repo()).arg("--out").arg(test.out());
    let mut child = command.stdout(Stdio::piped()).spawn().unwrap();
    drop(child.stdout.take());
    assert_eq!(child.wait().unwrap().code(), Some(0));
}

#[test]
fn linked_output_folder_is_refused() {
    let test = SystemTest::new().file("src/lib.rs", ONE_UNWRAP);
    let victim = test.outside("victim");
    fs::create_dir(&victim).unwrap();
    symlink(&victim, test.repo().join("results")).unwrap();
    for out in ["results", "results/deeper"] {
        let mut command = test.command();
        command
            .arg(".")
            .args(["--out", out])
            .current_dir(test.repo());
        let scan = test.run(&mut command);
        assert_eq!(scan.exit_code, 2, "{out}");
        assert!(scan.stderr.contains("is a link"), "{}", scan.stderr);
    }
    assert_eq!(fs::read_dir(victim).unwrap().count(), 0);
}

#[test]
fn linked_issues_folder_is_refused() {
    let test = SystemTest::new().file("src/lib.rs", ONE_UNWRAP);
    let elsewhere = test.outside("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    fs::create_dir(test.out()).unwrap();
    symlink(&elsewhere, test.out().join("issues")).unwrap();
    assert_eq!(test.scan().exit_code, 2);
    assert_eq!(fs::read_dir(elsewhere).unwrap().count(), 0);
}

#[test]
fn linked_manifest_is_refused() {
    let test = SystemTest::new().file("src/lib.rs", ONE_UNWRAP);
    fs::create_dir(test.out()).unwrap();
    symlink("/dev/zero", test.out().join("manifest.json")).unwrap();
    assert_eq!(test.scan().exit_code, 2);
}
