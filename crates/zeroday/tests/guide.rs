//! The instructions for AI agents have to name everything that a rule can ask.

use zeroday::check;
use zeroday::sdk::{Code, FileCx, Finding, Findings, Kind, Plugin};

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

const FILES: &[(&str, &str)] = &[
    (
        "src/about.rs",
        include_str!("../../zeroday-sdk/src/about.rs"),
    ),
    (
        "src/always.rs",
        include_str!("../../zeroday-sdk/src/always.rs"),
    ),
    ("src/code.rs", include_str!("../../zeroday-sdk/src/code.rs")),
    (
        "src/compared.rs",
        include_str!("../../zeroday-sdk/src/compared.rs"),
    ),
    (
        "src/context.rs",
        include_str!("../../zeroday-sdk/src/context.rs"),
    ),
    (
        "src/maximums.rs",
        include_str!("../../zeroday-sdk/src/maximums.rs"),
    ),
    (
        "src/number.rs",
        include_str!("../../zeroday-sdk/src/number.rs"),
    ),
    (
        "src/order.rs",
        include_str!("../../zeroday-sdk/src/order.rs"),
    ),
    (
        "src/parts.rs",
        include_str!("../../zeroday-sdk/src/parts.rs"),
    ),
    (
        "src/texts.rs",
        include_str!("../../zeroday-sdk/src/texts.rs"),
    ),
];

/// Every public method of `Code`, `FileCx` and `ProjectCx`.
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
            matches!(code.at(*target).name(), "Code" | "FileCx" | "ProjectCx")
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
    let add = |check: zeroday::Check, (path, text): &(&str, &str)| check.file(path, text);
    let found = FILES.iter().fold(check(Questions), add).run();
    let mut names: Vec<&str> = found.iter().map(Finding::message).collect();
    names.sort_unstable();
    names.dedup();
    assert!(names.len() > 60, "{names:?}");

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
