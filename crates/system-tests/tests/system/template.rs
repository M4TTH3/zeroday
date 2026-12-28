//! The folder that clients copy into their repo.

use std::path::Path;
use std::process::Command;

use crate::support::{SystemTest, copy_folder};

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
    let path = zeroday.join("crates/zeroday").canonicalize().unwrap();
    let changed = manifest.replace("../../zeroday/crates/zeroday", path.to_str().unwrap());
    assert_ne!(manifest, changed);
    test.write("zeroday/Cargo.toml", &changed);

    let cargo = |command: &str| {
        let mut cargo = Command::new(std::env::var_os("CARGO").unwrap());
        cargo
            .args([command, "--quiet", "--offline"])
            .args(["--manifest-path", "zeroday/Cargo.toml"])
            // Kept between runs, or every test run would build it all again.
            .env("CARGO_TARGET_DIR", zeroday.join("target/template"))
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
