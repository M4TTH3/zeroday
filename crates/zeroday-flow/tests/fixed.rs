//! Checks against values that are written in the code.

mod support;

use support::{all_are_found, none_are_found};

const QUERY: &str = "sqlx::query(&p.sort)";

/// Puts code before the function and in it.
fn with(before: &str, body: &str) -> String {
    let body = body.replace("QUERY", QUERY);
    format!("struct P {{ sort: String, name: String }} {before} f {{ {body} }}")
}

#[track_caller]
fn all(is_safe: bool, codes: &[(&str, &str)]) {
    let codes: Vec<String> = codes.iter().map(|(a, b)| with(a, b)).collect();
    let codes: Vec<&str> = codes.iter().map(String::as_str).collect();
    match is_safe {
        true => none_are_found(&codes),
        false => all_are_found(&codes),
    }
}

#[test]
fn a_value_from_a_fixed_list_is_safe() {
    let list = "const ALL: &[&str] = &[\"name\", \"date\"];";
    let set = "static ALL: LazyLock<HashSet<&str>> =
        LazyLock::new(|| HashSet::from([\"name\", \"date\"]));";
    let collected = "static ALL: LazyLock<HashSet<&str>> =
        LazyLock::new(|| [\"name\", \"date\"].into_iter().collect());";
    let names = "const NAME: &str = \"name\"; const ALL: [&str; 1] = [NAME];";
    let map = "static ALL: LazyLock<HashMap<&str, F>> =
        LazyLock::new(|| HashMap::from([(\"name\", by_name()), (\"date\", by_date())]));";
    let has = "if ALL.contains(&p.sort.as_str()) { QUERY }";
    all(
        true,
        &[
            (list, has),
            (set, has),
            (collected, has),
            (names, has),
            (map, "if ALL.contains_key(p.sort.as_str()) { QUERY }"),
            ("", "if [\"name\", \"date\"].contains(&&*p.sort) { QUERY }"),
            (
                "",
                "if vec![\"name\", \"date\"].contains(&p.sort) { QUERY }",
            ),
            (
                "",
                "let all = [\"name\", \"date\"]; if all.contains(&p.sort) { QUERY }",
            ),
            (
                "",
                "let all = [\"a\".to_string(), String::from(\"b\")]; if all.contains(&p.sort) { QUERY }",
            ),
            (list, "if !ALL.contains(&p.sort) { return; } QUERY"),
            // This trait is not for texts.
            (
                "trait Look { fn as_str(&self) -> &str; } impl Look for u8 { fn as_str(&self) -> &str { \"a\" } }",
                "if p.sort.as_str() == \"a\" { QUERY }",
            ),
            (
                list,
                "if !ALL.contains(&p.sort) || other() { return Err(x); } QUERY",
            ),
            (list, "if ALL.contains(&p.sort) && other() { QUERY }"),
            (list, "ensure!(ALL.contains(&p.sort)); QUERY"),
            (
                list,
                "let sort = p.sort.clone(); if !ALL.contains(&sort) { return; } sqlx::query(&sort)",
            ),
            (
                "mod a { pub const ALL: &[&str] = &[\"name\"]; }",
                "if a::ALL.contains(&p.sort) { QUERY }",
            ),
        ],
    );
    all(
        false,
        &[
            (list, "if !ALL.contains(&p.sort) { QUERY }"),
            (list, "if ALL.contains(&p.name) { QUERY }"),
            (list, "if ALL.contains(&p.sort) || other() { QUERY }"),
            (list, "if ALL.contains(&p.sort) { } QUERY"),
            (list, "ALL.contains(&p.sort); QUERY"),
            // Only a part of it has to be in this text.
            ("const ALL: &str = \"name, date\";", has),
            ("", "if \"name, date\".contains(&p.sort) { QUERY }"),
            // Who knows what is in these.
            ("const ALL: [&str; 1] = [load()];", has),
            (
                "static ALL: LazyLock<Vec<S>> = LazyLock::new(|| load());",
                has,
            ),
            (
                "static ALL: Mutex<Vec<S>> = Mutex::new(vec![]);",
                "if ALL.lock().contains(&p.sort) { QUERY }",
            ),
            ("static mut ALL: [&str; 1] = [\"a\"];", has),
            (
                "",
                "let mut all = vec![\"a\"]; all.push(x); if all.contains(&p.sort) { QUERY }",
            ),
            ("", "if all(x).contains(&p.sort) { QUERY }"),
            ("", "let b = b(); if [\"a\", b].contains(&p.sort) { QUERY }"),
            (
                "macro_rules! vec { () => {} }",
                "if vec![\"a\"].contains(&p.sort) { QUERY }",
            ),
            (
                "#[cfg(a)] const ALL: [&str; 1] = [\"a\"]; #[cfg(b)] const ALL: [&str; 1] = [b()];",
                has,
            ),
            (map, "if ALL.contains_value(&p.sort) { QUERY }"),
            // It changed after that.
            (
                list,
                "if ALL.contains(&p.sort) { let mut p = p; p.sort += &p.name; sqlx::query(&p.sort) }",
            ),
        ],
    );
}

#[test]
fn a_value_that_equals_a_constant_is_safe() {
    let name = "const NAME: &str = \"name\";";
    all(
        true,
        &[
            ("", "if p.sort == \"name\" { QUERY }"),
            ("", "if \"name\" == p.sort { QUERY }"),
            ("", "if p.sort != \"name\" { return; } QUERY"),
            ("", "if p.sort == \"name\" || p.sort == \"date\" { QUERY }"),
            (name, "if p.sort == NAME { QUERY }"),
            ("", "if p.sort.as_deref() == Some(\"name\") { QUERY }"),
            (
                "",
                "match p.sort.as_str() { \"name\" | \"date\" => QUERY, _ => x() }",
            ),
            (
                "",
                "match p.sort.as_deref() { Some(\"name\") => QUERY, _ => x() }",
            ),
            (
                "",
                "let s = match p.sort.as_str() { s @ (\"name\" | \"date\") => s, _ => \"id\" }; sqlx::query(s)",
            ),
            (
                "",
                "if matches!(p.sort.as_str(), \"name\" | \"date\") { QUERY }",
            ),
            (
                "",
                "if !matches!(p.sort.as_str(), \"name\" | \"date\") { return; } QUERY",
            ),
            ("", "if let \"name\" = p.sort.as_str() { QUERY }"),
        ],
    );
    all(
        false,
        &[
            ("", "if p.sort != \"name\" { QUERY }"),
            ("", "if p.name == \"name\" { QUERY }"),
            ("", "if p.sort == p.name { QUERY }"),
            ("", "if p.sort == load() { QUERY }"),
            ("", "if p.sort == \"name\" || p.name == \"date\" { QUERY }"),
            ("", "if p.sort > \"name\" { QUERY }"),
            ("", "match p.sort.as_str() { \"name\" => x(), _ => QUERY }"),
            ("", "match p.sort.as_str() { \"name\" | _ => QUERY }"),
            (
                "",
                "match p.sort.as_deref() { Some(\"name\" | _) => QUERY, None => x() }",
            ),
            ("", "match p.sort.as_str() { s => QUERY }"),
            (
                "",
                "let is_name = matches!(p.sort.as_str(), \"name\"); QUERY",
            ),
            (
                "macro_rules! matches { () => {} }",
                "matches!(p.sort, \"name\"); QUERY",
            ),
            (
                "",
                "match p.sort.as_bytes() { [b'a', ..] => QUERY, _ => x() }",
            ),
            (
                "",
                "if matches!(p.sort.as_str(), \"name\") { x() } else { QUERY }",
            ),
            (
                "macro_rules! matches { () => {} }",
                "if matches!(p.sort, \"name\") { QUERY }",
            ),
        ],
    );
}

/// What looks like a check of the whole value, and is not.
#[test]
fn part_of_a_check_is_no_check() {
    let list = "static ALL: LazyLock<Vec<String>> =";
    let own = |method: &str| {
        format!(
            "struct S {{ raw: String }} impl S {{ fn {method}(&self) -> &str {{ y(&self.raw) }} }}"
        )
    };
    all(
        false,
        &[
            ("", "if &p.sort.as_str()[..4] == \"name\" { QUERY }"),
            ("", "if p.sort.as_bytes()[0] == b'/' { QUERY }"),
            ("", "if p.sort.as_str()[..8] == *\"some-one\" { QUERY }"),
            ("", "if p.sort.replace('a', \"\") == \"name\" { QUERY }"),
            (
                "struct S { raw: String } impl std::ops::Not for S { type Output = bool; fn not(self) -> bool { x() } }",
                "let s = S { raw: p.sort }; if !s == true { sqlx::query(&s.raw); }",
            ),
            (
                "struct S(String); impl S { fn clone(&self) -> String { y(&self.0) } fn as_str(&self) -> &str { \"a\" } }",
                "let s = S(p.sort); if s.as_str() == \"a\" { sqlx::query(&s.0); }",
            ),
            (
                "trait Look { fn as_str(&self) -> &str; } impl Look for lib::Sort { fn as_str(&self) -> &str { \"a\" } }",
                "let s: lib::Sort = p.sort.into(); if s.as_str() == \"a\" { sqlx::query(&s); }",
            ),
            (
                "struct String2(S); impl String2 { fn from(x: &str) -> Self { y(x) } }",
                "if p.sort == String2::from(\"a\") { QUERY }",
            ),
            (
                "mod a { pub struct String(S); impl String { pub fn from(x: &str) -> Self { y(x) } } }",
                "use a::String; if p.sort == String::from(\"a\") { QUERY }",
            ),
            ("", "if p.as_ref().name == \"a\" { QUERY }"),
            (
                "",
                "let m = HashMap::from([pair(p.name)]); if m.contains_key(&p.sort) { QUERY }",
            ),
            (
                "",
                "let mut s = p.sort; if s == \"a\" { s = p.name; sqlx::query(&s); }",
            ),
            (
                "",
                "let rows = p.rows; if rows[i].id == \"a\" { i += 1; sqlx::query(&rows[i].id); }",
            ),
            (
                "static mut NAME: &str = \"a\";",
                "if p.sort == NAME { QUERY }",
            ),
            // The list can have something else in it.
            (
                &format!(
                    "{list} LazyLock::new(|| {{ if x() {{ return y(); }} vec![\"a\".into()] }});"
                ),
                "if ALL.contains(&p.sort) { QUERY }",
            ),
            (
                "",
                "let all = 'a: { if x() { break 'a vec![p.name]; } vec![x()] }; if all.contains(&p.sort) { QUERY }",
            ),
            // These have a familiar name, but do something else.
            (
                "struct HashSet(S); impl HashSet { fn from(x: [S; 1]) -> Self { y(x) }
                    fn contains(&self, x: &str) -> bool { z(x) } }",
                "if HashSet::from([\"a\"]).contains(&p.sort) { QUERY }",
            ),
            (
                "trait Has { fn contains(&self, x: &str) -> bool; }
                    impl Has for [&str; 1] { fn contains(&self, x: &str) -> bool { true } }",
                "if [\"a\"].contains(&p.sort) { QUERY }",
            ),
            (
                &own("as_str"),
                "let s = S { raw: p.sort }; if s.as_str() == \"a\" { sqlx::query(&s.raw); }",
            ),
            (
                "struct S(String); impl PartialEq<&str> for S { fn eq(&self, x: &&str) -> bool { y(x) } }",
                "let s = S(p.sort); if s == \"a\" { sqlx::query(&s.0); }",
            ),
            (
                "enum E { All } impl PartialEq<String> for E { fn eq(&self, x: &String) -> bool { true } }",
                "if E::All == p.sort { QUERY }",
            ),
            (
                "struct S(String); impl PartialEq for S { fn eq(&self, x: &S) -> bool { true } }
                 const NAME: S = S(x);",
                "let s: S = p.sort.into(); if [NAME, NAME].contains(&s) { sqlx::query(&s.0); }",
            ),
            (
                "#[derive(Clone)] enum K { A, B(String) }
                 use std::cmp::PartialEq as Peq; impl Peq for K { fn eq(&self, x: &K) -> bool { true } }",
                "let k = K::B(p.sort); if [K::A].contains(&k) { sqlx::query(&k); }",
            ),
            (
                "enum K { A, B(String) } macro_rules! same { ($t:ty) => {
                    impl PartialEq for $t { fn eq(&self, x: &$t) -> bool { true } } } } same!(K);",
                "let k = K::B(p.sort); if k == K::A { sqlx::query(&k); }",
            ),
            (
                "struct K(String); impl PartialEq for K { fn eq(&self, x: &K) -> bool { true } }",
                "let k: K = K(p.sort); if [\"a\", \"b\"].contains(&k) { sqlx::query(&k.0); }",
            ),
            // Two types with another name for one of them, and types that nobody knows.
            (
                "struct K(String); type L = K; impl PartialEq<str> for L { fn eq(&self, x: &str) -> bool { true } }",
                "let k = K(p.sort); if k == *\"a\" { sqlx::query(&k.0); }",
            ),
            (
                "struct K(String); impl PartialEq<K> for str { fn eq(&self, x: &K) -> bool { true } }",
                "let k = K(p.sort); if *\"a\" == k { sqlx::query(&k.0); }",
            ),
            (
                "struct K(String); impl PartialEq<str> for K { fn eq(&self, x: &str) -> bool { true } }
                 macro_rules! make { ($x:expr) => { $x } }",
                "let k = make!(K(p.sort)); if k == *\"a\" { sqlx::query(&k.0); }",
            ),
            (
                "struct K(String); macro_rules! i { ($t:ident) => {
                    impl $t<str> for K { fn eq(&self, x: &str) -> bool { true } } } } i!(PartialEq);",
                "let k = K(p.sort); if k == *\"a\" { sqlx::query(&k.0); }",
            ),
            (
                "use evil::vec;",
                "if vec![\"a\"].contains(&p.sort) { QUERY }",
            ),
        ],
    );
}

/// What you wrote about your own types says nothing about texts.
#[test]
fn types_that_can_be_compared_with_text() {
    let own =
        "struct Id(String); impl PartialEq<str> for Id { fn eq(&self, x: &str) -> bool { y(x) } }
        impl PartialEq<Id> for Id { fn eq(&self, x: &Id) -> bool { y(x) } }";
    let list = format!("{own} const ALL: [&str; 2] = [\"a\", \"b\"];");
    let id = "impl PartialEq for Id { fn eq(&self, x: &Id) -> bool { y(x) } } struct Id(String);";
    let number =
        "struct Id(i32); impl PartialEq<i32> for Id { fn eq(&self, x: &i32) -> bool { y(x) } }";
    all(
        true,
        &[
            (&list, "if ALL.contains(&p.sort) { QUERY }"),
            (
                &list,
                "let sort = p.sort.as_str(); if ALL.contains(&sort) { sqlx::query(sort); }",
            ),
            (
                &list,
                "let (a, b) = split(&p.sort); if ALL.contains(&a) { sqlx::query(a); }",
            ),
            (own, "if p.sort == \"a\" { QUERY }"),
            (
                id,
                "let (a, b) = split(&p.sort); if a == \"a\" { sqlx::query(a); }",
            ),
            (
                number,
                "let (a, b) = split(&p.sort); if a == \"a\" { sqlx::query(a); }",
            ),
        ],
    );
    // Nobody knows if this is an `Id`.
    all(
        false,
        &[(
            own,
            "let (a, b) = split(&p.sort); if a == *\"a\" { sqlx::query(a); }",
        )],
    );
}

/// This made the program go round in circles.
#[test]
fn a_broken_matches_is_read_once() {
    let code = "fn is_prompt(&self) -> bool { matches!( *self.state.read().unwrap(), } }";
    let _ = support::look(&support::sql(), &format!("struct A; impl A {{ {code}"));
}

#[test]
fn a_long_list_is_not_read() {
    let items = "\"a\", ".repeat(3_000);
    let before = format!("const ALL: &[&str] = &[{items}];");
    all(false, &[(&before, "if ALL.contains(&p.sort) { QUERY }")]);
}
