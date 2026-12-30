//! Checks that the programs are real Rust. This takes minutes, so it only runs by hand, after
//! a change in `frames.rs` or `seeds.rs`:
//! `cargo test -p zeroday-flow --test rewrites -- --ignored`

use std::fs;
use std::path::Path;
use std::process::Command;

use crate::programs::{self, Program};

/// The little that the programs need of other packages.
const STUBS: [(&str, &str); 3] = [
    ("axum", "pub mod extract { pub struct Query<T>(pub T); }"),
    ("sqlx", "pub fn query(_: &str) {}"),
    ("tokio", include_str!("tokio_stub.rs")),
];

/// How many programs `rustc` gets at once. With more, it needs a lot of memory.
const AT_ONCE: usize = 1_000;

/// Compiles the code of a package without a `main`, and gives the errors.
fn compile(folder: &Path, name: &str, code: &str) -> String {
    let file = folder.join(format!("{name}.rs"));
    fs::write(&file, code).unwrap();
    let mut rustc = Command::new("rustc");
    rustc.args(["--edition=2024", "--crate-type=lib", "--emit=metadata"]);
    rustc.args([
        "--cap-lints=allow",
        "--error-format=short",
        "--crate-name",
        name,
    ]);
    rustc.arg("-L").arg(folder).arg("--out-dir").arg(folder);
    if name == "programs" {
        STUBS.iter().for_each(|(stub, _)| {
            rustc.args(["--extern", stub]);
        });
    }
    let output = rustc.arg(&file).output().unwrap();
    match output.status.success() {
        true => String::new(),
        false => String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

#[test]
#[ignore = "takes minutes"]
fn each_program_is_real_rust() {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("rewrites");
    fs::create_dir_all(&folder).unwrap();
    for (name, code) in STUBS {
        assert_eq!(compile(&folder, name, code), "", "{name}");
    }
    let mut all = programs::with_one();
    all.extend(programs::with_several(crate::SEVERAL));
    for programs in all.chunks(AT_ONCE) {
        let write = |(number, program): (usize, &Program)| {
            let rewrites = program.rewrites.join(" + ");
            let name = program.seed.name;
            format!(
                "// {name} with {rewrites}\nmod p{number} {{ {} }}\n",
                program.code
            )
        };
        let code: String = programs.iter().enumerate().map(write).collect();
        let errors = compile(&folder, "programs", &code);
        assert!(
            errors.is_empty(),
            "{errors}\n{}",
            around_errors(&code, &errors)
        );
    }
}

/// The code of the first errors, with the line that says which program it is.
fn around_errors(code: &str, errors: &str) -> String {
    let lines: Vec<&str> = code.lines().collect();
    let number = |error: &str| error.split(':').nth(1)?.parse::<usize>().ok();
    let around = errors.lines().filter_map(number).take(5).map(|line| {
        let above = &lines[..line.min(lines.len())];
        let start = above.iter().rposition(|line| line.starts_with("// "));
        format!(
            "{}\n    {}\n",
            lines[start.unwrap_or(0)],
            above.last().unwrap_or(&"")
        )
    });
    around.collect()
}
