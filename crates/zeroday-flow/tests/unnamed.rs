//! Checks the way of data into a function that runs without its name, such as the `from` of an
//! `x.into()`.

mod support;

use support::{all_are_found, none_are_found};

const OWN: &str = "
    struct Id { text: String, size: usize, other: String }
    struct P { name: String } struct Row { text: String } struct Key { text: String }
    impl From<Row> for Id { fn from(row: Row) -> Id { sqlx::query(&row.text); Id { text: x(), size: 0, other: x() } } }
    impl From<Key> for Id { fn from(key: Key) -> Id { Id { size: key.text.len(), text: key.text, other: x() } } }
    impl TryFrom<Vec<Key>> for Id { type Error = E; fn try_from(all: Vec<Key>) -> Result<Id, E> { Ok(Id { text: all[0].text.clone(), size: 1, other: x() }) } }
    impl FromStr for Id { type Err = E; fn from_str(text: &str) -> Result<Id, E> { Ok(Id { text: text.to_owned(), size: 1, other: x() }) } }
    fn make(id: impl Into<Id>) { let id: Id = id.into(); }";

fn with_own(codes: &[&str]) -> Vec<String> {
    let one = |code: &&str| format!("{OWN} f {{ {code} }}");
    codes.iter().map(one).collect()
}

#[test]
fn data_goes_into_it() {
    let codes = with_own(&[
        "let id: Id = Row { text: p.name }.into();",
        "make(Row { text: p.name });",
        "let id: Id = Key { text: p.name }.into(); sqlx::query(&id.text);",
        "let id: Id = vec![Key { text: p.name }].try_into()?; sqlx::query(&id.text);",
        "let id: Id = p.name.parse()?; sqlx::query(&id.text);",
        "let id = p.name.parse::<Id>().unwrap(); sqlx::query(&id.text);",
        // These go to the standard library.
        "let text: String = p.name.into(); sqlx::query(&text);",
        "let text: Box<str> = p.name.into(); sqlx::query(&text);",
        // Nobody knows where this goes.
        "let id = lib::load(p.name).into(); sqlx::query(&id.text);",
    ]);
    let codes: Vec<&str> = codes.iter().map(String::as_str).collect();
    all_are_found(&codes);
}

#[test]
fn only_what_it_gives_has_the_data() {
    let codes = with_own(&[
        "let id: Id = Row { text: p.name.len().to_string() }.into();",
        "make(Key { text: p.name });",
        "let id: Id = Key { text: p.name }.into(); sqlx::query(&id.other);",
        "let id: Id = vec![Key { text: p.name }].try_into()?; sqlx::query(&id.other);",
        "let id: Id = p.name.parse()?; sqlx::query(&id.other);",
        "let id = p.name.parse::<Id>().unwrap(); sqlx::query(&id.other);",
        // Nobody knows which `from` that is.
        "let id: Id = lib::make(p.name).into(); sqlx::query(x());",
    ]);
    let codes: Vec<&str> = codes.iter().map(String::as_str).collect();
    none_are_found(&codes);
}
