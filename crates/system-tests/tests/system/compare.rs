//! What is new since an earlier commit.

use serde_json::json;

use crate::ONE_UNWRAP;
use crate::support::{Scan, SystemTest};

const SINCE: [&str; 4] = ["--fail-on", "open", "--new-since", "before"];

/// A repo with one issue that has been there for a while.
fn old_project() -> SystemTest {
    let test = SystemTest::new().file("src/lib.rs", ONE_UNWRAP);
    test.commit("before");
    test
}

/// Whether each issue is new.
fn new(scan: &Scan) -> Vec<bool> {
    let issues = scan.issues().into_iter();
    issues
        .map(|issue| issue["new"].as_bool().unwrap())
        .collect()
}

#[test]
fn old_issues_do_not_fail() {
    let test = old_project();
    // Neither a new line above it nor a new file changes that.
    test.write("src/lib.rs", &format!("// New.\n{ONE_UNWRAP}"));
    test.write("src/other.rs", "fn fine() {}\n");
    let scan = test.scan_with(&SINCE);
    assert_eq!(scan.exit_code, 0, "{}", scan.stderr);
    assert_eq!(new(&scan), [false], "it is still written");
    assert!(
        scan.stdout.contains("  0 issues new since before\n"),
        "{}",
        scan.stdout
    );
}

#[test]
fn new_issues_fail() {
    let test = old_project();
    test.write("src/a.rs", ONE_UNWRAP);
    let scan = test.scan_with(&SINCE);
    assert_eq!(scan.exit_code, 1);
    assert_eq!(new(&scan), [true, false]);
    let since = &scan.manifest()["new_since"];
    assert_eq!(since["issues"], 1);
    assert_eq!(since["commit"].as_str().unwrap().len(), 40);
    assert_eq!(test.scan().issues()[0]["new"], json!(null), "nobody asked");
}

#[test]
fn a_second_copy_is_new() {
    let test = old_project();
    test.write(
        "src/lib.rs",
        &ONE_UNWRAP.replace("    x", "    x.unwrap();\n    x"),
    );
    let scan = test.scan_with(&SINCE);
    assert_eq!(new(&scan), [false, true]);
    assert_eq!(scan.exit_code, 1);
}

/// The reported line is the same, but the check above it is gone.
#[test]
fn an_issue_that_was_safe_before_is_new() {
    let guarded = "fn f() {\n    if !m.contains_key(&k) { return; }\n    m.get(&k).unwrap();\n}\n";
    let test = SystemTest::new()
        .rules("unwrap-in-handler")
        .jev_answers("guarded", 0.05)
        .jev_answers_code("guarded", "contains_key", 0.95)
        .file("src/handlers/a.rs", guarded);
    test.commit("before");
    assert_eq!(test.scan_with(&SINCE).exit_code, 0);

    test.write("src/handlers/a.rs", &guarded.replace("return;", ""));
    assert_eq!(test.scan_with(&SINCE).exit_code, 0, "still guarded");
    test.write(
        "src/handlers/a.rs",
        "fn f() {\n    m.get(&k).unwrap();\n}\n",
    );
    let scan = test.scan_with(&SINCE);
    assert_eq!(new(&scan), [true]);
    assert_eq!(scan.exit_code, 1);
}

#[test]
fn a_new_rule_does_not_fail_on_old_code() {
    let test = old_project().rules("unwrap,unwrap-in-tests");
    let scan = test.scan_with(&SINCE);
    assert_eq!(new(&scan), [false, false]);
    assert_eq!(scan.exit_code, 0);
}

#[test]
fn an_empty_commit_has_no_old_issues() {
    let test = SystemTest::new().file("notes.txt", "");
    test.commit("before");
    test.write("src/lib.rs", ONE_UNWRAP);
    let scan = test.scan_with(&SINCE);
    assert_eq!(new(&scan), [true]);
    assert_eq!(scan.exit_code, 1);
}

#[test]
fn a_folder_in_the_repo_is_compared_with_itself() {
    let test = SystemTest::new().file("app/src/lib.rs", ONE_UNWRAP);
    test.commit("before");
    let folder = test.repo().join("app");
    assert_eq!(new(&test.scan_folder(&folder, &SINCE)), [false]);
}

#[test]
fn too_many_findings_only_fail_if_there_are_more_than_before() {
    let test = SystemTest::new().rules("too-much").file("src/lib.rs", "");
    test.commit("before");
    let scan = test.scan_with(&SINCE);
    assert_eq!(scan.manifest()["dropped"], 200);
    assert_eq!(scan.exit_code, 0);
    let problems = scan.problems().join("\n");
    assert!(
        problems.contains("new issues can be among those"),
        "{problems}"
    );
    test.write("src/more.rs", "");
    let scan = test.scan_with(&SINCE);
    assert_eq!(scan.manifest()["new_since"]["dropped"], 200);
    assert_eq!(scan.exit_code, 1);
}

#[test]
fn a_commit_that_does_not_exist_is_an_error() {
    // Also if there is nothing to compare.
    let test = SystemTest::new().file("src/lib.rs", "fn fine() {}\n");
    test.commit("before");
    for setting in ["--new-since", "--approved-in"] {
        let scan = test.scan_with(&[setting, "befor"]);
        assert_eq!(scan.exit_code, 2);
        assert!(
            scan.stderr.contains("there is no commit befor"),
            "{}",
            scan.stderr
        );
    }
}

/// Without an answer, nobody knows if the change made it worse.
#[test]
fn an_unanswered_question_is_new_if_the_code_changed() {
    let guarded = "fn f() {\n    if !m.contains_key(&k) { return; }\n    m.get(&k).unwrap();\n}\n";
    let test = SystemTest::new()
        .rules("unwrap-in-handler")
        .file("src/handlers/a.rs", guarded);
    test.commit("before");
    let args = [&SINCE[..], &["--no-triage"]].concat();
    test.write("src/handlers/a.rs", &format!("// New.\n{guarded}"));
    assert_eq!(test.scan_with(&args).exit_code, 0);
    test.write(
        "src/handlers/a.rs",
        "fn f() {\n    m.get(&k).unwrap();\n}\n",
    );
    assert_eq!(test.scan_with(&args).exit_code, 1);
}

/// The line and its function are the same, but the check does nothing any more.
#[test]
fn an_issue_is_new_if_a_helper_changed() {
    const SHOW: &str = "use super::check::is_known; fn show(id: Id, all: Map) { if !is_known(&id) || id.x.is_in() { return; } all.get(&id).unwrap(); }\n";
    const GOOD: &str =
        "fn is_known(id: &Id) -> bool { ALL.contains(id) }\nconst ALL: [Id; 1] = [1];\n";
    let new_after = |before: &str, after: &str| {
        let test = SystemTest::new()
            .rules("unwrap-in-handler")
            .file("src/handlers/user.rs", SHOW)
            .file("src/handlers/check.rs", before)
            .jev_answers("guarded", 0.6)
            .jev_answers("is_known", 0.9)
            .jev_answers("is_in", 0.9)
            .jev_answers("deep", 0.9)
            .jev_answers("Known", 0.9);
        test.commit("before");
        test.write("src/handlers/check.rs", after);
        let scan = test.scan_with(&SINCE);
        assert_eq!(scan.issues().len(), 1);
        new(&scan)[0]
    };
    assert!(!new_after(
        GOOD,
        &format!("// New.\nfn other() {{}}\n{GOOD}")
    ));
    assert!(new_after(GOOD, &GOOD.replace("ALL.contains(id)", "true")));
    assert!(new_after(GOOD, &GOOD.replace("[1]", "[2]")));
    // A macro could make it, so the model did not see it.
    let made = "macro_rules! make { ($name:ident) => { fn $name(id: &Id) -> bool { ALL.contains(id) } } }\nmake!(is_known);\n";
    assert!(!new_after(made, &format!("{made}fn other() {{}}\n")));
    assert!(new_after(made, &made.replace("ALL.contains(id)", "true")));
    assert!(new_after(
        made,
        &made.replace("make!(is_known)", "make!(is_known, 1)")
    ));
    // One is missing, and the other one calls something that changed.
    let deep = "make!(is_in);\nfn is_known(id: &Id) -> bool { deep(id) }\nfn deep(id: &Id) -> bool { ALL.contains(id) }\n";
    assert!(new_after(deep, &deep.replace("ALL.contains(id)", "true")));
    // The model could not even see these, because nobody knows which one is meant.
    let method = |n: usize| format!("impl A{n} {{ fn is_in(&self) -> bool {{ self.{n} }} }}\n");
    let many: String = (0..17).map(method).collect();
    assert!(new_after(&many, &many.replace("self.16", "true")));
    // Two of three have the same code.
    let three = "impl A { fn is_in(&self) -> bool { self.0 } } impl B { fn is_in(&self) -> bool { self.0 } } impl C { fn is_in(&self) -> bool { true } }";
    assert!(new_after(three, &three.replacen("self.0", "true", 1)));
    // The code says that there is another version, but the one we see changed.
    let two = "lib::make!(is_known);\nfn is_known(id: &Id) -> bool { deep(id) }\nfn deep(id: &Id) -> bool { ALL.contains(id) }\n";
    assert!(new_after(two, &two.replace("ALL.contains(id)", "true")));
    // Only the attribute says what the type checks.
    let ty = "#[check(max = 5)]\npub struct Known(u8);\nfn is_known(id: &Known) -> bool { id.is_in() }\n";
    assert!(new_after(ty, &ty.replace("5", "500")));
    // A macro without a name in its call.
    let macro_only = "macro_rules! make { () => { pub fn is_known(id: &Id) -> bool { ALL.contains(id) } } }\nmake!();\n";
    assert!(new_after(
        macro_only,
        &macro_only.replace("ALL.contains(id)", "true")
    ));
}

/// Without an answer, nobody knows which functions matter, so all of them count.
#[test]
fn an_issue_without_an_answer_is_new_if_a_helper_changed() {
    let code = "fn show(id: Id, all: Map) { if !is_known(&id) { return; } all.get(&id).unwrap(); }\nfn is_known(id: &Id) -> bool { ALL.contains(id) }\n";
    let test = SystemTest::new()
        .rules("unwrap-in-handler")
        .file("src/handlers/user.rs", code)
        .jev_is_down();
    test.commit("before");
    assert_eq!(new(&test.scan_with(&SINCE)), [false]);
    test.write(
        "src/handlers/user.rs",
        &code.replace("ALL.contains(id)", "true"),
    );
    assert_eq!(new(&test.scan_with(&SINCE)), [true]);
}

/// The function of the issue is the same, but not a list that it uses.
#[test]
fn an_issue_is_new_if_a_constant_changed() {
    let code = "fn show(id: Id, all: Map) { if !LIST.contains(&id) { return; } all.get(&id).unwrap(); }\nconst LIST: &[Id] = &[1];\n";
    let test = SystemTest::new()
        .rules("unwrap-in-handler")
        .file("src/handlers/user.rs", code)
        .jev_answers("guarded", 0.6);
    test.commit("before");
    assert_eq!(new(&test.scan_with(&SINCE)), [false]);
    test.write("src/handlers/user.rs", &code.replace("&[1]", "&[1, 2]"));
    assert_eq!(new(&test.scan_with(&SINCE)), [true]);
}

/// The first use is the same, but it is about other modules.
#[test]
fn another_circle_is_new() {
    let test = SystemTest::new()
        .rules("no-module-loops")
        .file("src/lib.rs", "mod a; mod b; mod c;")
        .file("src/a.rs", "use crate::b::B; pub struct A;")
        .file("src/b.rs", "use crate::a::A; pub struct B;")
        .file("src/c.rs", "pub struct C;");
    test.commit("before");
    assert_eq!(new(&test.scan_with(&SINCE)), [false]);
    test.write("src/b.rs", "use crate::c::C; pub struct B;");
    test.write("src/c.rs", "use crate::a::A; pub struct C;");
    assert_eq!(new(&test.scan_with(&SINCE)), [true]);
}

/// Anybody can make a tag with the name of a branch, and git would take the tag.
#[test]
fn a_name_that_means_two_commits_is_an_error() {
    let test = old_project();
    test.git(&["branch", "before"]);
    let scan = test.scan_with(&SINCE);
    assert_eq!(scan.exit_code, 2);
    assert!(
        scan.stderr.contains("a tag and a branch"),
        "{}",
        scan.stderr
    );
    let args = ["--new-since", "refs/heads/before"];
    assert_eq!(test.scan_with(&args).exit_code, 0);
}

/// More than a thousand pages with the same bug. Half of them have a longer way to it.
fn many_pages() -> String {
    let mut code = "fn search(r: &HttpRequest) -> String { r.query_string().to_owned() }\n\
                    async fn run(text: String) { sqlx::raw_sql(&text).execute(DB).await; }\n\
                    async fn far(text: String) { run(text).await; }\n"
        .to_owned();
    for number in 0..600 {
        code += &format!("async fn near{number}(r: HttpRequest) {{ run(search(&r)).await; }}\n");
        code += &format!("async fn far{number}(r: HttpRequest) {{ far(search(&r)).await; }}\n");
    }
    code
}

/// A scan only shows some of so many ways. A new one must not get lost in there.
#[test]
fn a_new_way_among_thousands_is_new() {
    let test = SystemTest::new()
        .rules("sql-injection")
        .file("src/lib.rs", &many_pages());
    test.commit("before");
    let since = [&SINCE[..], &["--no-triage"]].concat();
    let issues = test.scan_with(&["--no-triage"]).issues();
    assert_eq!(issues.len(), 512);
    let is_noted = |issue: &serde_json::Value| {
        let route = issue["route"].as_array().unwrap();
        route.last().unwrap()["note"] == "There are 688 longer ways here from the same source."
    };
    assert_eq!(issues.iter().filter(|issue| is_noted(issue)).count(), 1);

    let same = test.scan_with(&since);
    assert_eq!((same.exit_code, same.issues().len()), (0, 512));
    let problems = same.problems();
    assert!(problems[0].contains("found 688 more ways"), "{problems:?}");
    // One that was not shown leads through other code now.
    let changed = many_pages().replace(
        "far7(r: HttpRequest) {",
        "far7(r: HttpRequest) { check(&r);",
    );
    test.write("src/lib.rs", &changed);
    let scan = test.scan_with(&since);
    assert_eq!((scan.exit_code, scan.issues().len()), (1, 513));
    test.write("src/lib.rs", &many_pages());
    test.write(
        "src/new.rs",
        "async fn new(r: HttpRequest) { crate::far(crate::search(&r)).await; }\n",
    );
    let scan = test.scan_with(&since);
    assert_eq!((scan.exit_code, scan.issues().len()), (1, 513));
    let issues = scan.issues();
    let new: Vec<_> = issues.iter().filter(|issue| issue["new"] == true).collect();
    assert_eq!(new.len(), 1);
    assert_eq!(new[0]["route"][2]["path"], "src/new.rs");
}

/// Somebody approved the old ways, and that says nothing about a new one.
#[test]
fn a_new_way_among_thousands_is_not_approved() {
    let comment = "// zeroday: allow(sql-injection) every page checks the text\nasync fn run(";
    let code = many_pages().replace("async fn run(", comment);
    let test = SystemTest::new()
        .rules("sql-injection")
        .file("src/lib.rs", &code);
    test.commit("before");
    let approved = [
        "--no-triage",
        "--fail-on",
        "open",
        "--approved-in",
        "before",
    ];
    let scan = test.scan_with(&approved);
    assert_eq!((scan.exit_code, scan.issues().len()), (0, 512));
    test.write(
        "src/new.rs",
        "async fn new(r: HttpRequest) { crate::far(crate::search(&r)).await; }\n",
    );
    for more in [&[][..], &["--new-since", "before"]] {
        let scan = test.scan_with(&[&approved, more].concat());
        assert_eq!((scan.exit_code, scan.issues().len()), (1, 513), "{more:?}");
    }
}

/// A rule can only report so many ways. One in the last file must not get lost, because
/// there are many others in the files before it.
#[test]
fn a_new_bug_in_the_last_file_is_found() {
    let mut code =
        "fn search(r: &HttpRequest) -> String { r.query_string().to_owned() }\n".to_owned();
    for number in 0..100 {
        code += &format!(
            "async fn run{number}(text: String) {{ sqlx::raw_sql(&text).execute(DB).await; }}\n"
        );
    }
    let calls: String = (0..100)
        .map(|n| format!("run{n}(search(&r)).await; "))
        .collect();
    for number in 0..110 {
        code += &format!("async fn page{number}(r: HttpRequest) {{ {calls} }}\n");
    }
    let test = SystemTest::new()
        .rules("sql-injection")
        .file("src/lib.rs", &code);
    test.commit("before");
    let bug = "async fn last(Query(p): Query<P>) { sqlx::raw_sql(&p.name).execute(DB).await; }\n";
    test.write("src/zlast.rs", bug);
    let since = [&SINCE[..], &["--no-triage"]].concat();
    let scan = test.scan_with(&since);
    let issues = scan.issues();
    let new = issues.iter().filter(|issue| issue["new"] == true);
    let new: Vec<_> = new.map(|issue| &issue["path"]).collect();
    assert_eq!((scan.exit_code, new), (1, vec![&json!("src/zlast.rs")]));
}
