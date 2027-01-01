//! What we decided about the code of zeroday, checked by zeroday itself.
//!
//! `cargo test` runs this too. If a decision is wrong, change it here.

mod exceptions;
mod library_names;
mod prose;
mod tree_shapes;

use zeroday::plugins;
use zeroday::rules::Decision;

/// The crates that make up the program. The system tests are full of bad code.
const OURS: &str = "crates/zeroday*";
const PROGRAM: &str = "crates/zeroday";
const AST: &str = "crates/zeroday-ast";
const FLOW: &str = "crates/zeroday-flow";
const RUST: &str = "crates/zeroday-rust";
const SCIP: &str = "crates/zeroday-scip";
const SDK: &str = "crates/zeroday-sdk";
const LIBRARIES: &str = "crates/zeroday-libraries";

fn main() -> std::process::ExitCode {
    zeroday::run(plugins![
        // What each part may know.
        Decision::new(
            "one-parser",
            "only zeroday-rust may know the parser, or we could not add other languages",
        )
        .no_use("tree_sitter")
        .no_use("tree_sitter_rust")
        .in_files(OURS)
        .except_in(RUST),
        Decision::new(
            "rules-use-the-sdk",
            "of our own crates, only use zeroday_sdk, like the rules of other people",
        )
        // The SDK passes on names from these, so only look for the text. Rules can share code
        // with `super::`.
        .no_text("(use crate|zeroday_(ast|flow|libraries|rust|triage))::")
        .in_files("crates/zeroday/src/rules"),
        Decision::new(
            "scan-in-order",
            "a module may only use those after it: cli, settings, fix, check, questions, outline, inner, output, sarif, compare, sample, scan, group, ignore, issue, engine, load, libraries, crash, packages, index, files, git, source, problem, rule, seen",
        )
        .layers([
            "crate::cli",
            "crate::settings",
            "crate::fix",
            "crate::check",
            "crate::questions",
            "crate::outline",
            "crate::inner",
            "crate::output",
            "crate::sarif",
            "crate::compare",
            "crate::sample",
            "crate::scan",
            "crate::group",
            "crate::ignore",
            "crate::issue",
            "crate::engine",
            "crate::load",
            "crate::libraries",
            "crate::crash",
            "crate::packages",
            "crate::index",
            "crate::files",
            "crate::git",
            "crate::source",
            "crate::problem",
            "crate::rule",
            "crate::seen",
        ])
        .in_files(PROGRAM),
        Decision::new(
            "flow-in-order",
            "a module may only use those after it: run, inner_text, follow, constants, mistakes, site, yours, picked, outgoing, pattern, build, fixed, shown, walk, letters, ways, route, origins, clients, taint, marks, graph, fields, functions, shared, foreign, lent, library",
        )
        .layers([
            "zeroday_flow::run",
            "zeroday_flow::inner_text",
            "zeroday_flow::follow",
            "zeroday_flow::constants",
            "zeroday_flow::mistakes",
            "zeroday_flow::site",
            "zeroday_flow::yours",
            "zeroday_flow::picked",
            "zeroday_flow::outgoing",
            "zeroday_flow::pattern",
            "zeroday_flow::build",
            "zeroday_flow::fixed",
            "zeroday_flow::shown",
            "zeroday_flow::walk",
            "zeroday_flow::letters",
            "zeroday_flow::ways",
            "zeroday_flow::route",
            "zeroday_flow::origins",
            "zeroday_flow::clients",
            "zeroday_flow::taint",
            "zeroday_flow::marks",
            "zeroday_flow::graph",
            "zeroday_flow::fields",
            "zeroday_flow::functions",
            "zeroday_flow::shared",
            "zeroday_flow::foreign",
            "zeroday_flow::lent",
            "zeroday_flow::library",
            // `filled` and `follow` need each other, and so do `numbers` and `taint`, and
            // `for_nothing` and `mistakes`. So the first of each pair has no place here.
        ]),
        Decision::new(
            "web-in-order",
            "a module may only use those after it: behind, endpoints, outside, routers, chains, visitors, handlers, warp, addresses, own_routes, names",
        )
        .layers([
            "zeroday_libraries::rust::web::behind",
            "zeroday_libraries::rust::web::endpoints",
            "zeroday_libraries::rust::web::outside",
            "zeroday_libraries::rust::web::routers",
            "zeroday_libraries::rust::web::chains",
            "zeroday_libraries::rust::web::visitors",
            "zeroday_libraries::rust::web::handlers",
            "zeroday_libraries::rust::web::warp",
            "zeroday_libraries::rust::web::addresses",
            "zeroday_libraries::rust::web::own_routes",
            "zeroday_libraries::rust::web::names",
        ]),
        Decision::new(
            "no-circles",
            "no circular dependencies in the program. Move what both need into a third module",
        )
        .no_module_loops("zeroday"),
        // One place for each contact with the outside.
        Decision::new(
            "pure-core",
            "no files, network, programs or environment variables here. The crate zeroday passes in the text",
        )
        .no_use("std::fs")
        .no_use("std::net")
        .no_use("std::process")
        .no_use("std::env")
        .in_files(AST)
        .in_files(FLOW)
        .in_files(RUST)
        .in_files(SCIP)
        .in_files(SDK)
        .in_files(LIBRARIES),
        Decision::new(
            "engine-knows-no-library",
            "what a library does belongs in a file of zeroday-libraries. The engine gets those with the project",
        )
        .no_use("zeroday_libraries")
        .in_files(AST)
        .in_files(FLOW)
        .in_files(RUST)
        .in_files(SDK),
        library_names::NoLibraryNames::in_files(&[AST, FLOW]),
        tree_shapes::NoTreeShapes::in_files(FLOW),
        Decision::new(
            "one-way-out",
            "only jev.rs may use the network, so it is easy to see what leaves the computer",
        )
        .no_use("ureq")
        .no_use("std::net")
        .in_files(OURS)
        .except_in("crates/zeroday-triage/src/jev.rs"),
        Decision::new(
            "one-way-to-run",
            "run programs in git.rs, which limits what they can do",
        )
        .no_call("std::process::Command::new")
        .in_files(OURS)
        .except_in("crates/zeroday/src/git.rs"),
        Decision::new(
            "one-way-to-the-disk",
            "read the scanned folder with files.rs or git.rs, which never leave it",
        )
        .no_use("std::fs")
        .in_files(OURS)
        .except_in("crates/zeroday/src/files.rs")
        // These two write, and only in their own folder.
        .except_in("crates/zeroday/src/output.rs")
        .except_in("crates/zeroday-triage/src/cache.rs"),
        Decision::new("one-place-for-settings", "read settings in settings.rs")
            .no_call("std::env::var")
            .no_call("std::env::var_os")
            .no_call("std::env::vars")
            .no_call("std::env::vars_os")
            .no_call("std::env::home_dir")
            .in_files(OURS)
            .except_in("crates/zeroday/src/settings.rs")
            // Removes the settings of git before it starts it.
            .except_in("crates/zeroday/src/git.rs")
            // Never scans the home folder by mistake.
            .except_in("crates/zeroday/src/files.rs"),
        Decision::new("one-place-to-print", "only cli.rs may print")
            .no_call("print!")
            .no_call("println!")
            .no_call("eprint!")
            .no_call("eprintln!")
            .no_call("dbg!")
            .no_call("std::io::stdout")
            .no_call("std::io::stderr")
            .in_files(OURS)
            .except_in("crates/zeroday/src/cli.rs"),
        // How the code is written.
        Decision::new(
            "no-rayon-while-rules-wait",
            "do not use rayon here. A rule that waits for this could end up waiting for itself",
        )
        .no_use("rayon")
        .in_files(SDK)
        .in_files("crates/zeroday-ast/src/{calls/leads,hidden,passed_on}.rs"),
        Decision::new("no-exit", "return an error, so that files are cleaned up")
            .no_call("std::process::exit")
            .no_call("std::process::abort")
            .in_files(OURS),
        Decision::new("no-unwrap", "use expect, and say why it cannot fail")
            .no_call("unwrap")
            .in_files(OURS),
        Decision::new(
            "no-recursion",
            "use a loop. Only code that walks through a tree may call itself, up to a limit",
        )
        .no_recursion()
        .in_files(OURS)
        .except_in("crates/zeroday-ast/src/{exports,names,tree,types,types/wanted}.rs")
        .except_in("crates/zeroday-flow/src/{foreign,letters,library}.rs")
        .except_in("crates/zeroday-flow/src/build/*.rs")
        .except_in("crates/zeroday-libraries/src/rust/web/warp.rs")
        .except_in("crates/zeroday-rust/src/{macros,select,translate}.rs")
        .except_in("crates/zeroday-rust/src/{steps,steps/*}.rs"),
        Decision::new("short-functions", "a function can have 100 lines, so split it")
            .max_function_lines(100)
            .in_files(OURS)
            // These have long lists, such as a case for each kind of code.
            .except_in("crates/zeroday-libraries/src/rust/{*,std/*}.rs")
            .except_in("crates/zeroday/src/rules/{path,sql}.rs")
            .except_in("crates/zeroday-ast/src/names.rs")
            .except_in("crates/zeroday-flow/src/library.rs")
            .except_in("crates/zeroday-rust/src/translate.rs"),
        Decision::new("no-long-dashes", "use a comma or a new sentence")
            .no_text("[\u{2013}\u{2014}]")
            .in_files("**/*.md")
            .in_files("**/*.rs"),
        prose::NoSemicolons,
    ])
}
