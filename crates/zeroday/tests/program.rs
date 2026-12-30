//! Checks that the real program works. The full tests are in
//! `crates/system-tests`.

use std::fs;
use std::process::Command;

#[test]
fn finds_an_issue() {
    let folder = tempfile::tempdir().unwrap();
    let code = "fn f(Query(p): axum::extract::Query<P>) { std::process::Command::new(&p.name); }";
    fs::write(folder.path().join("a.rs"), code).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_zeroday"))
        .current_dir(&folder)
        .args(["scan", "--out", "results", "--fail-on", "open"])
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    let text = String::from_utf8(result.stdout).unwrap();
    assert!(text.contains("1 open"), "{text}");
}

/// Our other tests use a program of their own, so only this one notices if a rule is
/// missing here.
#[test]
fn has_all_the_rules() {
    let folder = tempfile::tempdir().unwrap();
    let code = "use axum::extract::Query;
        async fn f(Query(p): Query<P>, mut z: zip::ZipArchive<R>) {
            sqlx::query(&p.a);
            std::fs::read(&p.b);
            std::process::Command::new(&p.c);
            reqwest::get(&p.d);
            axum::response::Redirect::to(&p.e);
            std::fs::write(z.by_index(0)?.name(), a);
            std::fs::write(\"/tmp/app.pid\", a);
            tracing::info!(\"{}\", p.api_key);
            reqwest::Client::builder().danger_accept_invalid_certs(true);
        }
        fn is_blocked(ip: std::net::Ipv4Addr) -> bool { ip.is_private() || ip.is_loopback() }
        fn parse_list(parser: &mut Parser) { while parser.next() { parse_list(parser); } }
        fn read_all(mut data: impl Read) { let count = data.read_u32()?; Vec::with_capacity(count as usize); }
        fn first(data: &[u8]) -> Result<u8> { Ok(data[0]) }
        pub struct Shared<T> { pub value: T }
        unsafe impl<T> Sync for Shared<T> {}
        pub fn fill(mut data: impl Read) { let mut all = Vec::with_capacity(9); unsafe { all.set_len(9) }; data.read(&mut all); }";
    fs::write(folder.path().join("a.rs"), code).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_zeroday"))
        .current_dir(&folder)
        .args(["scan", "--out", "results", "--no-triage"])
        .output()
        .unwrap();
    assert!(result.status.success());
    let files = fs::read_dir(folder.path().join("results/issues")).unwrap();
    let names = files.map(|file| file.unwrap().file_name().into_string().unwrap());
    let mut rules: Vec<_> = names
        .map(|name| name.rsplit_once('-').unwrap().0.to_owned())
        .collect();
    rules.sort();
    let expected = [
        "archive-path",
        "command-injection",
        "endless-nesting",
        "fixed-temp-file",
        "huge-allocation",
        "incomplete-address-check",
        "no-certificate-check",
        "open-redirect",
        "panic-on-input",
        "path-traversal",
        "request-forgery",
        "secret-in-log",
        "send-without-bound",
        "sql-injection",
        "uninitialized-memory",
    ];
    assert_eq!(rules, expected);
}
