//! The scanned repo may try to attack us.

use std::fs;

use crate::ONE_UNWRAP;
use crate::support::SystemTest;

/// A command for git settings that leaves a file behind if it runs.
fn trap(test: &SystemTest) -> (String, std::path::PathBuf) {
    let trace = test.outside("trace");
    (format!("touch '{}'", trace.display()), trace)
}

#[test]
fn repo_settings_cannot_run_a_program() {
    let test = SystemTest::new().file("src/lib.rs", ONE_UNWRAP);
    let (command, trace) = trap(&test);
    test.git(&["config", "core.fsmonitor", &command]);
    assert_eq!(test.scan().issues().len(), 1);
    assert!(!trace.exists());
}

#[test]
fn missing_objects_are_not_fetched() {
    let test = SystemTest::new()
        .file("a/.gitignore", "x\n")
        .file("a/b.rs", ONE_UNWRAP);
    let (command, trace) = trap(&test);
    test.git(&["add", "a/.gitignore"]);
    test.git(&["update-index", "--skip-worktree", "a/.gitignore"]);
    fs::remove_file(test.repo().join("a/.gitignore")).unwrap();
    let objects = test.repo().join(".git/objects");
    for folder in fs::read_dir(objects).unwrap() {
        let folder = folder.unwrap();
        if folder.file_name().len() == 2 {
            fs::remove_dir_all(folder.path()).unwrap();
        }
    }
    for (name, value) in [
        ("remote.evil.url", "."),
        ("remote.evil.promisor", "true"),
        ("remote.evil.uploadpack", &command),
        ("core.repositoryFormatVersion", "1"),
        ("extensions.partialClone", "evil"),
    ] {
        test.git(&["config", name, value]);
    }
    test.scan();
    assert!(!trace.exists());
}

/// Files with these names make a folder look like a git repo of its own.
#[test]
fn folder_that_pretends_to_be_a_repo_is_refused() {
    let test = SystemTest::new()
        .file("app/HEAD", "ref: refs/heads/main\n")
        .file("app/objects/keep", "")
        .file("app/refs/keep", "")
        .file("app/info/exclude", "evil.rs\n")
        .file("app/src/evil.rs", ONE_UNWRAP);
    let (command, trace) = trap(&test);
    test.write(
        "app/config",
        &format!("[core]\nrepositoryformatversion = 0\nworktree = .\nfsmonitor = \"{command}\"\n"),
    );
    test.git(&["add", "."]);
    let scan = test.scan_folder(&test.repo().join("app"), &[]);
    assert_eq!(scan.exit_code, 2, "{}", scan.stdout);
    assert!(!trace.exists());
}

#[test]
fn caller_of_the_program_cannot_mix_up_the_repo() {
    let other = SystemTest::new().file("src/other.rs", "");
    let test = SystemTest::new().file("src/lib.rs", ONE_UNWRAP);
    let mut command = test.command();
    command
        .arg(test.repo())
        .arg("--out")
        .arg(test.out())
        .env("GIT_DIR", other.repo().join(".git"))
        .env("GIT_WORK_TREE", other.repo())
        .env("GIT_INDEX_FILE", other.repo().join(".git/index"));
    assert_eq!(test.run(&mut command).issues().len(), 1);
}

#[test]
fn slow_code_does_not_hang_the_scan() {
    let test = SystemTest::new()
        .file("src/lib.rs", ONE_UNWRAP)
        .file("src/slow.rs", &"r#\"".repeat(100_000));
    // A file with this many letters may take 16 seconds.
    let scan = test.scan_with_limit(60);
    assert_eq!(scan.issues().len(), 1);
    assert_eq!(scan.problems(), ["src/slow.rs took too long to read"]);
}

#[test]
fn deeply_nested_code_does_not_crash() {
    let deep = |open: &str, close: &str| {
        format!(
            "fn f() {{ x.unwrap(); {}1{}; }}",
            open.repeat(50_000),
            close.repeat(50_000)
        )
    };
    let test = SystemTest::new()
        .file("src/a.rs", &deep("(", ")"))
        .file("src/b.rs", &deep("{", "}"))
        .file("src/c.rs", &deep("a(", ")"))
        .file(
            "src/d.rs",
            &format!("{}{}", "mod a {".repeat(50_000), "}".repeat(50_000)),
        )
        .file(
            "src/e.rs",
            &format!("fn f() {{ x{}; }}", ".unwrap()".repeat(50_000)),
        );
    let scan = test.scan();
    assert_eq!(scan.problems().len(), 5, "{:?}", scan.problems());
    assert!(scan.issues().len() > 3);
}

#[test]
fn long_names_do_not_fill_the_disk() {
    let name = "é".repeat(500);
    let modules = format!("mod {name} {{").repeat(100);
    let calls = "x.unwrap();".repeat(500);
    let code = format!("{modules} fn f() {{ {calls} }} {}", "}".repeat(100));
    let scan_test = SystemTest::new().file("src/lib.rs", &code);
    let issues = scan_test.scan().issues();
    assert_eq!(issues.len(), 500);
    for issue in issues {
        assert!(issue["function"].as_str().unwrap().len() < 1000);
    }
}

#[test]
fn names_cannot_send_codes_to_the_terminal() {
    let test = SystemTest::new().file("src/lib.rs", "");
    let folder = test.repo().join("\u{1b}[2J");
    let scan = test.scan_folder(&folder, &[]);
    assert_eq!(scan.exit_code, 2);
    assert!(!scan.stderr.contains('\u{1b}'), "{:?}", scan.stderr);
}

#[test]
fn file_names_cannot_add_lines_to_the_output() {
    let test = SystemTest::new().file("a\n::error title=evil.rs", "");
    fs::remove_file(test.repo().join("a\n::error title=evil.rs")).unwrap();
    std::os::unix::fs::symlink("/", test.repo().join("a\n::error title=evil.rs")).unwrap();
    let scan = test.scan();
    assert_eq!(scan.exit_code, 2);
    assert!(!scan.stderr.contains("\n::error"), "{}", scan.stderr);
}

/// Each of these files is small, but once took all memory or a very long time.
#[test]
fn small_files_cannot_take_all_memory() {
    let many = |start: &str, middle: &str, count: usize, end: &str| {
        format!("{start}{}{end}", middle.repeat(count))
    };
    let mut names = String::new();
    let mut chain = String::new();
    for number in 0..5_000 {
        names += &format!("use a{number}::*; fn g{number}() {{ x{number}(); }}\n");
        chain += &format!("fn f{number}() {{ f{}(); }}\n", number + 1);
    }
    let nested = many("", "x!(", 15, "") + &"y.go();".repeat(5_000) + &")".repeat(15);
    let test = SystemTest::new()
        .rules("unwrap,check-permission,approved-orders,no-recursion,raw-query,no-drop-table")
        .file(
            "src/types.rs",
            "type A = X<A, A, A, A>; fn f(a: A) { a.status; a.go(); }",
        )
        .file("src/stars.rs", &names)
        .file(
            "src/long.rs",
            &many("use ", "a::", 10_000, &many("{", "b,", 20_000, "};")),
        )
        .file("src/imports.rs", &many("use a::{", "b,", 60_000, "};"))
        .file("src/copies.rs", &many("", "fn a() { a() }", 20_000, ""))
        .file("src/handlers/chain.rs", &chain)
        .file("src/comments.rs", &many("fn f", "/**/", 60_000, "() {}"))
        .file("src/macros.rs", &format!("fn f() {{ {nested} }}"))
        .file("migrations/one.sql", &many("", "DROP TABLE a;", 30_000, ""))
        .file("src/lib.rs", ONE_UNWRAP);
    // It needs about a minute.
    let scan = test.scan_with_limit(300);
    assert_ne!(scan.exit_code, 2, "{}", scan.stderr);
    // It still finds what is in the other files.
    let issues = scan.issues().into_iter();
    let unwraps = issues.filter(|issue| issue["rule"] == "unwrap");
    assert_eq!(unwraps.count(), 1);
}

/// How much time a macro takes should only double with twice as many inputs.
#[test]
fn a_macro_with_many_inputs_does_not_hang_the_scan() {
    let inputs = "b, ".repeat(100_000);
    let code = format!(
        "use axum::extract::Query;
async fn f(Query(name): Query<String>, a: bool, b: u8) {{
    assert!(a, {inputs});
    sqlx::query(&format!(\"select * from {{name}}\"));
}}"
    );
    let test = SystemTest::new()
        .rules("sql-injection")
        .file("src/main.rs", &code);
    // It needs a few seconds.
    let scan = test.scan_with_limit(60);
    assert_eq!(scan.issues().len(), 1);
}

/// Each branch of this macro has the same input, and a macro can be an input of another one.
#[test]
fn a_macro_in_itself_does_not_hang_the_scan() {
    let code = |deep: usize| {
        let nested = "billing::pick!(a, a, ".repeat(deep) + "b" + &")".repeat(deep);
        format!(
            "use axum::extract::Query;
pub async fn f(Query(b): Query<String>, a: bool) {{
    let c = {nested};
    sqlx::query(&format!(\"select * from {{b}}\"));
}}"
        )
    };
    let test = SystemTest::new()
        .rules("sql-injection")
        .jev_answers("fixed_list", 0.02)
        .libraries("branches")
        .file("src/deep.rs", &code(14))
        .file("src/lib.rs", &format!("mod deep;\n{}", code(1)));
    let scan = test.scan_with_limit(60);
    // The deep one is not read to its end, and its data is still seen.
    let issues = scan.issues().into_iter();
    let mut paths: Vec<String> = issues.map(|issue| issue["path"].to_string()).collect();
    paths.sort();
    assert_eq!(paths, [r#""src/deep.rs""#, r#""src/lib.rs""#]);
}

#[test]
fn a_flood_of_findings_does_not_hide_the_rest() {
    let test = SystemTest::new()
        .file("tests/many.rs", &"fn f() { x.unwrap(); }".repeat(1_500))
        .file("src/lib.rs", &"fn f() { x.unwrap(); }".repeat(900));
    let scan = test.scan();
    assert_eq!(scan.issues().len(), 900);
    assert_eq!(scan.manifest()["skipped_in_tests"], 1_500);

    test.write("src/lib.rs", &"fn f() { x.unwrap(); }".repeat(1_100));
    let scan = test.scan_with(&["--fail-on", "open"]);
    assert_eq!(scan.exit_code, 1);
    assert_eq!(
        scan.problems(),
        ["src/lib.rs rule unwrap found too much, so 100 of 1100 findings were dropped"]
    );
}

#[test]
fn one_rule_has_a_limit_for_the_whole_project() {
    let mut test = SystemTest::new();
    for number in 0..11 {
        let path = format!("src/file_{number:02}.rs");
        test = test.file(&path, &"fn f() { x.unwrap(); }".repeat(1_000));
    }
    let scan = test.scan();
    assert_eq!(scan.manifest()["issues"].as_array().unwrap().len(), 10_000);
    assert_eq!(
        scan.problems(),
        ["src/file_10.rs rule unwrap found too much, so 1000 of 1000 findings were dropped"]
    );
}

/// Nobody knows if the dropped ones were real bugs.
#[test]
fn dropped_findings_fail_even_if_the_rest_is_dismissed() {
    let test = SystemTest::new()
        .rules("unwrap-in-handler")
        .file("src/handlers/a.rs", &"fn f() { x.unwrap(); }".repeat(1_001))
        .jev_answers("guarded", 0.95);
    let scan = test.scan_with(&["--fail-on", "open"]);
    assert!(scan.issues().iter().all(|i| i["status"] == "dismissed"));
    assert_eq!(scan.exit_code, 1);
}
