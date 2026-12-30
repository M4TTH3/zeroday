//! Which files are scanned.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

use crate::ONE_UNWRAP;
use crate::support::SystemTest;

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
fn a_git_setting_cannot_hide_a_file() {
    let test = SystemTest::new().file("src/Main.rs", "");
    test.git(&["add", "."]);
    // With this, git thinks that both files are the same.
    test.git(&["config", "core.ignoreCase", "true"]);
    test.write("src/main.rs", ONE_UNWRAP);
    assert_eq!(test.scan().issues().len(), 1);
}

#[test]
fn ignored_file_is_skipped() {
    let test = SystemTest::new()
        .file(".gitignore", "generated.rs\n")
        .file("src/generated.rs", ONE_UNWRAP)
        .file("src/lib.rs", "");
    let scan = test.scan();
    scan.assert_quiet();
    assert_eq!(scan.manifest()["files_scanned"], 1);
}

#[test]
fn deleted_file_is_not_a_problem() {
    let test = SystemTest::new()
        .file("src/old.rs", ONE_UNWRAP)
        .file("src/user.rs", ONE_UNWRAP)
        .file("src/lib.rs", "");
    test.git(&["add", "."]);
    fs::remove_file(test.repo().join("src/old.rs")).unwrap();
    // Here a folder took the place of a file.
    fs::remove_file(test.repo().join("src/user.rs")).unwrap();
    test.write("src/user.rs/notes.txt", "hello");
    test.scan().assert_quiet();
}

#[test]
fn names_can_have_any_letters() {
    let test = SystemTest::new().file("src/é \"quoted\"\n.rs", ONE_UNWRAP);
    test.git(&["add", "."]);
    assert_eq!(test.scan().issues()[0]["path"], "src/é \"quoted\"\n.rs");
}

#[test]
fn part_of_a_repo_can_be_scanned() {
    let test = SystemTest::new()
        .file("app/src/lib.rs", ONE_UNWRAP)
        .file("other/src/lib.rs", ONE_UNWRAP);
    let scan = test.scan_folder(&test.repo().join("app"), &[]);
    assert_eq!(scan.issues().len(), 1);
    assert_eq!(scan.issues()[0]["path"], "src/lib.rs");
}

#[test]
fn default_folder_is_the_current_one() {
    let test = SystemTest::new().file("src/lib.rs", ONE_UNWRAP);
    let mut command = test.command();
    command
        .arg("--out")
        .arg(test.out())
        .current_dir(test.repo());
    assert_eq!(test.run(&mut command).issues().len(), 1);
}

#[test]
fn folder_without_git_is_scanned() {
    let test = SystemTest::new()
        .file("src/lib.rs", ONE_UNWRAP)
        .file(".hidden/lib.rs", ONE_UNWRAP)
        .file("target/CACHEDIR.TAG", "")
        .file("target/debug/built.rs", ONE_UNWRAP)
        .file("vendor/tool/src/lib.rs", ONE_UNWRAP);
    test.git_in(&test.repo().join("vendor/tool"), &["init", "--quiet"]);
    fs::remove_dir_all(test.repo().join(".git")).unwrap();

    let scan = test.scan();
    assert_eq!(scan.manifest()["files_scanned"], 1);
    assert_eq!(
        scan.problems(),
        [
            "target is marked as build output, so it was skipped",
            "vendor/tool is a separate git repo, so scan it on its own",
        ]
    );
}

#[test]
fn repo_in_a_repo_is_listed() {
    let test = SystemTest::new()
        .file("src/lib.rs", "")
        .file("vendor/tool/src/lib.rs", ONE_UNWRAP);
    test.git_in(&test.repo().join("vendor/tool"), &["init", "--quiet"]);
    let scan = test.scan();
    assert_eq!(scan.issues().len(), 0);
    assert_eq!(
        scan.problems(),
        ["vendor/tool is a separate git repo, so scan it on its own"]
    );
}

#[test]
fn copies_of_libraries_are_listed_and_not_scanned() {
    let test = SystemTest::new()
        .file("src/lib.rs", ONE_UNWRAP)
        .file("vendor/tool/Cargo.toml", "[package]\nname = \"tool\"")
        .file("vendor/tool/.cargo-checksum.json", "{}")
        .file("vendor/tool/src/lib.rs", ONE_UNWRAP);
    let problem = "vendor has copies of libraries from `cargo vendor`, which were skipped";
    let scan = test.scan();
    assert_eq!(scan.issues().len(), 1);
    assert_eq!(scan.problems(), [problem]);

    // What is not in one of the copies is yours.
    let test = test.file("vendor/group/mine/src/lib.rs", ONE_UNWRAP);
    let scan = test.scan();
    assert_eq!(scan.issues().len(), 2);
    assert_eq!(scan.problems(), [problem]);

    // Your own library beside them makes all of it yours.
    let test = test.file("vendor/mine/Cargo.toml", "");
    let scan = test.scan();
    assert_eq!(scan.issues().len(), 3);
    assert_eq!(scan.problems(), [""; 0]);
}

#[test]
fn sparse_checkout_is_listed() {
    let test = SystemTest::new()
        .file("src/lib.rs", "")
        .file("src/left_out.rs", ONE_UNWRAP)
        .file("notes.txt", "");
    test.git(&["add", "."]);
    for name in ["src/left_out.rs", "notes.txt"] {
        test.git(&["update-index", "--skip-worktree", name]);
        fs::remove_file(test.repo().join(name)).unwrap();
    }
    let problems = test.scan().problems();
    assert_eq!(
        problems,
        ["src/left_out.rs was left out by a sparse checkout"]
    );
}

#[test]
fn file_in_a_merge_conflict_is_scanned_once() {
    let test = SystemTest::new().file("src/lib.rs", "fn a() {}\n");
    test.git(&["config", "user.name", "test"]);
    test.git(&["config", "user.email", "test@localhost"]);
    let commit = |message| test.git(&["commit", "--quiet", "-am", message]);
    test.git(&["add", "."]);
    commit("one");
    test.git(&["checkout", "--quiet", "-b", "other"]);
    test.write("src/lib.rs", "fn b() {}\n");
    commit("two");
    test.git(&["checkout", "--quiet", "-"]);
    test.write("src/lib.rs", "fn c() {}\n");
    commit("three");
    test.git_fails(&["merge", "other"]);
    let conflict = fs::read_to_string(test.repo().join("src/lib.rs")).unwrap();
    assert!(conflict.contains("<<<<<<<"), "{conflict}");

    test.write("src/lib.rs", ONE_UNWRAP);
    assert_eq!(test.scan().issues().len(), 1);
}

#[test]
fn links_are_listed_and_not_followed() {
    let test = SystemTest::new().file("src/lib.rs", "");
    let outside = test.outside("secret");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("a.rs"), ONE_UNWRAP).unwrap();
    symlink(outside.join("a.rs"), test.repo().join("src/file.rs")).unwrap();
    symlink(&outside, test.repo().join("src/folder")).unwrap();

    let scan = test.scan();
    assert_eq!(scan.issues().len(), 0);
    assert_eq!(
        scan.problems(),
        [
            "src/file.rs is a link, and links are not followed",
            "src/folder is a link, and links are not followed",
        ]
    );
}

#[test]
fn file_that_cannot_be_read_is_listed() {
    let test = SystemTest::new()
        .file("src/lib.rs", "")
        .file("src/bytes.rs", "")
        .file("src/locked.rs", "");
    fs::write(test.repo().join("src/bytes.rs"), b"\xff\xfe").unwrap();
    let locked = test.repo().join("src/locked.rs");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o0)).unwrap();
    // Nothing is locked for root.
    let is_root = fs::read(&locked).is_ok();

    let scan = test.scan();
    let problems = scan.problems();
    assert_eq!(problems[0], "src/bytes.rs is not valid text");
    if !is_root {
        assert_eq!(scan.manifest()["files_scanned"], 1);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[1].starts_with("src/locked.rs could not be read"));
    }
}

/// A rule that searches for text would miss it.
#[test]
fn text_file_that_cannot_be_read_is_listed() {
    let test = SystemTest::new()
        .rules("no-drop-table")
        .file("src/lib.rs", "")
        .file("migrations/1.sql", "")
        .file("other.sql", "");
    let paths = ["migrations/1.sql", "other.sql"].map(|path| test.repo().join(path));
    for path in &paths {
        fs::set_permissions(path, fs::Permissions::from_mode(0o0)).unwrap();
    }
    let is_root = fs::read(&paths[0]).is_ok();
    let problems = test.scan().problems();
    if !is_root {
        assert_eq!(problems.len(), 1, "nobody searched in the other one");
        assert!(problems[0].starts_with("migrations/1.sql could not be read"));
    }
}

#[test]
fn folder_that_cannot_be_opened_is_listed() {
    let test = SystemTest::new()
        .file("src/lib.rs", "")
        .file("private/a.rs", ONE_UNWRAP);
    let private = test.repo().join("private");
    fs::set_permissions(&private, fs::Permissions::from_mode(0o0)).unwrap();
    let is_root = fs::read_dir(&private).is_ok();
    let problems = test.scan().problems();
    fs::set_permissions(&private, fs::Permissions::from_mode(0o755)).unwrap();
    if !is_root {
        assert!(problems[0].contains("private"), "{problems:?}");
    }
}

#[test]
fn broken_code_is_listed() {
    let test = SystemTest::new().file(
        "src/lib.rs",
        "fn fine(x: Option<u8>) { x.unwrap(); }\n\nfn broken( {\n",
    );
    let scan = test.scan();
    assert_eq!(scan.problems(), ["src/lib.rs could not read line 3"]);
    assert_eq!(scan.issues().len(), 1, "the rest is still checked");
    assert!(scan.stdout.contains("1 problem"), "{}", scan.stdout);
}

#[test]
fn code_loaded_from_other_files_is_listed() {
    let test = SystemTest::new().file("src/lib.rs", "include!(\"more.txt\");\n");
    assert_eq!(
        test.scan().problems(),
        ["src/lib.rs loads code that is not in a .rs file on line 1"]
    );
}

#[test]
fn included_file_is_scanned_as_a_part_of_the_module() {
    let test = SystemTest::new()
        .rules("raw-query")
        .file(
            "src/lib.rs",
            "use sqlx::query; include!(\"../tests/more.rs\");",
        )
        .file("tests/more.rs", "fn load() { query(1); }");
    assert_eq!(test.scan().issues().len(), 1);
}

#[test]
fn folder_with_no_rust_is_an_error() {
    let test = SystemTest::new().file("README.md", "hello");
    let scan = test.scan();
    assert_eq!(scan.exit_code, 2);
    assert!(scan.stderr.contains("no Rust files"), "{}", scan.stderr);
}
