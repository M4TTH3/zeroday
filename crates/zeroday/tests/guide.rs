//! The instructions for AI agents have to name everything that a rule can ask.

use std::fs;
use std::path::PathBuf;

use zeroday::sdk::{Code, FileCx, Finding, Findings, Kind, Plugin};
use zeroday::{Check, check};

const GUIDE: &str = include_str!("../../../template/.claude/skills/write-zeroday-rule/SKILL.md");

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
