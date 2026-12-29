//! One rule for each project of the benchmark that needs its own. Each says what the
//! fix of a bug taught us, so that nobody makes the same mistake again. Its name is the
//! one of the project in `bugs.json`.

use zeroday::plugins;
use zeroday::rules::Decision;
use zeroday::sdk::{Code, Findings, Kind, Plugin, ProjectCx};

fn main() -> std::process::ExitCode {
    zeroday::run(plugins![
        Decision::new(
            "fallow",
            "`.*` also matches `..`, so give the pattern to disk_glob_pattern first",
        )
        .no_call_without("glob::glob", "disk_glob_pattern"),
        Without {
            id: "crw",
            message: "the browser follows redirects, so check every address that it asks for",
            does: opens_page,
            calls: "validate_safe_host_resolved",
        },
        Without {
            id: "coreutils",
            message: "`/../` is the root too, so resolve a path before you compare it",
            does: compares_with_root,
            calls: "canonicalize",
        },
    ])
}

/// Like [`Decision::no_call_without`], for code that is not a call.
struct Without {
    id: &'static str,
    message: &'static str,
    does: fn(Code) -> bool,
    calls: &'static str,
}

impl Plugin for Without {
    fn id(&self) -> &'static str {
        self.id
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        for code in cx.find(self.does) {
            let is_safe = |function| cx.reaches(function, self.calls);
            if !code.function().is_some_and(is_safe) {
                out.report(code, self.message);
            }
        }
    }
}

/// The command that tells the browser to open an address.
fn opens_page(code: Code) -> bool {
    code.text() == r#""Page.navigate""#
}

/// `path == Path::new("/")`
fn compares_with_root(code: Code) -> bool {
    let is_root = |part| code.at(part).text() == r#"Path::new("/")"#;
    match *code.kind() {
        Kind::Binary { left, right, .. } => is_root(left) || is_root(right),
        _ => false,
    }
}
