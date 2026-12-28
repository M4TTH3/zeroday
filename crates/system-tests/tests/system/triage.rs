//! Questions, answers and the cache.

use std::fs;

use serde_json::json;

use crate::support::{SystemTest, read_folder};

const GUARDED: &str = "\
fn show(id: Id, cache: &Cache) -> User {
    if !cache.contains_key(&id) {
        return User::guest();
    }
    cache.get(&id).unwrap().clone()
}
";

/// One handler with an unwrap, and a rule that asks about it.
fn handler() -> SystemTest {
    SystemTest::new()
        .rules("unwrap-in-handler")
        .file("src/handlers/user.rs", GUARDED)
}

fn status_for(answer: f64, rule: &'static str) -> String {
    let test = handler().rules(rule).jev_answers("guarded", answer);
    let issue = &test.scan().issues()[0];
    assert_eq!(issue["answers"]["guarded"], answer);
    issue["status"].as_str().unwrap().to_owned()
}

#[test]
fn number_becomes_a_status() {
    assert_eq!(status_for(0.95, "unwrap-in-handler"), "dismissed");
    assert_eq!(status_for(0.5, "unwrap-in-handler"), "needs_review");
    assert_eq!(status_for(0.02, "unwrap-in-handler"), "open");
}

#[test]
fn rule_sets_its_own_limit() {
    assert_eq!(status_for(0.85, "strict-unwrap"), "needs_review");
    assert_eq!(status_for(0.95, "strict-unwrap"), "dismissed");
}

#[test]
fn careless_limit_is_refused() {
    let scan_test = handler().rules("careless-unwrap");
    let scan = scan_test.scan();
    assert_eq!(scan.exit_code, 2);
    assert!(scan.stderr.contains("careless-unwrap"), "{}", scan.stderr);
}

#[test]
fn trial_rule_never_dismisses() {
    assert_eq!(status_for(0.95, "trial-unwrap"), "needs_review");
    assert_eq!(status_for(0.02, "trial-unwrap"), "open");
}

#[test]
fn trust_needs_examples() {
    let test = handler().rules("blindly-trusted");
    let scan = test.scan();
    assert_eq!(scan.exit_code, 2);
    assert!(scan.stderr.contains("example"), "{}", scan.stderr);
}

#[test]
fn question_without_an_example_dismisses_nothing() {
    let test = handler()
        .rules("two-questions")
        .jev_answers("guarded", 0.95)
        .jev_answers("reachable", 0.02);
    let scan = test.scan();
    assert_eq!(scan.issues()[0]["status"], "needs_review");
    let problem = &scan.problems()[0];
    assert!(
        problem.contains("two-questions") && problem.contains("reachable"),
        "{problem}"
    );
    let rule = &scan.manifest()["rules"][0];
    assert_eq!(rule["untested_questions"][0], "reachable");
}

#[test]
fn answers_that_disagree_need_a_review() {
    let test = handler()
        .rules("two-questions")
        .jev_answers("guarded", 0.95)
        .jev_answers("reachable", 0.95);
    assert_eq!(test.scan().issues()[0]["status"], "needs_review");
    assert_eq!(test.jev_requests().len(), 1, "both go in one request");
}

#[test]
fn exact_spot_is_marked_and_comments_are_left_out() {
    let test = handler().jev_answers("guarded", 0.95);
    let code = GUARDED.replace("return", "// This is safe.\n        return");
    test.write("src/handlers/user.rs", &code);
    test.scan();
    let state = &test.jev_requests()[0]["state"];
    assert_eq!(state["matched"], "cache.get(&id).unwrap()");
    let function = state["function"].as_str().unwrap();
    assert!(function.contains(">>>cache.get(&id).unwrap()<<<.clone()"));
    assert!(!function.contains("This is safe"), "{function}");
    let asked = test.jev_requests()[0]["questions"]["guarded"].to_string();
    assert!(asked.contains("In `function`, the code in `matched` is between"));
    assert!(!asked.contains("hidden"), "{asked}");
}

#[test]
fn text_match_sends_the_lines_around_it() {
    let test = SystemTest::new()
        .rules("no-drop-table")
        .file("src/lib.rs", "")
        .file(
            "migrations/1.sql",
            "CREATE TABLE a;\nSET PASSWORD = 'Winter2024!';\nDROP TABLE a;\n",
        )
        .jev_answers("temporary", 0.02);
    assert_eq!(test.scan().issues()[0]["status"], "open");
    let nearby = test.jev_requests()[0]["state"]["nearby"].to_string();
    assert!(nearby.contains("CREATE TABLE a") && nearby.contains(">>>DROP TABLE<<<"));
    assert!(!nearby.contains("Winter2024"), "{nearby}");
}

#[test]
fn secret_is_never_written_or_sent() {
    const SECRET: &str = "q7Vx2mLr90TzKd4WbN8sYcE1";
    let test = SystemTest::new()
        .rules("hard-coded-key")
        .file(
            "src/lib.rs",
            &format!("const API_KEY: &str = \"{SECRET}\";\n"),
        )
        .jev_answers("real", 0.9);
    let scan = test.scan();
    let issue = &scan.issues()[0];
    let shown = "<hidden, 24 letters and digits>";
    assert_eq!(issue["code"], format!("\"{shown}\""));
    assert!(issue["message"].as_str().unwrap().contains(shown));

    let sent = serde_json::to_string(&test.jev_requests()).unwrap();
    assert!(sent.contains(shown) && !sent.contains(SECRET), "{sent}");
    assert!(sent.contains("looked like a real secret"), "{sent}");
    for folder in [test.out(), test.cache()] {
        let files = read_folder(&folder);
        assert!(!files.is_empty());
        for (path, text) in files {
            assert!(!text.contains(SECRET), "{}", path.display());
        }
    }
}

#[test]
fn api_key_is_never_written() {
    let test = handler().jev_answers("guarded", 0.95);
    let scan = test.scan();
    for folder in [test.out(), test.cache()] {
        for (path, text) in read_folder(&folder) {
            assert!(!text.contains(crate::fake_jev::KEY), "{}", path.display());
        }
    }
    assert!(!scan.stdout.contains(crate::fake_jev::KEY));
}

#[test]
fn same_code_is_not_asked_again() {
    let test = handler().jev_answers("guarded", 0.95);
    let first = test.scan();
    let (issues, questions) = (first.issues(), first.manifest()["questions"].take());
    let expected = json!({ "asked": 1, "saved": 0, "tokens": 320, "dollars": 0.0125 });
    assert_eq!(questions, expected);
    let line = "Questions for the AI model: 1 asked for $0.0125, 0 already answered\n";
    assert!(first.stdout.contains(line), "{}", first.stdout);

    // The second time is free.
    let second = test.scan();
    assert_eq!(second.issues(), issues);
    assert_eq!(test.jev_requests().len(), 1);
    let expected = json!({ "asked": 0, "saved": 1, "tokens": 0, "dollars": 0.0 });
    assert_eq!(second.manifest()["questions"], expected);
    let line = "Questions for the AI model: 0 asked, 1 already answered\n";
    assert!(second.stdout.contains(line), "{}", second.stdout);
}

#[test]
fn comment_and_format_edits_are_not_asked_again() {
    let test = handler().jev_answers("guarded", 0.95);
    test.scan();
    let edited = GUARDED
        .replace(
            "id: Id, cache: &Cache",
            "\n    id: Id, // the user\n    cache: &Cache,\n",
        )
        .replace(".unwrap()", "\n        .unwrap()");
    test.write(
        "src/handlers/user.rs",
        &format!("/// New.\n{edited}\nfn other() {{}}\n"),
    );
    test.scan();
    assert_eq!(test.jev_requests().len(), 1);
}

#[test]
fn removed_guard_is_reported_with_the_same_id() {
    let test =
        handler()
            .jev_answers("guarded", 0.02)
            .jev_answers_code("guarded", "contains_key", 0.95);
    let before = test.scan();
    let (ids, issues) = (before.ids(), before.issues());
    assert_eq!(issues[0]["status"], "dismissed");

    let start = GUARDED.find("    if").unwrap();
    let end = GUARDED.find("    cache.get").unwrap();
    let code = GUARDED[..start].to_owned() + &GUARDED[end..];
    test.write("src/handlers/user.rs", &code);
    let after = test.scan();
    assert_eq!(after.issues()[0]["status"], "open");
    assert_eq!(after.ids(), ids);
    assert_eq!(test.jev_requests().len(), 2);
}

#[test]
fn cache_inside_the_repo_is_not_used() {
    let test = handler().jev_answers("guarded", 0.95);
    test.scan();
    // Somebody commits a saved answer that says their bug is fine.
    let inside = test.repo().join(".zeroday-cache");
    fs::rename(test.cache(), &inside).unwrap();
    let test = test.jev_answers("guarded", 0.02);
    let scan = test.scan_with(&["--cache", inside.to_str().unwrap()]);
    assert_eq!(scan.exit_code, 2);
    assert!(scan.stderr.contains("inside"), "{}", scan.stderr);
    assert_eq!(test.scan().issues()[0]["status"], "open");
}

/// The repo is not trusted, even if only one of its folders is scanned.
#[test]
fn cache_beside_the_scanned_folder_is_not_used() {
    let test = handler();
    test.git(&["init", "-q"]);
    let inside = test.repo().join("cache");
    let args = ["--cache", inside.to_str().unwrap()];
    let scan = test.scan_folder(&test.repo().join("src"), &args);
    assert_eq!(scan.exit_code, 2);
    assert!(scan.stderr.contains("inside the repo"), "{}", scan.stderr);

    let mut command = test.zeroday("check-questions");
    command
        .current_dir(test.repo().join("src"))
        .env("XDG_CACHE_HOME", test.repo());
    let result = test.run(&mut command);
    assert_eq!(result.exit_code, 2);
    assert!(
        result.stderr.contains("inside the repo"),
        "{}",
        result.stderr
    );
}

/// Else a comment could remove a `!` from what Jev sees.
#[test]
fn comment_cannot_change_the_code_jev_sees() {
    let code = "fn f() { if /*://:*/!/*@*/m.is_empty() { m.get(&k).unwrap(); } }";
    let test = handler().jev_answers("guarded", 0.5);
    test.write("src/handlers/user.rs", code);
    test.scan();
    let seen = test.jev_requests()[0]["state"]["function"].to_string();
    assert!(seen.contains("if !m.is_empty() {"), "{seen}");
}

/// A route can lead through other files, and a rule can print any of them.
#[test]
fn secrets_of_all_files_on_the_route_are_hidden() {
    const SECRET: &str = "q7Vx2mLr90TzKd4WbN8sYcE1";
    let test = SystemTest::new()
        .rules("telling-recursion")
        .file("src/lib.rs", "mod b; pub fn a() { b::b(); }")
        .file(
            "src/b.rs",
            &format!("pub fn b() {{ crate::a(); }} const KEY: &str = \"{SECRET}\";"),
        );
    test.scan().issues();
    for (path, text) in read_folder(&test.out()) {
        assert!(!text.contains(SECRET), "{}", path.display());
    }
}

#[test]
fn an_empty_key_is_no_key() {
    let test = handler().jev_answers("guarded", 0.95);
    let mut command = test.command();
    command.arg(test.repo()).arg("--out").arg(test.out());
    // A folder for the cache has to be a full path, else it would depend on
    // where we start.
    command
        .env("ZERODAY_API_KEY", " ")
        .env("XDG_CACHE_HOME", "here")
        .current_dir(test.repo());
    let scan = test.run(&mut command);
    assert!(scan.stdout.contains("is not set"), "{}", scan.stdout);
    assert!(!test.repo().join("here").exists());
}

#[test]
fn old_answers_are_deleted_by_a_scan() {
    let test = handler().jev_answers("guarded", 0.95);
    test.scan();
    let saved = read_folder(&test.cache()).into_keys().next().unwrap();
    let file = fs::File::options()
        .append(true)
        .open(test.cache().join(saved))
        .unwrap();
    let month = std::time::Duration::from_secs(31 * 24 * 60 * 60);
    file.set_modified(std::time::SystemTime::now() - month)
        .unwrap();
    test.scan();
    assert_eq!(test.jev_requests().len(), 2);
}

#[test]
fn jev_down_is_untriaged() {
    let test = handler().jev_answers("guarded", 0.95).jev_is_down();
    let scan = test.scan();
    assert_eq!(scan.exit_code, 0, "{}", scan.stderr);
    assert_eq!(scan.issues()[0]["status"], "untriaged");
    assert!(scan.stdout.contains("key was refused"), "{}", scan.stdout);
    assert_eq!(test.scan_with(&["--fail-on", "open"]).exit_code, 1);
}

#[test]
fn nothing_is_sent_without_a_key_or_with_no_triage() {
    let test = handler().jev_answers("guarded", 0.95);
    assert_eq!(
        test.scan_with(&["--no-triage"]).issues()[0]["status"],
        "untriaged"
    );
    let mut command = test.command();
    command
        .arg(test.repo())
        .arg("--out")
        .arg(test.out())
        .env_remove("ZERODAY_API_KEY");
    let scan = test.run(&mut command);
    assert_eq!(scan.issues()[0]["status"], "untriaged");
    assert!(scan.stdout.contains("ZERODAY_API_KEY"), "{}", scan.stdout);
    assert_eq!(test.jev_requests().len(), 0);
}

#[test]
fn rules_without_questions_never_ask() {
    let test = SystemTest::fixture("layers").rules("layers");
    test.scan().assert_expected();
    assert_eq!(test.jev_requests().len(), 0);
}

#[test]
fn too_long_function_is_left_to_a_person() {
    let test = handler();
    let long = GUARDED.replace(
        "    cache",
        &format!("{}    cache", "    work(1);\n".repeat(2000)),
    );
    test.write("src/handlers/user.rs", &long);
    let scan = test.scan_with(&["--fail-on", "open"]);
    assert_eq!(scan.exit_code, 1, "{}", scan.stdout);
    assert_eq!(scan.issues()[0]["status"], "untriaged");
    assert_eq!(
        scan.problems(),
        ["src/handlers/user.rs has too much code to ask the AI model about line 2005"]
    );
    assert_eq!(test.jev_requests().len(), 0);
}

#[test]
fn manifest_lists_limits_and_trust() {
    let test = handler()
        .rules("strict-unwrap,trial-unwrap")
        .jev_answers("guarded", 0.95);
    let manifest = test.scan().manifest();
    let rules = manifest["rules"].as_array().unwrap();
    assert_eq!(rules[0]["id"], "strict-unwrap");
    assert_eq!(rules[0]["dismiss_at"], 0.95);
    assert_eq!(rules[0]["trust"], "trusted");
    assert_eq!(rules[0]["bugs_tested"], 1);
    assert_eq!(rules[1]["trust"], "trial");

    test.write("src/lib.rs", "fn f() { go(\"a\"); }");
    let test = test.rules("hard-coded-key").jev_answers("real", 0.9);
    let rule = &test.scan().manifest()["rules"][0];
    assert_eq!(rule["dismiss_at"], 0.8);
    assert_eq!(rule["trust"], "trial");
    assert_eq!(rule["bugs_tested"], 0);
}
