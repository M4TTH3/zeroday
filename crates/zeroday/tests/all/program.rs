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

/// A macro that gets a variable and a block can put what the block gives into the variable.
#[test]
fn a_macro_can_fill_a_query() {
    let bad = [
        "while $x.is_none() { $x = $b; }",
        "let v = $b; $x.get_mut().push_str(&v);",
        "let v = $b; let v = v.trim(); $x.lock().unwrap().push_str(v);",
        "if let Some(v) = $b { $x.replace(v); }",
        "match $b { Some(v) => $x.lock().push_str(&v), None => {} }",
        "for v in $b { $x.lock().push_str(&v); }",
        "let v = $b; $x.store_text(v);",
        "set_text($x, $b);",
        "($x, _) = ($b, 1);",
        "let mut to = $x.lock().unwrap(); to.push_str(&$b);",
        "if let Ok(mut to) = $x.lock() { *to = $b; }",
        "$x.lock()?.push_str(&$b);",
        "let v = { let now = clock(); $b }; $x.lock().unwrap().push_str(&v);",
        "match async { $b }.await { v => $x.lock().unwrap().push_str(&v) }",
        "let v = loop { break $b; }; $x.lock().unwrap().push_str(&v);",
        "$b.into_iter().for_each(|v| $x.lock().unwrap().push_str(&v));",
        "keep(Pair { to: &$x, text: $b });",
        "$x.get_or_insert_with(|| $b);",
        "$x.entry(1).or_insert_with(|| $b);",
        "$x.init(|| $b);",
        "$x.try_get_with(1, async { $b }).await;",
        "with(&mut $x, || $b);",
        "let v = $b; $x = format!(\"select {v:?}\");",
        "match $b { Ok(v) => { $x = format!(\"{v}\"); } _ => {} }",
        "let v = $b; write!($x, \"{v}\").unwrap();",
        "write! { $x, \"{}\", $b }",
        "match $b { Some(v) if $x.insert(v) => log(), _ => {} }",
        "match $b { Ok(_v) => $x.lock().push_str(&_v), _ => {} }",
        "let found = $b; put!($x, found);",
        "match $b { Row { name, .. } if name.is_ok() => $x.lock().push_str(&name) }",
        "let found = $b; match found { Ok(Row { name, .. }) => $x.lock().push_str(&name), _ => {} }",
    ];
    let fine = [
        "let $x = $x.get(); $b",
        "let found = $b; $x.finish(); found",
        "let mut found: u64 = $b; $x.finish(&mut stats, 1 as u64); found",
        "match $b { Ok(a) => { $x.commit(); Ok(a) } Err(e) => { $x.undo(); return Err(e); } }",
        "let found = $b; $x.finish(found.is_ok()); found",
        "match $b { Ok(a) => Ok(a), Err(e) => { error!(\"no {}: {e}\", e); Err(e) } }",
        "let text = format!(\"{}\", $b); log::debug!(?text, \"done\"); text",
        "let start = now(); let _ = $b; $x.record(start.elapsed());",
        "let conn = $x.get(); let $x = &conn; $b",
        "$x.run(|| $b)",
        "$x.run(|$x| async move { $b }).await?",
        "pool::run(&$x, move || { $b }).unwrap()",
        "timeout($x, async { $b }).await",
        "Ok($b)",
        "if is_open($x) { $b }",
        "#[cfg(unix)] { $b }",
        "if let Some($x) = $x.get() { $b } else { return; }",
        "while let Ok($x) = $x.next_one() { $b }",
        "let found = if $x.is_open() { None } else { $b }; found",
        "match $x.kind() { #[cfg(unix)] Kind::One($x) => { paste! { use a::b; } run(move || { $b }) } _ => $b }",
    ];
    let mut code = "use axum::extract::Json;
        macro_rules! put { ($x:ident, $v:ident) => { $x.lock().push_str(&$v) } }"
        .to_string();
    // One arm can do something else than another one.
    code += "macro_rules! by_arm {
            ($x:ident, $b:block) => { by_arm!(@push $x, $b) };
            (@push $x:ident, $e:expr) => { $x.push_str(&$e) };
        }
        async fn by_arm(Json(page): Json<Page>) {
            let mut sql = base(); by_arm!(sql, { build(&page.name) }); sqlx::query(&sql);
        }";
    for (kind, macros) in [("bad", &bad[..]), ("fine", &fine)] {
        for (number, body) in macros.iter().enumerate() {
            let name = format!("{kind}_{number:02}");
            code += &format!(
                "macro_rules! {name} {{ ($x:ident, $b:block) => {{{{ {body} }}}} }}
                async fn {name}(Json(page): Json<Page>) {{
                    let mut sql = base(); {name}!(sql, {{ build(&page.name) }}); sqlx::query(&sql);
                }}\n"
            );
        }
    }
    let folder = tempfile::tempdir().unwrap();
    fs::write(folder.path().join("a.rs"), code).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_zeroday"))
        .current_dir(&folder)
        .args(["scan", "--out", "results", "--no-triage"])
        .output()
        .unwrap();
    assert!(result.status.success());
    let issues = fs::read_dir(folder.path().join("results/issues")).unwrap();
    let issues = issues.map(|issue| fs::read(issue.unwrap().path()).unwrap());
    let issues = issues.map(|issue| serde_json::from_slice(&issue).unwrap());
    let mut found: Vec<String> = issues
        .map(|issue: serde_json::Value| issue["function"].as_str().unwrap().to_string())
        .collect();
    found.sort();
    let all = (0..bad.len()).map(|number| format!("bad_{number:02}"));
    let all: Vec<String> = all.chain(["by_arm".to_string()]).collect();
    assert_eq!(found, all);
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
