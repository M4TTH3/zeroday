//! What a scan writes.

use std::fs;
use std::os::unix::fs::symlink;
use std::process::Stdio;

use serde_json::{Value, json};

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
    let stdout = test.scan().stdout;
    let (start, end) = stdout.split_once(" s, ").unwrap();
    let lines = ONE_UNWRAP.lines().count();
    let seconds = start.strip_prefix(&*format!("Scanned 1 file with {lines} lines in "));
    assert!(seconds.unwrap().parse::<f64>().unwrap() < 60.0, "{stdout}");
    let expected = format!("wrote 1 issue to {}\n  1 open\n", out.display());
    assert_eq!(end, expected);
}

/// With hundreds of issues, you want to know which rule is loud, and whether it is always
/// about the same line.
#[test]
fn summary_says_how_much_each_rule_found() {
    let unwraps =
        "fn a(x: Option<u8>) { x.unwrap(); x.unwrap(); }\nfn b(x: Option<u8>) { x.unwrap(); }\n";
    let query = "async fn f(Query(p): Query<P>) { sqlx::query(&p.name); }\n";
    let test = SystemTest::new()
        .rules("unwrap,sql-injection")
        .file("src/lib.rs", &format!("{unwraps}{query}"));
    let stdout = test.scan_with(&["--no-triage"]).stdout;
    let expected = "3 unwrap issues in 2 places\n1 sql-injection issue in 1 place\n";
    assert!(stdout.contains(expected), "{stdout}");
}

/// The part of the SARIF file with the issues.
fn sarif(test: &SystemTest) -> Value {
    let text = fs::read_to_string(test.out().join("zeroday.sarif")).unwrap();
    let mut json: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["version"], "2.1.0");
    json["runs"][0].take()
}

#[test]
fn sarif_has_the_place_the_id_and_the_route() {
    let test = SystemTest::fixture("circles").rules("no-module-loops");
    let scan = test.scan();
    let run = sarif(&test);
    let result = &run["results"][0];
    assert_eq!(result["level"], "error");
    let id = &result["partialFingerprints"]["primaryLocationLineHash"];
    assert_eq!(id, &scan.ids()[0]);
    let place = &result["locations"][0]["physicalLocation"];
    assert_eq!(place["artifactLocation"]["uri"], "src/db.rs");
    assert_eq!(place["region"]["startLine"], 4);
    let steps = &result["codeFlows"][0]["threadFlows"][0]["locations"];
    assert_eq!(steps.as_array().unwrap().len(), 2);
    let note = &steps[1]["location"]["message"]["text"];
    assert_eq!(note, "shop::web uses shop::db.");
    let rules = run["tool"]["driver"]["rules"].as_array().unwrap();
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0]["id"], "no-module-loops");
    let title = &rules[0]["shortDescription"]["text"];
    assert_eq!(title, &scan.issues()[0]["message"]);
}

#[test]
fn sarif_only_has_what_somebody_should_look_at() {
    let ignored = ONE_UNWRAP.replace("unwrap()", "unwrap() // zeroday: allow(unwrap) fine");
    let test = SystemTest::new().file("src/lib.rs", &ignored);
    test.scan();
    assert_eq!(sarif(&test)["results"], serde_json::json!([]));
}

/// GitHub looks for the file from the top of the repo.
#[test]
fn sarif_paths_start_at_the_top_of_the_repo() {
    let test = SystemTest::new().file("my app/src/lib.rs", ONE_UNWRAP);
    test.commit("one");
    test.scan_folder(&test.repo().join("my app"), &[]);
    let uri = &sarif(&test)["results"][0]["locations"][0]["physicalLocation"]["artifactLocation"];
    assert_eq!(uri["uri"], "my%20app/src/lib.rs");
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

#[test]
fn issues_with_one_cause_are_grouped() {
    let queries = |count: usize| {
        // In a block of its own, each is an issue.
        let query = "if p.all { sqlx::query(&name).execute(&db).await; }\n";
        let code = format!(
            "async fn f(Query(p): Query<P>, db: Db) {{
let name = clean(&p.name);
{}}}
fn clean(name: &str) -> String {{ name.trim().to_owned() }}
",
            query.repeat(count)
        );
        SystemTest::new()
            .rules("sql-injection")
            .file("src/lib.rs", &code)
    };
    let test = queries(3);
    let scan = test.scan();
    let group = &scan.manifest()["groups"][0];
    assert_eq!(group["rule"], "sql-injection");
    assert_eq!(
        (&group["path"], &group["line"]),
        (&json!("src/lib.rs"), &json!(7))
    );
    assert_eq!(group["code"], "name: &str");
    assert_eq!(group["issues"].as_array().unwrap().len(), 3);
    let line = "3 sql-injection issues go through src/lib.rs:7\n";
    assert!(scan.stdout.contains(line), "{}", scan.stdout);

    let test = queries(2);
    let scan = test.scan();
    assert_eq!(scan.manifest()["groups"], json!([]));
    assert!(!scan.stdout.contains("go through"), "{}", scan.stdout);
}

#[test]
fn later_places_with_the_same_data_are_in_the_first_issue() {
    let lines = [
        "async fn f(Query(p): Query<P>, db: Db) {",
        "let name = p.name;",
        "sqlx::query(&name).execute(&db).await;",
        "sqlx::query(&name).fetch_all(&db).await;",
        "save(&name, &db).await;",
        "}",
        "async fn save(name: &str, db: &Db) {",
        "sqlx::query(name).execute(db).await;",
        "}",
    ];
    let test = SystemTest::new()
        .rules("sql-injection")
        .file("src/lib.rs", &lines.join("\n"));
    let scan = test.scan();
    let [issue] = &scan.issues()[..] else {
        panic!("{:?}", scan.issues());
    };
    assert_eq!(issue["line"], 3);
    let message = issue["message"].as_str().unwrap();
    let end = ". The same data also gets to src/lib.rs:4 and 1 more place";
    assert!(message.ends_with(end), "{message}");
    let uses = issue["more_uses"].as_array().unwrap().iter();
    let uses: Vec<_> = uses.map(|step| step["line"].as_u64()).collect();
    assert_eq!(uses, [Some(4), Some(8)]);

    // A new one makes it a new issue, so that a pull request shows it.
    let id = issue["id"].clone();
    test.write(
        "src/lib.rs",
        &lines.join("\n").replace("save(&name, &db).await;", ""),
    );
    let fewer = test.scan().issues();
    assert_eq!(fewer.len(), 1);
    assert_ne!(fewer[0]["id"], id);
}

/// A comment only counts once it is approved, so a comparison can open issues again.
#[test]
fn reopened_issues_are_in_a_group() {
    let query = "// zeroday: allow(sql-injection) the names are ours
sqlx::query(&p.name).execute(&db).await;\n";
    let code = format!(
        "async fn f(Query(p): Query<P>, db: Db) {{\n{}}}\n",
        query.repeat(3)
    );
    let test = SystemTest::new()
        .rules("sql-injection")
        .file("src/other.rs", "");
    test.commit("before");
    test.write("src/lib.rs", &code);
    assert_eq!(test.scan().manifest()["groups"], json!([]));
    let scan = test.scan_with(&["--approved-in", "before"]);
    assert_eq!(scan.manifest()["counts"]["ignored"], 0);
    let issues = scan.manifest()["groups"][0]["issues"].clone();
    assert_eq!(issues.as_array().map(Vec::len), Some(3));
}
