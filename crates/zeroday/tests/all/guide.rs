//! The instructions for AI agents have to name everything that a rule can ask.

use std::fs;
use std::path::PathBuf;

use zeroday::sdk::{Code, FileCx, Finding, Findings, Kind, Plugin};
use zeroday::{Check, check};

const GUIDE: &str = include_str!("../../../../template/.claude/skills/write-zeroday-rule/SKILL.md");

/// Hardly any rule needs these.
const LEFT_OUT: &[&str] = &[
    "checked_paths",
    "files",
    "library_macro",
    "note_unused",
    "note_unused_taint",
    "paths",
    "text_of",
];

/// Every file of the SDK, so that a new one cannot be forgotten here.
fn files() -> Vec<(String, String)> {
    let mut todo = vec![PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../zeroday-sdk/src"
    ))];
    let mut files = Vec::new();
    while let Some(path) = todo.pop() {
        if path.is_dir() {
            let all = fs::read_dir(path).unwrap();
            todo.extend(all.map(|entry| entry.unwrap().path()));
        } else {
            let name = format!("src/{}.rs", files.len());
            files.push((name, fs::read_to_string(path).unwrap()));
        }
    }
    files
}

/// Every public method of `Code`, `FileCx`, `ProjectCx` and `Endpoint`.
struct Questions;

impl Plugin for Questions {
    fn id(&self) -> &'static str {
        "questions"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        let is_ours = |code: Code| {
            let Some(Kind::Impl { target, .. }) = code.parent().map(Code::kind) else {
                return false;
            };
            let name = code.at(*target).name();
            matches!(name, "Code" | "FileCx" | "ProjectCx" | "Endpoint")
        };
        for function in cx.functions() {
            if function.is_public() && is_ours(function) {
                out.report(function, function.name());
            }
        }
    }
}

#[test]
fn the_guide_for_agents_names_every_question() {
    let add = |check: Check, (path, text): &(String, String)| check.file(path, text);
    let found = files().iter().fold(check(Questions), add).run();
    let mut names: Vec<&str> = found.iter().map(Finding::message).collect();
    names.sort_unstable();
    names.dedup();
    assert!(names.len() > 90, "{names:?}");

    let words: Vec<&str> = GUIDE
        .split(|letter: char| !letter.is_alphanumeric() && letter != '_')
        .collect();
    let (left_out, missing): (Vec<&str>, Vec<&str>) = names
        .into_iter()
        .filter(|name| !words.contains(name))
        .partition(|name| LEFT_OUT.contains(name));
    assert!(missing.is_empty(), "not in the guide: {missing:?}");
    assert_eq!(left_out, LEFT_OUT, "these are not left out any more");
}

/// Everything that a library file can say has to be in the guide and in the skill.
#[test]
fn the_guides_know_what_a_library_file_can_say() {
    const SKILL: &str =
        include_str!("../../../../template/.claude/skills/describe-a-library/SKILL.md");
    const DOCS: &str = include_str!("../../../../docs/rules.md");
    let sdk = include_str!("../../../zeroday-sdk/src/lib.rs");
    let list = sdk.split("pub use zeroday_ast::{").nth(1).unwrap();
    let names = list.split('}').next().unwrap().split(',').map(str::trim);
    let names: Vec<&str> = names.filter(|name| !name.is_empty()).collect();
    assert!(names.contains(&"passes_on"), "{names:?}");
    for name in names.into_iter().chain(["harmless_types"]) {
        // Nobody has to write the names of these types.
        if ["Adds", "Effect"].contains(&name) {
            continue;
        }
        assert!(SKILL.contains(name), "{name} is missing in the skill");
        assert!(DOCS.contains(name), "{name} is missing in docs/rules.md");
    }
}
