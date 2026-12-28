//! Checks that the real program works. The full tests are in
//! `crates/system-tests`.

use std::fs;
use std::process::Command;

#[test]
fn finds_an_unwrap() {
    let folder = tempfile::tempdir().unwrap();
    fs::write(folder.path().join("a.rs"), "fn f() { x.unwrap(); }").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_zeroday"))
        .current_dir(&folder)
        .args(["scan", "--out", "results", "--fail-on", "open"])
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    let text = String::from_utf8(result.stdout).unwrap();
    assert!(text.contains("1 open"), "{text}");
}
