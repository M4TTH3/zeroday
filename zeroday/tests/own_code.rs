//! Scans the code of zeroday with our own rules.

use std::fs;
use std::path::Path;
use std::process::Command;

#[test]
fn our_code_follows_our_decisions() {
    let out = tempfile::tempdir().unwrap();
    let out = out.path().join("out");
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let scan = Command::new(env!("CARGO_BIN_EXE_own-rules"))
        .arg("scan")
        .arg(repo)
        .arg("--out")
        .arg(&out)
        .args(["--no-triage", "--fail-on", "open"])
        .output()
        .unwrap();

    let mut issues = String::new();
    for issue in fs::read_dir(out.join("issues")).into_iter().flatten() {
        issues += &fs::read_to_string(issue.unwrap().path()).unwrap();
    }
    let errors = String::from_utf8_lossy(&scan.stderr);
    assert!(scan.status.success(), "{errors}{issues}");
    let manifest = fs::read_to_string(out.join("manifest.json")).unwrap();
    // Problems with a rule, such as a folder that does not exist, have no file.
    let is_about_a_rule = r#""path": ".","#;
    assert!(!manifest.contains(is_about_a_rule), "{manifest}");
}
