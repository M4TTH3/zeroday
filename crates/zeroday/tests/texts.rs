//! Checks which texts a rule can read in some code.

mod support;

use zeroday::sdk::{FileCx, Findings};

/// Checks what the argument of `show(..)` in the function `f` can be.
#[track_caller]
fn shows(cases: &[(&str, &[&str])]) {
    for (body, expected) in cases {
        let code = format!(
            r#"const TABLE: &str = "users";
            const QUERY: &str = concat!("SELECT ", "1");
            static mut LAST: &str = "a";
            fn table(old: bool) -> &'static str {{ if old {{ return "old_users"; }} TABLE }}
            fn checked(id: u8) -> Result<String, E> {{ check(id)?; Ok(format!("id = {{id}}")) }}
            fn forever(x: &str) -> String {{ format!("a{{}}", forever(x)) }}
            fn change(text: &mut String) {{ text.clear(); }}
            trait Named {{ const NAME: &'static str; fn name() -> &'static str; }}
            struct User; impl Named for User {{ const NAME: &'static str = "User"; fn name() -> &'static str {{ "user" }} }}
            struct Page; impl Page {{ fn title(&self) -> &'static str {{ "title" }} }}
            struct Post; impl Named for Post {{ const NAME: &'static str = "Post"; fn name() -> &'static str {{ "post" }} }}
            fn f<T: Named>(id: &str, x: bool, list: Vec<u8>) -> Result<(), E> {{ {body} Ok(()) }}"#
        );
        let rule = |cx: FileCx, out: &mut Findings| {
            for call in cx.find(|code| code.is_call_to("show")) {
                out.report(call, call.args()[0].possible_texts().join(" | "));
            }
        };
        let found = support::messages(&[("src/lib.rs", &code)], rule);
        assert_eq!(found, [expected.join(" | ")], "{body}");
    }
}

#[test]
fn a_text_that_is_written_there() {
    shows(&[
        (r#"show("a");"#, &["a"]),
        (r#"show(&"a".to_string());"#, &["a"]),
        (r#"show(String::from("a").as_str());"#, &["a"]),
        (r##"show(r#"a "b" \n"#);"##, &[r#"a "b" \n"#]),
        (
            r#"show("a\n\"b\" \u{e9}\x41 \\");"#,
            &["a\n\"b\" \u{e9}A \\"],
        ),
        ("show(\"a \\\n     b\");", &["a b"]),
        ("show('a');", &["a"]),
        ("show(id);", &["{}"]),
        ("show(&load(id));", &["{}"]),
    ]);
}

#[test]
fn a_text_with_parts() {
    shows(&[
        (r#"show(&format!("FROM {TABLE}"));"#, &["FROM users"]),
        (
            r#"show(&format!("FROM {} WHERE id = {id}", TABLE));"#,
            &["FROM users WHERE id = {}"],
        ),
        (
            r#"show(&format!("{} {:?} {{}} {}", 1, TABLE, "a"));"#,
            &["1 {} {} a"],
        ),
        (r##"show(&format!(r#"\n{}"#, 'a'));"##, &["\\na"]),
        (r#"show(&("a".to_owned() + TABLE + id));"#, &["ausers{}"]),
        (r#"show(&["a", TABLE].concat());"#, &["ausers"]),
        (r#"show(&vec!["a", "b", id].join(", "));"#, &["a, b, {}"]),
        (r#"show(&list.join(", "));"#, &["{}"]),
        ("show(QUERY);", &["SELECT 1"]),
        ("show(unsafe { LAST });", &["{}"]),
    ]);
}

#[test]
fn a_text_in_a_variable() {
    shows(&[
        (
            r#"let a = "a"; let b = format!("{a}b"); show(&b);"#,
            &["ab"],
        ),
        (
            r#"let a = "a"; let a = format!("{a}b"); show(&a);"#,
            &["ab"],
        ),
        (r#"let a = "a"; show(a); let a = "b";"#, &["a"]),
        (
            r#"let a; if x { a = "a"; } else { a = "b"; } show(a);"#,
            &["a", "b"],
        ),
        (r#"let mut a = "a"; a = "b"; show(a); a = "c";"#, &["b"]),
        (
            r#"let mut a = "a"; if x { a = "b"; } show(a);"#,
            &["a", "b"],
        ),
        (r#"let (a, b) = ("a", "b"); show(a);"#, &["{}"]),
        (r#"if let Some(a) = Some("a") { show(a); }"#, &["{}"]),
    ]);
}

#[test]
fn a_text_that_gets_longer() {
    shows(&[
        (
            r#"let mut a = String::new(); a.push_str("a"); a.push('b'); a += "c"; show(&a);"#,
            &["abc"],
        ),
        (
            r#"let mut a = String::from("a"); if x { a.push_str("b"); } show(&a);"#,
            &["a", "ab"],
        ),
        (
            r#"let mut a = String::from("a"); for b in list { a += ", ?"; } show(&a);"#,
            &["a", "a, ?"],
        ),
        (
            r#"let mut a = String::new(); write!(a, "a{}", 1)?; writeln!(&mut a, "{id}")?; show(&a);"#,
            &["a1{}\n"],
        ),
        (
            r#"let mut a = String::from("a"); a.clear(); a.push('b'); show(&a);"#,
            &["b"],
        ),
        (
            r#"let mut a = String::from("a"); a.truncate(1); show(&a);"#,
            &["{}"],
        ),
        (
            r#"let mut a = String::from("a"); change(&mut a); a.push('b'); show(&a);"#,
            &["{}b"],
        ),
        (
            r#"let mut a = String::from("a"); show(&a); a.push('b');"#,
            &["a"],
        ),
        (
            r#"let mut a = String::from("a"); log(&a, a.len()); show(&a);"#,
            &["a"],
        ),
    ]);
}

#[test]
fn a_text_with_several_ways() {
    shows(&[
        (r#"show(if x { "a" } else { "b" });"#, &["a", "b"]),
        (
            r#"let a = match id { "1" => "a", _ => TABLE }; show(&format!("{a}!"));"#,
            &["a!", "users!"],
        ),
        (
            r#"show(if x { "a" } else { return Ok(()) });"#,
            &["a", "{}"],
        ),
        (r#"show(Some("a").unwrap_or("b"));"#, &["a", "b"]),
        (r#"show(Some("a").unwrap_or_default());"#, &["{}"]),
        ("show(table(x));", &["old_users", "users"]),
        ("show(&checked(1)?);", &["id = {}"]),
        ("show(User::name());", &["user"]),
        ("show(User::NAME);", &["User"]),
        ("show(T::name());", &["post", "user"]),
        ("show(&forever(id));", &["a{}"]),
        ("show(Page.title());", &["title"]),
        ("show(lib::load().title());", &["{}"]),
    ]);
}

/// More than that is unknown, so it takes no time and still has the parts that are known.
#[test]
fn a_text_with_too_many_ways() {
    let part = r#"if x { a.push('1'); } else { a.push('2'); } "#;
    let body = format!("let mut a = String::new(); {} show(&a);", part.repeat(20));
    shows(&[(&body, &["{}"])]);
}
