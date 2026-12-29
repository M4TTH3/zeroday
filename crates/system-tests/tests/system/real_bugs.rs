//! Small versions of the bugs in `bench/bugs.json`, from before and after the fix. The
//! real projects are too large to scan them all the time. We wrote these ourselves, with
//! the same mistake, and with the files at the same place so that the same rules fit.

use crate::support::SystemTest;

const BUILT_IN: &str =
    "sql-injection,path-traversal,command-injection,request-forgery,archive-path";

/// One version, with the built in rules, and the rule for the project if there is one. The
/// fake Jev says that everything is a real bug.
fn version(name: &str, own_rule: &str) -> SystemTest {
    println!("{name}");
    SystemTest::fixture(&format!("real_bugs/{name}"))
        .rules(format!("{BUILT_IN}{own_rule}").leak())
        .jev_answers("fixed_list", 0.02)
        .jev_answers("stays_inside", 0.02)
        .jev_answers("in_shell", 0.98)
        .jev_answers("is_fixed", 0.02)
}

fn is_found(name: &str, own_rule: &str) {
    version(name, own_rule).scan().assert_expected();
}

fn is_quiet(name: &str, own_rule: &str) {
    version(name, own_rule).scan().assert_quiet();
}

#[test]
fn built_in_rules_find_these() {
    for name in ["atomic", "lemmy"] {
        is_found(&format!("{name}/before"), "");
        is_quiet(&format!("{name}/after"), "");
    }
}

/// They do not know that the new check makes it safe.
#[test]
fn built_in_rules_still_report_these_after_the_fix() {
    for name in ["mistralrs", "sevenz", "uv", "zip"] {
        is_found(&format!("{name}/before"), "");
        is_found(&format!("{name}/after"), "");
    }
}

#[test]
fn only_a_rule_for_the_project_finds_these() {
    for name in [
        "coreutils",
        "crw",
        "fallow",
        "matrix",
        "mise",
        "prompty",
        "rmcp",
        "surrealdb",
    ] {
        let own_rule = format!(",{name}");
        is_found(&format!("{name}/before"), &own_rule);
        is_quiet(&format!("{name}/after"), &own_rule);
    }
}

/// The rules must know more than the exact lines of the bug.
#[test]
fn rules_for_a_project_find_the_same_mistake_in_other_words() {
    let shell = "settings.toml";
    let resolve = "runtime/rust/prompty/src/loader/resolve.rs";
    let auth = "crates/rmcp/src/transport/auth.rs";
    let http = "surrealdb/core/src/http/mod.rs";
    for (name, file, from, to) in [
        ("mise/before", shell, "env = ", "docs = \"See\"\nenv = "),
        (
            "mise/after",
            shell,
            "global_only = true",
            "global_only = false",
        ),
        ("mise/after", shell, "global_only = true", "optional = true"),
        ("prompty/before", resolve, "read_to_string", "read"),
        (
            "prompty/after",
            resolve,
            "path.starts_with(root)",
            "root.exists()",
        ),
        ("prompty/after", resolve, ".canonicalize()?", ""),
        ("rmcp/after", auth, "url(base, &url)", "url(&url, base)"),
        (
            "surrealdb/after",
            http,
            "url.port_or_known_default()",
            "None",
        ),
    ] {
        let rule = name.split('/').next().unwrap();
        let test = version(name, &format!(",{rule}"));
        let code = std::fs::read_to_string(test.repo().join(file)).unwrap();
        assert!(code.contains(from), "{name}: {from}");
        test.write(file, &code.replace(from, to));
        let found = test.scan().issues();
        assert!(found.iter().any(|issue| issue["rule"] == rule), "{to}");
    }
}

/// The mistake is in a list of commands, and no rule knows what each of them can do.
#[test]
fn nothing_finds_this() {
    is_quiet("codewhale/before", "");
    is_quiet("codewhale/after", "");
}
