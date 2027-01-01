//! Checks which texts a rule can read in some code.

use crate::support;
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
            async fn loaded() -> &'static str {{ "loaded" }}
            trait Named {{ const NAME: &'static str; fn name() -> &'static str; }}
            struct User; impl Named for User {{ const NAME: &'static str = "User"; fn name() -> &'static str {{ "user" }} }}
            struct Page; impl Page {{ fn title(&self) -> &'static str {{ "title" }} fn to_string(&self) -> String {{ "page".into() }} }}
            impl Default for Page {{ fn default() -> Page {{ Page }} }}
            struct Post; impl Named for Post {{ const NAME: &'static str = "Post"; fn name() -> &'static str {{ "post" }} }}
            const SIZE: usize = 4 * 1_024;
            struct Pair(&'static str, &'static str);
            fn pair() -> Result<(u8, &'static str), E> {{ if x {{ return Err(E); }} Ok((1, "two")) }}
            trait Based {{ const BASE: &'static str = "base"; fn sql(&self) -> String {{ format!("FROM {{}}", Self::BASE) }} }}
            impl Based for User {{ const BASE: &'static str = "users"; }} impl Based for Page {{}}
            trait Filter {{ fn add_filter(&mut self, by: &str); fn shown(&self); fn emptied(self: &mut Self); }}
            impl Filter for String {{ fn add_filter(&mut self, by: &str) {{ self.push_str(by) }} fn shown(&self) {{}}
                fn emptied(self: &mut Self) {{ self.clear() }} }}
            macro_rules! end {{ ($text:expr) => {{ $text.push(';') }} }}
            fn f<T: Named>(id: &str, out: &mut String, edit: &dyn Fn(&mut String), x: bool, list: Vec<u8>) -> Result<(), E> {{ {body} Ok(()) }}"#
        );
        let rule = |cx: FileCx, out: &mut Findings| {
            for call in cx.find(|code| code.is_call_to("show")) {
                let texts = support::in_time(|| call.args()[0].possible_texts());
                out.report(call, texts.join(" | "));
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
        ("show(id);", &["{?}"]),
        ("show(&load(id));", &["{?}"]),
    ]);
}

/// These are the same text in another form.
#[test]
fn a_text_that_is_passed_through() {
    shows(&[
        (r#"show(Some("a").as_deref().unwrap());"#, &["a"]),
        (r#"show(Some(&"a").copied().unwrap());"#, &["a"]),
        (r#"show(Some(&"a").cloned().unwrap());"#, &["a"]),
        (r#"show("a".to_owned().deref());"#, &["a"]),
        (r#"show(&Arc::clone(&"a"));"#, &["a"]),
        (r#"show(&std::sync::Arc::clone(&"a"));"#, &["a"]),
        (r#"show(&str::to_owned("a"));"#, &["a"]),
        (r#"show(Ok("a").map_err(wrong).context("b")?);"#, &["a"]),
        ("show(loaded().await);", &["loaded"]),
        // This gets something from a place, and does not give the place.
        (r#"show(&git::clone("a"));"#, &["{?}"]),
        (r#"show(&"a".to_uppercase());"#, &["{?}"]),
        // The type has its own `to_string`.
        ("show(&Page.to_string());", &["page"]),
        ("show(Page.to_string().as_str());", &["page"]),
    ]);
}

#[test]
fn a_text_with_parts() {
    shows(&[
        (r#"show(&format!("FROM {TABLE}"));"#, &["FROM users"]),
        (
            r#"show(&format!("FROM {} WHERE id = {id}", TABLE));"#,
            &["FROM users WHERE id = {?}"],
        ),
        (
            r#"show(&format!("{} {:?} {{}} {}", 1, TABLE, "a"));"#,
            &["1 {?} {} a"],
        ),
        (r##"show(&format!(r#"\n{}"#, 'a'));"##, &["\\na"]),
        (r#"show(&("a".to_owned() + TABLE + id));"#, &["ausers{?}"]),
        (r#"show(&["a", TABLE].concat());"#, &["ausers"]),
        (r#"show(&vec!["a", "b", id].join(", "));"#, &["a, b, {?}"]),
        (r#"show(&list.join(", "));"#, &["{?}"]),
        ("show(QUERY);", &["SELECT 1"]),
        ("show(unsafe { LAST });", &["{?}"]),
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
        (r#"let (a, b) = ("a", "b"); show(a);"#, &["a"]),
        // It can be another one in each build.
        (
            r#"#[cfg(unix)] let t = ("a", 1); #[cfg(not(unix))] let t = ("b", 1); let (x, y) = t; show(x);"#,
            &["a", "b"],
        ),
        (
            r#"let t = ("a", 1); #[cfg(unix)] let t = other(); let (x, y) = t; show(x);"#,
            &["a", "{?}"],
        ),
        (r#"if let Some(a) = Some("a") { show(a); }"#, &["{?}"]),
    ]);
}

/// Most code that puts a query together starts with one of these.
#[test]
fn a_text_that_starts_with_nothing() {
    for new in [
        "String::new()",
        "String::with_capacity(64)",
        "String::with_capacity(id.len() + 1)",
        "String::default()",
        "std::string::String::default()",
        r#""".to_string()"#,
        r#"String::from("")"#,
    ] {
        shows(&[(
            &format!(r#"let mut a = {new}; a.push_str("a"); show(&a);"#),
            &["a"],
        )]);
    }
    shows(&[
        (
            r#"let mut a: String = Default::default(); a.push('a'); show(&a);"#,
            &["a"],
        ),
        (
            r#"let mut a: String = "".into(); a.push('a'); show(&a);"#,
            &["a"],
        ),
        // These can be anything.
        ("let a: Page = Default::default(); show(&a);", &["{?}"]),
        ("let a = Default::default(); show(&a);", &["{?}"]),
        ("show(&Buffer::with_capacity(64));", &["{?}"]),
        ("show(&SmolString::default());", &["{?}"]),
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
            &["a1{?}\n"],
        ),
        (
            r#"let mut a = String::from("a"); a.clear(); a.push('b'); show(&a);"#,
            &["b"],
        ),
        (
            r#"let mut a = String::from("a"); a.truncate(1); show(&a);"#,
            &["{?}"],
        ),
        (
            r#"let mut a = String::from("a"); change(&mut a); a.push('b'); show(&a);"#,
            &["{?}b"],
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

/// What a loop adds is there once or not at all.
#[test]
fn a_text_that_a_loop_changes_later() {
    shows(&[
        (
            r#"let mut a = "a"; loop { show(a); if x { a = "b"; continue; } break; }"#,
            &["a", "b"],
        ),
        (
            r#"let mut a = String::from("a"); for b in list { show(&a); a.push('b'); }"#,
            &["a", "ab"],
        ),
        (
            r#"let mut a = String::new(); let mut between = "";
            for b in list { a.push_str(between); a.push('?'); between = ", "; } show(&a);"#,
            &["", ", ?", "?"],
        ),
        // What it was in the round before can be a lot.
        (
            r#"let mut a = String::from("a"); for b in list { a = format!("{a}b"); } show(&a);"#,
            &["a", "ab", "{?}b"],
        ),
        (
            r#"let mut a = String::from("a"); for b in list { a.push_str(&a.clone()); } show(&a);"#,
            &["a", "aa", "a{?}"],
        ),
        // The old text is gone before the next round.
        (
            r#"let mut a = "a"; for b in list { a = "b"; show(a); a = "c"; }"#,
            &["b"],
        ),
    ]);
}

#[test]
fn only_what_runs_changes_a_text() {
    shows(&[
        (
            r#"let mut a = String::from("a"); if x { a.push('1'); } else { a.push('2'); } show(&a);"#,
            &["a1", "a2"],
        ),
        (
            r#"let mut a = "a"; if x { a = "b"; return Ok(()); } show(a);"#,
            &["a"],
        ),
        // Nobody knows when a closure runs, but it can only use what is there.
        (
            r#"let mut a = String::from("a"); list.iter().for_each(|b| a.push('b')); show(&a);"#,
            &["{?}"],
        ),
        (r#"let a = "a"; list.iter().for_each(|b| show(a));"#, &["a"]),
        (r#"let a = "a"; return Ok(()); show(a);"#, &["{?}"]),
    ]);
}

#[test]
fn a_tuple_has_a_text_for_each_name() {
    let both = r#"match x { Some(n) => ("a".to_string(), n), None => ("b".into(), 0) }"#;
    for (body, expected) in [
        (format!("let (a, n) = {both}; show(&a);"), &["a", "b"][..]),
        (format!("let (n, a) = {both}; show(&a);"), &["0", "{?}"]),
        (
            format!("let (mut a, n) = {both}; a.push_str(\"c\"); show(&a);"),
            &["ac", "bc"],
        ),
        (
            format!("let pair = {both}; let (a, _) = pair; show(&a);"),
            &["a", "b"],
        ),
        (
            format!("let mut pair = {both}; let (a, _) = pair; show(&a);"),
            &["{?}"],
        ),
        (format!("let (a, ..) = {both}; show(&a);"), &["a", "b"]),
        (format!("let (.., a) = {both}; show(&a);"), &["{?}"]),
        ("let (a, b) = pair()?; show(&b);".into(), &["two"]),
        (
            "let (a, (b, c)) = (1, (\"b\", \"c\")); show(b);".into(),
            &["{?}"],
        ),
        ("let [a, b] = [\"a\", \"b\"]; show(b);".into(), &["{?}"]),
        (
            "let Pair(a, b) = Pair(\"a\", \"b\"); show(b);".into(),
            &["{?}"],
        ),
        ("let (a, b) = other(); show(b);".into(), &["{?}"]),
    ] {
        shows(&[(&body, expected)]);
    }
}

#[test]
fn what_can_change_a_text() {
    shows(&[
        (
            r#"let mut a = String::from("a"); a.make_ascii_uppercase(); show(&a);"#,
            &["{?}"],
        ),
        (
            r#"let mut a = String::from("a"); a.as_mut_str().make_ascii_uppercase(); show(&a);"#,
            &["{?}"],
        ),
        (
            r#"let mut a = String::from("abc"); a.split_off(1); show(&a);"#,
            &["{?}"],
        ),
        (
            r#"let mut a = String::from("a"); a.write_char('b')?; show(&a);"#,
            &["ab"],
        ),
        (
            r#"let mut a = String::from("a"); a.write_fmt(format_args!("b{}", 1))?; show(&a);"#,
            &["ab1"],
        ),
        (
            r#"let mut a = String::from("a"); a.add_filter("b"); show(&a);"#,
            &["{?}"],
        ),
        (
            r#"let mut a = String::from("a"); a.shown(); a.trim(); show(&a);"#,
            &["a"],
        ),
        (
            r#"let mut a = String::from("a"); end!(a); show(&a);"#,
            &["{?}"],
        ),
        (
            r#"let mut a = String::from("a"); let b = &mut a; *b += "b"; show(b);"#,
            &["ab"],
        ),
        (
            r#"let mut a = String::from("a"); let b = &mut a; *b = "b".into(); show(&a);"#,
            &["{?}"],
        ),
        // This changes another one.
        (
            r#"let mut a = String::from("a"); write!(out, "{}", a)?; show(&a);"#,
            &["a"],
        ),
        (
            r#"let mut a = "a"; let b; ((a, _), b) = make(); show(a);"#,
            &["{?}"],
        ),
        (r#"let mut a = "a"; let b = (a, 1); show(a);"#, &["a"]),
        (
            r#"let mut a = "a"; (Book { sql: a }) = make(); show(a);"#,
            &["{?}"],
        ),
        (
            r#"let mut a = "a"; (Book { a }) = make(); show(a);"#,
            &["{?}"],
        ),
        (
            r#"let mut a = "a"; [(_, Wrapped(a)), ..] = make(); show(a);"#,
            &["{?}"],
        ),
        (
            r#"let mut a = "a"; if x { Wrapped(a) = make(); } show(a);"#,
            &["a", "{?}"],
        ),
        (
            r#"let mut a = String::from("a"); let b = &mut a; (*b, _) = make(); show(b);"#,
            &["{?}"],
        ),
        (
            r#"let mut a = "a"; (a, _) = make(); a = "b"; show(a);"#,
            &["b"],
        ),
        // These only read it.
        (
            r#"let mut a = "a"; (names[a], _) = make(); show(a);"#,
            &["a"],
        ),
        (
            r#"let mut a = "a"; let b; b = Book { sql: a }; b = Wrapped(a); show(a);"#,
            &["a"],
        ),
        // `out` can be a `&mut String`, and then `b` needs no `mut`.
        (
            r#"let b = out; b.clear(); b.push_str("b"); show(b); b.unheard_of();"#,
            &["b"],
        ),
        (
            r#"let b = out; b.clear(); b.unheard_of(); show(b);"#,
            &["{?}"],
        ),
        // Whoever gets it can change it.
        (
            r#"let mut a = String::from("a"); let b = &mut a; b.clear(); change(b); show(b);"#,
            &["{?}"],
        ),
        (r#"let b = out; b.clear(); change(b); show(b);"#, &["{?}"]),
        // Only what `edit` is called with is a `&mut String`.
        (r#"let b = edit; b = "b"; load(b); show(b);"#, &["b"]),
        (
            r#"let mut a = String::from("a"); a.emptied(); show(&a);"#,
            &["{?}"],
        ),
        (
            r#"let a = if x { "a" } else { "b" }; load(a); show(a);"#,
            &["a", "b"],
        ),
        (
            r#"let mut a = String::from("a"); on_unix! { a.push('b'); } show(&a);"#,
            &["{?}"],
        ),
        // This is no text.
        (r#"let mut a = 1; a += 1; show(&format!("{a}"));"#, &["{?}"]),
        // Nothing can change it.
        (r#"let a = "a"; a.unheard_of(); show(a);"#, &["a"]),
    ]);
}

#[test]
fn a_variable_can_be_different_on_each_system() {
    shows(&[
        (
            r#"#[cfg(unix)] let a = "/"; #[cfg(windows)] let a = "c:"; show(a);"#,
            &["/", "c:"],
        ),
        (
            r#"let a = "a"; #[cfg(windows)] let a = "b"; show(a);"#,
            &["a", "b"],
        ),
        // Elsewhere, it is the input.
        (r#"#[cfg(windows)] let id = "a"; show(id);"#, &["{?}"]),
    ]);
}

#[test]
fn a_number_is_shown_as_rust_does() {
    for (number, expected) in [
        ("1_000", "1000"),
        ("50u32", "50"),
        ("0x10", "16"),
        ("SIZE", "4096"),
        ("SIZE + 4", "4100"),
        ("4_0 as u8", "40"),
        ("true", "true"),
        ("'a'", "a"),
        // These are not worth it.
        ("1.50", "{?}"),
        ("-5", "{?}"),
        ("!true", "{?}"),
        ("b'a'", "{?}"),
        ("id + 1", "{?}"),
    ] {
        shows(&[(
            &format!(r#"show(&format!("{{}}", {number}));"#),
            &[expected],
        )]);
    }
    shows(&[
        (r#"show(&["a"; 3].concat());"#, &["{?}"]),
        (r#"show(&vec!["a"; 3].join(","));"#, &["{?}"]),
    ]);
}

/// The function has no input there, so a rule has to ask for the first one with care.
#[test]
fn a_function_that_is_only_passed_on_has_no_text() {
    let code = "fn f(list: Vec<&str>) { list.into_iter().map(sqlx::query); sqlx::query(\"a\"); }";
    let rule = |cx: FileCx, out: &mut Findings| {
        for query in cx.calls("sqlx::query") {
            let sql = query.args().first().copied();
            let texts = sql.map_or(Vec::new(), |sql| sql.possible_texts());
            out.report(query, format!("{texts:?} {:?}", query.possible_texts()));
        }
    };
    let found = support::messages(&[("src/lib.rs", code)], rule);
    assert_eq!(found, [r#"[] ["{?}"]"#, r#"["a"] ["{?}"]"#]);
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
            &["a", "{?}"],
        ),
        (
            r#"show(tokio::select! { _ = load() => "a", _ = stop() => "b" });"#,
            &["a", "b"],
        ),
        (
            r#"let a = tokio::select! { t = load() => t, _ = stop() => "b" }; show(a);"#,
            &["b", "{?}"],
        ),
        (r#"show(Some("a").unwrap_or("b"));"#, &["a", "b"]),
        (r#"show(Some("a").unwrap_or_default());"#, &["{?}"]),
        ("show(table(x));", &["old_users", "users"]),
        ("show(&checked(1)?);", &["id = {?}"]),
        ("show(User::name());", &["user"]),
        ("show(User::NAME);", &["User"]),
        ("show(T::name());", &["post", "user"]),
        // The value in the trait is for all types that have none.
        ("show(User::BASE);", &["users"]),
        ("show(Page::BASE);", &["base"]),
        ("show(T::NAME);", &["Post", "User"]),
        ("show(&User.sql());", &["FROM base", "FROM users"]),
        ("show(&forever(id));", &["a{?}"]),
        ("show(Page.title());", &["title"]),
        ("show(lib::load().title());", &["{?}"]),
    ]);
}

/// More than that is unknown, so it takes no time and still has the parts that are known.
#[test]
fn a_text_with_too_many_ways() {
    let part = r#"if x { a.push('1'); } else { a.push('2'); } "#;
    let body = format!("let mut a = String::new(); {} show(&a);", part.repeat(20));
    shows(&[(&body, &["{?}"])]);
    // Each one is only there if nobody knows.
    let body = "let mut a = String::new(); ".to_owned() + &"if x { a.push('1'); } ".repeat(5_000);
    shows(&[(&(body + "show(&a);"), &["{?}"])]);
    // The first part is still known.
    let nine =
        "match id { 1 => 1, 2 => 2, 3 => 3, 4 => 4, 5 => 5, 6 => 6, 7 => 7, 8 => 8, _ => 9 }";
    let body = format!(r#"let a = {nine}; let b = {nine}; show(&format!("{{a}}{{b}}"));"#);
    let all = [1, 2, 3, 4, 5, 6, 7, 8, 9].map(|number| format!("{number}{{?}}"));
    shows(&[(&body, &all.each_ref().map(String::as_str))]);
}

/// A list of functions that is not complete says nothing.
#[test]
fn one_of_very_many_types_is_not_known() {
    let one = |n: u8| {
        format!("struct A{n}; impl Named for A{n} {{ fn go(&self) -> &str {{ check(); \"a\" }} }} ")
    };
    for (count, expected) in [(3, "a true"), (40, "{?} false")] {
        let types: String = (0..count).map(one).collect();
        let code = format!(
            "trait Named {{ fn go(&self) -> &str; }} {types} fn f(x: &dyn Named) {{ show(x.go()); }}"
        );
        let rule = |cx: FileCx, out: &mut Findings| {
            let call = cx.find(|code| code.is_call_to("show"))[0];
            let texts = call.args()[0].possible_texts().join(" | ");
            let checks = call.function().unwrap().always_calls("check");
            out.report(call, format!("{texts} {checks}"));
        };
        let found = support::messages(&[("src/lib.rs", &code)], rule);
        assert_eq!(found, [expected], "{count}");
    }
}
