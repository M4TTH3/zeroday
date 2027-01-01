//! The folder that clients copy into their repo.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::support::{SystemTest, copy_folder};

/// What the next release is called.
const TAG: &str = concat!("v", env!("CARGO_PKG_VERSION"));

#[test]
fn template_works_in_a_repo_with_its_own_settings() {
    let test = SystemTest::new()
        .file("Cargo.toml", "[workspace]\nmembers = [\"app\"]\n")
        .file(".cargo/config.toml", "[build]\ntarget-dir = \"built\"\n")
        .file("app/Cargo.toml", "[package]\nname = \"app\"\n")
        .file(
            "app/src/lib.rs",
            "pub fn stop() {\n    std::process::exit(1) // expect: no-exit\n}\n",
        );
    let zeroday = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let client = test.repo().join("zeroday");
    copy_folder(&zeroday.join("template"), &client);
    let manifest = std::fs::read_to_string(client.join("Cargo.toml")).unwrap();
    // Test this code, and not what is on GitHub.
    let path = zeroday.join("crates/zeroday").canonicalize().unwrap();
    let changed = manifest.replace(
        &format!("git = \"https://github.com/M4TTH3/zeroday\", tag = \"{TAG}\""),
        &format!("path = {path:?}"),
    );
    assert_ne!(manifest, changed, "the template needs the tag {TAG}");
    test.write("zeroday/Cargo.toml", &changed);

    let cargo = |command: &str| {
        let mut cargo = Command::new(std::env::var_os("CARGO").unwrap());
        cargo
            .args([command, "--quiet", "--offline"])
            .args(["--manifest-path", "zeroday/Cargo.toml"])
            // Kept between runs, or every test run would build it all again.
            .env("CARGO_TARGET_DIR", zeroday.join("target/template"))
            .env("CARGO_PROFILE_DEV_DEBUG", "none")
            .current_dir(test.repo());
        cargo
    };
    let tests = cargo("test").output().unwrap();
    let errors = String::from_utf8_lossy(&tests.stderr);
    assert!(tests.status.success(), "{errors}");

    let mut scan = cargo("run");
    scan.args(["--", "scan", ".", "--out"]).arg(test.out());
    test.run(&mut scan).assert_expected();
}

#[test]
fn the_docs_use_the_newest_release() {
    for path in [
        "README.md",
        "docs/ci.md",
        "docs/results.md",
        "docs/rules.md",
        "template/README.md",
    ] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(path);
        let text = std::fs::read_to_string(&path).unwrap();
        let after = |start| text.split(start).skip(1);
        let tags = after("zeroday@")
            .chain(after("--tag "))
            .chain(after("--branch "))
            .chain(after("the docs of `"))
            .chain(after("zeroday/tree/"));
        let tags: Vec<&str> = tags
            .filter_map(|text| text.split(['`', '/', ' ', '\n']).next())
            .collect();
        assert!(!tags.is_empty(), "{path:?} has no tag");
        assert!(
            tags.iter().all(|tag| *tag == TAG),
            "{path:?} has {tags:?}, not {TAG}"
        );
    }
}

/// Rust says nothing about a file next to `main.rs` that no `mod` names, and its tests would
/// never run.
#[test]
fn every_test_file_is_part_of_a_program() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let inside = |folder: &Path| -> Vec<PathBuf> {
        let entries = std::fs::read_dir(folder).into_iter().flatten();
        entries.map(|entry| entry.unwrap().path()).collect()
    };
    let folders = inside(&crates).into_iter();
    let programs = folders.flat_map(|folder| inside(&folder.join("tests")));
    let programs: Vec<PathBuf> = programs
        .filter(|folder| folder.join("main.rs").exists())
        .collect();
    assert!(programs.len() > 3, "only {programs:?}");
    for program in programs {
        let main = std::fs::read_to_string(program.join("main.rs")).unwrap();
        for file in inside(&program) {
            let name = file.file_stem().unwrap().to_str().unwrap();
            let is_named = main.lines().any(|line| line == format!("mod {name};"));
            assert!(is_named || name == "main", "{file:?} is not in main.rs");
        }
    }
}
