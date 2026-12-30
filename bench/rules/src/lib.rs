//! One rule for each project of the benchmark that needs its own. Each says what the
//! fix of a bug taught us, so that nobody makes the same mistake again. Its name is the
//! one of the project in `bugs.json`.

mod team;

pub use team::team;
use zeroday::plugins;
use zeroday::rules::{Adjust, Decision};
use zeroday::sdk::{
    Code, Findings, Kind, Plugin, ProjectCx, Taint, call, method, parse_to_number, public_inputs,
};

/// All of them.
pub fn all() -> Vec<Box<dyn Plugin>> {
    plugins![
        // Every query goes through one function in there.
        CallersInSql.except_in("crates/matrix-sdk-sqlite/src/utils.rs"),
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
        ShellSetting,
        Decision::new(
            "prompty",
            "resolve the path first, to check that it stays in the folder",
        )
        .no_call_without("read_to_string", "canonicalize")
        .no_call_without("read_to_string", "starts_with")
        .no_call_without("std::fs::read", "starts_with")
        .in_files("runtime/rust/prompty/src/loader"),
        Decision::new(
            "surrealdb",
            "add the port of the address, or a setting that forbids a port does nothing",
        )
        .no_call_without("matches", "port_or_known_default")
        .in_files("surrealdb/core/src/http/mod.rs"),
        HeaderAddress.in_files("crates/rmcp/src/transport/auth.rs"),
    ]
}

/// The database code is a library, so what a caller passes in is not safe either.
struct CallersInSql;

impl Plugin for CallersInSql {
    fn id(&self) -> &'static str {
        "matrix"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let sql = Taint::new()
            .source(public_inputs())
            .sink(method("prepare").arg(0))
            .cleaned_by(parse_to_number());
        for route in cx.taint(sql) {
            out.report_route(&route, "pass the value as a parameter of the query");
        }
    }
}

const SAME_ORIGIN: &str =
    "crate::transport::auth::AuthorizationManager::is_same_origin_resource_metadata_url";

/// A server can put any address into its `WWW-Authenticate` header. This does not look at
/// redirects, which the fix also checks.
struct HeaderAddress;

impl Plugin for HeaderAddress {
    fn id(&self) -> &'static str {
        "rmcp"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let addresses = Taint::new()
            .source(method("get_all"))
            .sink(method("uri").arg(0))
            .trusted_check(call(SAME_ORIGIN).arg(1));
        for route in cx.taint(addresses) {
            out.report_route(&route, "check the address that the server named");
        }
    }
}

/// The file of a project can have settings too, so a file that someone sends you must not
/// say which shell runs its tasks.
struct ShellSetting;

impl Plugin for ShellSetting {
    fn id(&self) -> &'static str {
        "mise"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        // Up to the next setting.
        let setting = r"(?m)^\[\w+_shell_args\].*\n([^\[\n].*\n|\n)*";
        for hit in cx.find_text("**/settings.toml", setting) {
            if !hit.text().contains("\nglobal_only = true\n") {
                let message = "a project must not choose the shell, so add `global_only = true`";
                out.report(hit, message);
            }
        }
    }
}

/// Like [`Decision::no_call_without`], for code that is not a call. The other call can be
/// anywhere in the function, or in what it calls.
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
            let is_safe = |function: Code| function.reaches(self.calls);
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
