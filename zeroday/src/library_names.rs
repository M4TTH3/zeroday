use std::collections::HashSet;
use std::sync::LazyLock;

use zeroday::sdk::{Code, Findings, Kind, Plugin, ProjectCx, Scope};
use zeroday_ast::Libraries;

/// What a function of a library does belongs in a file of `zeroday-libraries`. This finds the
/// engine when it knows one by itself, as in `name == "fetch_all"` or `"sqlx::query"`.
pub struct NoLibraryNames {
    scope: Scope,
}

/// Where the engine still has such names. Each is a file, or a function or constant in one.
///
/// The rule does not find all of them:
///
/// - It sees functions and paths, and no types or packages such as `PgPool` or `tower`.
/// - It does not look at the SDK and the built in rules, which know web frameworks by name.
/// - `work_of` is here for `tokio`, but it also knows the `spawn` of `actix`. Nobody can describe the
///   one of another runtime.
const STILL_THERE: &[&str] = &[
    // Macros decide how the code in them runs.
    "calls.rs::macro_call",
    "calls.rs::note_late_calls",
    "ends.rs::is_select",
    "implicit.rs::implicit_calls",
    "implicit.rs::makes_a_text",
    "library.rs::joins",
    "library.rs::macro_",
    "life.rs::macro_keeps_it",
    "looking_macros.rs::only_looks",
    "types.rs::made_by_macro",
    // Attributes are no calls.
    "derived_from.rs::fields_with_from",
    "library.rs::is_only_a_note",
    // These go by a part of a name, so they also fit libraries that nobody described.
    "library.rs::COMMON_WORDS",
    "library.rs::gives_one_like_it",
    "library.rs::makes_a_statement",
    "library.rs::runs_a_statement",
    "library.rs::takes_a_command",
    "macro_words.rs::only_runs",
    // The same as something in the standard library, but async or from C.
    "forms.rs::limit_of",
    "ends.rs::ends",
    "futures.rs::listed",
    "futures.rs::waits",
    "life.rs::keeps_input",
    "std_io.rs",
    "std_types.rs::TASK",
    "std_types.rs::TASK_STOPPED",
    "std_types.rs::TOO_SLOW",
    "std_types.rs::made",
    "std_types.rs::of_lock",
    "std_types.rs::work_of",
    // Whoever asks these only has a name or a type, and no library files.
    "arc_swap.rs::is_guard",
    "same.rs::gives",
    // Traits that read numbers, whatever type has them.
    "readers.rs",
    // Methods of HTTP, such as `post`.
    "framework.rs::NAMED",
    // Looks for words in a whole file, and not for a call.
    "library.rs::gets_uploads",
    // These could be in a library file. Nobody moved them yet.
    "parts.rs::set_through_a_method",
    "foreign.rs::is_a_transaction",
    "life.rs::taken_by",
    "site.rs::encodes",
    "site.rs::known_method",
    "site.rs::library",
    "site.rs::runs_a_query_of_diesel",
    "site.rs::sinks",
    "std_types.rs::BLOCK_STOPPED",
    "std_types.rs::around_a_given_type",
    "std_types.rs::of_builder",
];

/// Names that Rust itself has too, or that everybody uses.
const ALSO_IN_RUST: &[&str] = &[
    "add",
    "bind",
    "builder",
    "call",
    "default",
    "file",
    "finish",
    "from_iter",
    "init",
    "key",
    "limit",
    "path",
    "peek_mut",
    "prefix",
    "status",
    "suffix",
    "u128",
    "u32",
    "u64",
    "update",
    "usize",
    "value",
];

/// The names of all functions that only libraries have.
static FUNCTIONS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    let names = |of_rust: bool| -> HashSet<&str> {
        let files = zeroday_libraries::rust().into_iter();
        let all = Libraries::new(files.filter(|file| (file.name == "std") == of_rust));
        let names = all.entries().iter().map(|entry| entry.name);
        names.map(|name| name.trim_end_matches('!')).collect()
    };
    let mut all = names(false);
    let of_rust = names(true);
    // A `*` stands for every name.
    all.retain(|name| !of_rust.contains(name) && !ALSO_IN_RUST.contains(name) && *name != "*");
    all
});

impl NoLibraryNames {
    /// For the files in these folders.
    pub fn in_files(folders: &[&'static str]) -> Self {
        let mut scope = Scope::default();
        for folder in folders {
            scope.add_only(folder);
        }
        NoLibraryNames { scope }
    }
}

impl Plugin for NoLibraryNames {
    fn id(&self) -> &'static str {
        "engine-names-no-library"
    }

    fn covers(&self, path: &str) -> bool {
        self.scope.has(path)
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let is_one = |code: Code| code.quoted().is_some_and(is_of_a_library) && !code.is_test();
        let mut used = HashSet::new();
        for text in cx.find(is_one) {
            if let Some(place) = STILL_THERE.iter().find(|place| is_in(text, place)) {
                used.insert(place);
            } else {
                let message = "say what this does in a file of zeroday-libraries, and ask for that";
                out.report(text, message);
            }
        }
        // An exception that nobody needs would hide the next one.
        for place in STILL_THERE.iter().filter(|place| !used.contains(place)) {
            cx.note_unused("STILL_THERE", place);
        }
        self.scope.note_unused(cx, false);
    }
}

/// Whether a text is the name of a function that only a library has, or a path into a library.
fn is_of_a_library(text: &str) -> bool {
    let Some((package, _)) = text.split_once("::") else {
        return FUNCTIONS.contains(text);
    };
    let is_path = |letter: char| letter.is_alphanumeric() || matches!(letter, '_' | ':');
    let is_ours = ["alloc", "core", "crate", "self", "std", "super"].contains(&package);
    package.starts_with(char::is_lowercase) && text.chars().all(is_path) && !is_ours
}

/// Whether some code is in a place such as `names.rs` or `names.rs::is_known`.
fn is_in(code: Code, place: &str) -> bool {
    let (file, name) = place.split_once("::").unwrap_or((place, ""));
    let is_file = code.file().rsplit('/').next() == Some(file);
    let around = code.around().find_map(|code| match *code.kind() {
        Kind::Function { name, .. } | Kind::Global { name, .. } => Some(code.text_of(name)),
        _ => None,
    });
    is_file && (name.is_empty() || around == Some(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use zeroday::check;

    fn rule() -> NoLibraryNames {
        NoLibraryNames::in_files(&["src"])
    }

    #[test]
    fn finds_names_of_libraries_and_not_of_rust() {
        let code = r#"
            const SINKS: &[&str] = &["sqlx::query", "std::fs::read"];
            fn runs(name: &str) -> bool { matches!(name, "fetch_all" | "map" | "path") }
            fn is_async(name: &str) -> bool { name.starts_with("tokio::") }
            fn is_any(name: &str) -> bool { name == "*" || name == "Arc::new" || name == "a::{b}" }
            #[test]
            fn works() { assert!(runs("fetch_all")); }"#;
        check(rule()).file("src/a.rs", code).finds(3);
        check(rule()).file("other/a.rs", code).finds(0);
    }

    #[test]
    fn an_exception_is_only_for_its_own_place() {
        let code = r#"
            fn joins(name: &str) -> bool { name == "try_join" }
            fn others(name: &str) -> bool { name == "try_join" }"#;
        check(rule()).file("src/library.rs", code).finds(1);
        check(rule()).file("src/my_library.rs", code).finds(2);
        check(rule()).file("src/std_io.rs", code).finds(0);
    }

    #[test]
    fn says_which_exceptions_nobody_needs() {
        let code = r#"fn joins(name: &str) -> bool { name == "try_join" }"#;
        let problems = check(rule()).file("src/library.rs", code).problems();
        let has = |place: &str| problems.iter().any(|problem| problem.contains(place));
        assert!(has("library.rs::macro_"), "{problems:#?}");
        assert!(!has("library.rs::joins"), "{problems:#?}");
    }
}
