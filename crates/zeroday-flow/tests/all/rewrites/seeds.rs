//! Small programs with a known answer.

/// Where data starts and where it ends, with room for rewrites between them.
pub struct Seed {
    pub name: &'static str,
    /// The type of the value that the rewrites get.
    pub ty: &'static str,
    /// Code that runs before the first value is read.
    pub before: &'static str,
    /// The first value, with untrusted data in it.
    pub start: &'static str,
    /// Makes the text that goes to the database out of the last value `v`.
    pub end: &'static str,
    /// Whether untrusted data gets there.
    pub is_bug: bool,
}

const fn bug(name: &'static str, ty: &'static str, start: &'static str, end: &'static str) -> Seed {
    let before = "";
    Seed {
        name,
        ty,
        before,
        start,
        end,
        is_bug: true,
    }
}

const fn fine(
    name: &'static str,
    ty: &'static str,
    start: &'static str,
    end: &'static str,
) -> Seed {
    Seed {
        is_bug: false,
        ..bug(name, ty, start, end)
    }
}

impl Seed {
    const fn after(self, before: &'static str) -> Seed {
        Seed { before, ..self }
    }
}

/// What the seeds and rewrites use.
pub const HEADER: &str = r#"
use axum::extract::Query;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::error::Error;
use std::fmt;
use std::ops::Deref;
use std::rc::Rc;
use std::str::FromStr;
use std::sync::{Arc, Mutex, OnceLock, RwLock, mpsc};

type Fault = Box<dyn Error + Send + Sync>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Params { pub name: String, pub sort: String, pub page: u32 }

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Pair { pub bad: String, pub good: String }

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Order { pub pair: Pair, pub note: String }

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Shape { Named(String), Known(String), Sized { width: u32, label: String } }

impl Default for Shape {
    fn default() -> Self { Shape::Known(String::new()) }
}

fn chance() -> bool { std::env::args().count() > 1 }

fn is_known(name: &str) -> bool { matches!(name, "name" | "age") }
"#;

const PAIR: &str = r#"Pair { bad: p.name, good: String::from("id") }"#;
const TUPLE: &str = r#"(p.name, String::from("id"))"#;
const ORDER: &str =
    r#"Order { pair: Pair { bad: p.name, good: String::from("id") }, note: String::from("n") }"#;

pub const SEEDS: &[Seed] = &[
    bug("text", "String", "p.name", "v"),
    bug(
        "text in a text",
        "String",
        r#"format!("a {}", p.name)"#,
        r#"format!("b {v}")"#,
    ),
    bug("a field", "Pair", PAIR, "v.bad"),
    bug("a field of a field", "Order", ORDER, "v.pair.bad"),
    bug("an element of a tuple", "(String, String)", TUPLE, "v.0"),
    bug(
        "a case of an enum",
        "Shape",
        "Shape::Named(p.name)",
        "match v { Shape::Named(x) => x, _ => String::new() }",
    ),
    bug(
        "a named field of a case",
        "Shape",
        "Shape::Sized { width: 1, label: p.name }",
        r#"if let Shape::Sized { label, .. } = v { label } else { String::from("a") }"#,
    ),
    bug("all inputs", "Params", "p", "v.name"),
    bug(
        "an option",
        "Option<String>",
        "Some(p.name)",
        "v.unwrap_or_default()",
    ),
    bug("a list", "Vec<String>", "vec![p.name]", r#"v.join(",")"#),
    bug(
        "a value that is only sometimes replaced",
        "String",
        "p.name",
        r#"{ let mut v = v; if chance() { v = String::from("a"); } v }"#,
    ),
    bug(
        "another field is replaced",
        "Pair",
        PAIR,
        r#"{ let mut v = v; v.good = String::from("a"); v.bad }"#,
    ),
    bug(
        "a check that does not help",
        "String",
        "p.name",
        r#"{ if v == "a" { return Ok(()); } v }"#,
    ),
    fine("another field", "Pair", PAIR, "v.good"),
    fine("another field of a field", "Order", ORDER, "v.pair.good"),
    fine("a field next to it", "Order", ORDER, "v.note"),
    fine(
        "another element of a tuple",
        "(String, String)",
        TUPLE,
        "v.1",
    ),
    fine(
        "another case of an enum",
        "Shape",
        "Shape::Named(p.name)",
        "match v { Shape::Known(x) => x, _ => String::new() }",
    ),
    fine("a number", "u32", "p.page", "v.to_string()"),
    fine(
        "a number in all inputs",
        "Params",
        "p",
        r#"format!("a {}", v.page)"#,
    ),
    fine(
        "a number out of a text",
        "String",
        "p.name",
        "v.parse::<u32>()?.to_string()",
    ),
    fine("a length", "String", "p.name", "v.len().to_string()"),
    fine("a fixed text", "String", r#"String::from("a")"#, "v").after(r#"println!("{}", p.name);"#),
    fine(
        "a value that is replaced",
        "String",
        "p.name",
        r#"{ let mut v = v; v = String::from("a"); v }"#,
    ),
    fine(
        "a field that is replaced",
        "Pair",
        PAIR,
        r#"{ let mut v = v; v.bad = String::from("a"); v.bad }"#,
    ),
    fine("checked at the start", "String", "p.name", "v")
        .after(r#"if !["name", "age"].contains(&p.name.as_str()) { return Err("no".into()); }"#),
    fine("checked at the start by a function", "String", "name", "v")
        .after(r#"let name = p.name; if !is_known(&name) { return Err("no".into()); }"#),
    fine(
        "checked at the end",
        "String",
        "p.name",
        r#"{ if v != "name" && v != "age" { return Ok(()); } v }"#,
    ),
    fine(
        "a checked field",
        "Pair",
        PAIR,
        r#"{ if !["name", "age"].contains(&v.bad.as_str()) { return Ok(()); } v.bad }"#,
    ),
    fine(
        "one of a few fixed texts",
        "String",
        "p.name",
        r#"match v.as_str() { "name" => String::from("name"), _ => String::from("age") }"#,
    ),
];
