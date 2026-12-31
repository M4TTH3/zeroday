//! Checks what a rule sees of code that is not in every build.

mod support;

use support::{answers, run_once};
use zeroday::sdk::{Certainty, Code, Kind, ProjectCx};

/// Where every clear call of a function with `#[deprecated]` is.
fn deprecated(files: &[(&str, &str)]) -> Vec<String> {
    let findings = run_once(files, |cx, out| {
        let mut functions = cx.functions();
        let is_old = |code: &Code| code.name() == "deprecated";
        functions.retain(|function| function.attributes().iter().any(is_old));
        for function in functions {
            for call in function.possible_callers() {
                if call.goes_to(function) > Some(Certainty::SameName) {
                    assert!(call.definitions().contains(&function));
                    out.report(call, "is deprecated");
                }
            }
        }
    });
    let shown = findings.iter().map(|found| found.function());
    shown.map(str::to_owned).collect()
}

#[test]
fn a_call_only_goes_to_functions_of_its_build() {
    let make = "#[cfg(feature = \"new\")] pub fn make() {}
        #[cfg(not(feature = \"new\"))] #[deprecated] pub fn make() {}
        #[cfg(feature = \"new\")] pub fn new() { make(); }
        #[cfg(not(feature = \"new\"))] pub fn old() { make(); }
        pub fn both() { make(); }";
    assert_eq!(deprecated(&[("src/lib.rs", make)]), ["old", "both"]);

    let import =
        "pub mod ours; #[cfg(not(other))] pub use ours::*; #[cfg(other)] pub use other_sys::*;
        #[cfg(other)] pub fn theirs() { crate::send(); }
        #[cfg(not(other))] pub fn own() { crate::send(); }";
    let files = [
        ("src/lib.rs", import),
        ("src/ours.rs", "#[deprecated] pub fn send() {}"),
    ];
    assert_eq!(deprecated(&files), ["own"]);
}

#[test]
fn a_name_only_leads_to_definitions_of_its_build() {
    let code = "#[cfg(unix)] pub fn make() {}\n#[cfg(windows)] pub fn make() {}
        #[cfg(unix)] pub struct Id;\n#[cfg(windows)] pub struct Id;
        #[cfg(windows)] pub fn f(id: Id) { make(); }";
    let ask = |cx: &ProjectCx| {
        let is_it = |code: Code| {
            let is_name = matches!(code.kind(), Kind::Call { .. } | Kind::NamedType { .. });
            is_name && matches!(code.name(), "make" | "Id")
        };
        let lines = |code: Code| {
            let lines = code.definitions().into_iter().map(Code::line);
            format!("{} {:?}", code.name(), lines.collect::<Vec<_>>())
        };
        cx.find(is_it).into_iter().map(lines).collect()
    };
    assert_eq!(answers(code, ask), ["Id [4]", "make [2]"]);
}

#[test]
fn a_rule_can_ask_if_two_pieces_are_ever_together() {
    for (code, expected) in [
        (
            "#[cfg(unix)] const NULL: &str = \"a\"; #[cfg(windows)] const NULL: &str = \"b\";",
            "Some(false)",
        ),
        (
            "#[cfg(unix)] const NULL: &str = \"a\"; #[cfg(feature = \"x\")] const NUL: &str = \"b\";",
            "Some(true)",
        ),
        (
            "cfg_net! { const NULL: &str = \"a\"; } const NUL: &str = \"b\";",
            "None",
        ),
    ] {
        let ask = |cx: &ProjectCx| {
            let all = cx.find(|code| matches!(code.kind(), Kind::Global { .. }));
            vec![format!("{:?}", all[0].is_built_with(all[1]))]
        };
        assert_eq!(answers(code, ask), [expected], "{code}");
    }
}

/// In the build with `lib`, `send` is the one of the library, and in the other one it is `other`.
#[test]
fn an_import_never_leads_to_code_of_another_build() {
    let code = "pub mod all { #[cfg(lib)] pub use lib::*; #[cfg(not(lib))] pub use self::own::*;
            #[cfg(not(lib))] mod own { pub fn send() {} pub fn other() {} } }
        #[cfg(lib)] use all::send; #[cfg(not(lib))] use all::other as send;
        pub fn f() { send(); }";
    let ask = |cx: &ProjectCx| {
        let calls = cx.calls("send").into_iter();
        let targets = calls.flat_map(Code::possible_targets);
        targets.map(|to| to.name().to_owned()).collect()
    };
    assert_eq!(answers(code, ask), ["other"]);
}
