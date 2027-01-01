//! What the text of an own error shows, such as `#[error("no {0}")]` of `thiserror`.

mod support;

use support::{full, look, sql, work_time};
use zeroday_ast::{Package, Project};
use zeroday_flow::{Options, find_routes, value_of};

const OWN: &str = "
    use std::fmt; use axum::extract::Query; use thiserror::Error;
    pub struct Fault { text: String, code: u8 }
    fn check(name: String) -> Result<u8, String> { Err(name) }
    fn find(name: String) -> Result<u8, Fault> { Err(Fault { text: name, code: 1 }) }
    fn see<T>(x: T) { sqlx::query(x); }";

/// How many routes there are, if `go` can give an error.
fn count(code: &str) -> usize {
    let code = format!("{OWN}\n{}", full(code));
    let package = Package {
        name: "app".to_owned(),
        dependencies: [
            "axum",
            "derive_more",
            "displaydoc",
            "lib",
            "sqlx",
            "thiserror",
        ]
        .map(str::to_owned)
        .into(),
        ..Package::default()
    };
    let files = vec![("src/lib.rs".to_owned(), zeroday_rust::read(code))];
    let project = Project::new(files, vec![package], zeroday_libraries::known());
    let taint = sql().through_errors();
    find_routes(&project, &taint, Options::default())
        .routes
        .len()
}

#[track_caller]
fn each_has(expected: usize, codes: &[String]) {
    let wrong = codes.iter().filter(|code| count(code) != expected);
    let wrong: Vec<&str> = wrong.map(String::as_str).collect();
    assert!(
        wrong.is_empty(),
        "should have {expected}:\n{}",
        wrong.join("\n")
    );
}

/// The name of a visitor gets into a `Bad`, and `see` gets the text of that.
fn shown(ty: &str, make: &str) -> String {
    uses(ty, make, "see(e.to_string())")
}

fn uses(ty: &str, make: &str, see: &str) -> String {
    format!(
        "{ty} fn go(name: String) -> Result<u8, Bad> {{ {make} }}
         f {{ if let Err(e) = go(p.name) {{ {see} }} }}"
    )
}

/// An error with one text for each of three cases.
fn bad(text: &str, other: &str) -> String {
    format!(
        "#[derive(Debug, Error)] pub enum Bad {{
            #[error({text})] Text(String),
            #[error({other})] Other {{ name: String, code: u8 }},
            #[error(\"gone\")] Gone }}"
    )
}

const MAKE: &str = "Err(Bad::Text(name))";
const MAKE_OTHER: &str = "Err(Bad::Other { name, code: 1 })";

#[test]
fn a_text_only_has_the_fields_that_it_names() {
    let shows = [
        "\"no {0}\"",
        "\"{0:?}\"",
        "\"{0:>8}\"",
        "\"{{{0}}}\"",
        "r\"{0}\"",
        "\"{self:?}\"",
        "\"no {self:#?}\"",
        "\"{MAX} {self:>8?}\"",
        "\"{self}\"",
        "\"{self:x}\"",
    ];
    let shows_later = [
        "\"no {}\", .0",
        "\"no {}\", .0.trim()",
        "\"no {}\", &.0[..3]",
        "\"no {}\", short(.0)",
        "\"no {x}\", x = .0",
        "\"no {}\", self",
        "\"no {}\", self.text()",
        "transparent",
        "fmt = show",
        "concat!(\"no \", \"{0}\")",
    ];
    let shows = shows.iter().chain(&shows_later);
    let shows: Vec<_> = shows.map(|x| shown(&bad(x, "\"b\""), MAKE)).collect();
    each_has(1, &shows);
    let hides = [
        "\"try again\"",
        "\"\"",
        "\"no {{0}}\"",
        "\"no {}\", MAX",
        "\"no {}\", limit()",
        "\"no {MAX}\"",
        "r\"{{0}}\"",
        "\"no {{self:?}}\"",
        "\"no {self_time:?}\"",
    ];
    let hides: Vec<_> = hides
        .iter()
        .map(|x| shown(&bad(x, "\"b {name}\""), MAKE))
        .collect();
    each_has(0, &hides);
    // The fields with a name.
    let other = |text: &str| shown(&bad("\"{0}\"", text), MAKE_OTHER);
    let shows = [
        "\"{name}\"",
        "\"{name:?}\"",
        "\"{}\", .name",
        "\"{}\", self.name",
    ];
    each_has(1, &shows.map(other));
    each_has(
        0,
        &["\"{code}\"", "\"{}\", .code", "\"{}\", self.code"].map(other),
    );
}

/// Every way to make a text out of an error.
#[test]
fn each_way_to_a_text() {
    let hidden = bad("\"try again\"", "\"{name}\"");
    let texts = [
        "see(e.to_string())",
        "see(format!(\"{e}\"))",
        "see(format!(\"no {}\", e))",
        "see(format!(\"no {0}\", &e))",
        "see(format!(\"{e:#}\"))",
        "let e = Box::new(e); see(e.to_string())",
        "let e = std::sync::Arc::new(e); see(format!(\"{e}\"))",
        "let mut s = String::new(); write!(s, \"{e}\"); see(s)",
        "see(anyhow::anyhow!(\"no {e}\"))",
        "see(text(&e))",
        "see(e.text())",
        "match e { Bad::Gone => {} other => see(other.to_string()) }",
    ];
    let more = "fn text(e: &Bad) -> String { format!(\"no {e}\") }
        impl Bad { fn text(&self) -> String { self.to_string() } }";
    let texts = texts.map(|see| uses(&format!("{hidden} {more}"), MAKE, see));
    each_has(0, &texts);
    let shows = texts.map(|code| code.replace("try again", "try {0}"));
    each_has(1, &shows);
    // These are no texts, or not the one of the attribute.
    let others = [
        "see(e)",
        "see(format!(\"{e:?}\"))",
        "see(format!(\"{e} {e:?}\"))",
        "if let Bad::Text(x) = e { see(x) }",
    ];
    each_has(1, &others.map(|see| uses(&hidden, MAKE, see)));
}

/// If nobody knows the case, the texts of all of them count.
#[test]
fn an_error_of_any_case() {
    let make = "Err(lib::make(name))";
    each_has(1, &[shown(&bad("\"a\"", "\"{name}\""), make)]);
    each_has(0, &[shown(&bad("\"a\"", "\"b\""), make)]);
    each_has(
        1,
        &[shown(&bad("\"a\"", "\"b\""), make).replace("enum Bad", "enum Other")],
    );
}

#[test]
fn other_places_for_the_attribute() {
    let shows = [
        "#[derive(Debug, Error)] #[error(\"no {name}\")] pub struct Bad { name: String }",
        "#[derive(Debug, Error)] #[error(\"no {}\", .name)] pub struct Bad { name: String }",
        "#[derive(Debug, Error)] #[error(transparent)] pub struct Bad { name: String }",
        "#[derive(Debug, thiserror::Error)] #[error(\"a {name}\")] pub struct Bad { name: String }",
        "#[derive(Debug, thiserror_no_std::Error)] #[error(\"a {name}\")] pub struct Bad { name: String }",
        "#[derive(derive_more::Display)] #[display(\"no {name}\")] pub struct Bad { name: String }",
        "#[derive(derive_more::Display)] #[display(fmt = \"no {}\", name)] pub struct Bad { name: String }",
        "#[derive(derive_more::Display)] #[display(fmt = \"no {}\", \"self.name\")] pub struct Bad { name: String }",
        "#[cfg_attr(feature = \"std\", derive(Error))] #[cfg_attr(feature = \"std\", error(\"no {name}\"))] pub struct Bad { name: String }",
        // A method with the name of a field can give all of it.
        "#[derive(Debug, Error)] #[error(\"no {}\", self.code())] pub struct Bad { name: String, code: u8 }",
        // Two of them, and nobody knows which one is there.
        "#[cfg(a)] #[derive(Error)] #[error(\"no\")] pub struct Bad { name: String }
         #[cfg(b)] #[derive(Error)] #[error(\"no {name}\")] pub struct Bad { name: String }",
        // These say nothing about the text.
        "#[derive(Debug)] pub struct Bad { name: String }",
        "#[derive(Debug)] #[error(\"no\")] pub struct Bad { name: String }",
        "#[derive(Debug, derive_more::Error, derive_more::Display)] #[error(ignore)] pub struct Bad { name: String }",
        "#[derive(derive_more::Display)] #[display(bound(T: Show))] pub struct Bad { name: String }",
        // The macro is an own one.
        "#[derive(crate::own::Error)] #[error(\"no\")] pub struct Bad { name: String }",
    ];
    let make = "Err(Bad { name })";
    each_has(1, &shows.map(|ty| shown(ty, make)));
    let hides = [
        "#[derive(Debug, Error)] #[error(\"no {code}\")] pub struct Bad { name: String, code: u8 }",
        "#[derive(derive_more::Display)] #[display(\"no\")] pub struct Bad { name: String }",
        "#[derive(derive_more::Display)] #[display(fmt = \"no {}\", code)] pub struct Bad { name: String, code: u8 }",
        "#[cfg_attr(feature = \"std\", derive(Error))] #[cfg_attr(feature = \"std\", error(\"no\"))] pub struct Bad { name: String }",
        "#[derive(Debug, thiserror_no_std::Error)] #[error(\"no\")] pub struct Bad { name: String }",
        "use thiserror::Error as Fails; #[derive(Fails)] #[error(\"no\")] pub struct Bad { name: String }",
        "mod all { pub use thiserror::Error as Fails; } use all::*; #[derive(Fails)] #[error(\"no\")] pub struct Bad { name: String }",
        "#[derive(Error, lib::Error)] #[error(\"no\")] pub struct Bad { name: String }",
    ];
    each_has(0, &hides.map(|ty| shown(ty, make)));
    // In the text, the name of a field has no `r#`.
    let raw = |text: &str| {
        let ty = format!(
            "#[derive(Error)] #[error({text})] pub struct Bad {{ r#type: String, code: u8 }}"
        );
        shown(&ty, "Err(Bad { r#type: name, code: 1 })")
    };
    each_has(
        1,
        &["\"{type}\"", "\"{}\", .r#type", "\"{}\", self.r#type"].map(raw),
    );
    each_has(0, &[raw("\"{code}\"")]);
    // A field can really have the name `_0`.
    let ty = "#[derive(Debug, Error)] #[error(\"a {_0}\")] pub struct Bad { _0: String, name: u8 }";
    each_has(1, &[shown(ty, "Err(Bad { _0: name, name: 1 })")]);
}

/// `derive_more` has names such as `_0`, and a text above the enum.
#[test]
fn the_names_of_derive_more() {
    let ty = |above: &str, text: &str| {
        format!(
            "use derive_more::Display; #[derive(Debug, Display)] {above} pub enum Bad {{ {text} Text(String), #[display(\"b\")] Gone }}"
        )
    };
    let shows = [
        ty("", "#[display(\"no {_0}\")]"),
        ty("", "#[display(\"no {}\", _0)]"),
        ty("", "#[display(fmt = \"no {}\", _0)]"),
        ty("", "#[display(fmt = \"no {}\", \"_0.trim()\")]"),
        // Without a text, it is the one of the only field.
        ty("", ""),
        ty("#[display(\"bad: {_variant}\")]", ""),
        ty("#[display(\"bad: {_0}\")]", ""),
        ty("#[display(\"bad: {}\", _variant)]", ""),
        ty(
            "#[display(\"bad: {}\", _variant)]",
            "#[display(\"no {_0}\")]",
        ),
        ty("#[display(\"bad: {_variant}\")]", "#[display(\"no {_0}\")]"),
        // Nobody can read this one.
        ty(
            "#[display(\"bad\")]",
            "#[display(concat!(\"no \", \"{_0}\"))]",
        ),
    ];
    each_has(1, &shows.map(|ty| shown(&ty, MAKE)));
    let hides = [
        ty("", "#[display(\"no\")]"),
        ty("#[display(\"bad\")]", ""),
        ty("#[display(\"bad: {_variant}\")]", "#[display(\"no\")]"),
    ];
    each_has(0, &hides.map(|ty| shown(&ty, MAKE)));
}

/// Only the number of a tuple can have a `_` in front that is not in its name.
#[test]
fn a_field_with_a_line_in_front() {
    let ty = |text: &str| {
        let ty = format!(
            "#[derive(derive_more::Display)] #[display({text})] pub struct Bad {{ name: u8, _name: String }}"
        );
        shown(&ty, "Err(Bad { name: 1, _name: name })")
    };
    each_has(
        1,
        &["\"no {_name}\"", "\"no {}\", _name", "\"{_name} {name}\""].map(ty),
    );
    each_has(0, &["\"no {name}\"", "\"no {}\", name"].map(ty));
}

/// A `{self:?}` shows what `{e:?}` does.
#[test]
fn a_text_with_all_of_it() {
    let ty = |text: &str| {
        format!(
            "#[derive(Debug, Error)] #[error({text})] pub struct Bad {{ name: String, code: u8 }}"
        )
    };
    let make = "Err(Bad { name, code: 1 })";
    let all = "\"no {self:?}\"";
    // An own `Debug` can leave out a field.
    let by_hand = |body: &str| {
        let own = format!(
            "impl fmt::Debug for Bad {{ fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {{ {body} }} }}"
        );
        format!("{} {own}", ty(all).replace("Debug, ", ""))
    };
    let shows = [
        ty(all),
        ty(all)
            .replace("Debug, Error", "Debug, derive_more::Display")
            .replace("#[error", "#[display"),
        // Nobody knows what these show.
        ty(all).replace("Debug, ", ""),
        ty(all).replace("Debug, ", "lib::Debug, "),
        by_hand("write!(f, \"no {}\", self.name)"),
        by_hand("write!(f, \"{} {}\", self.code, self.name)"),
        by_hand("lib::write(self, f)"),
    ];
    each_has(1, &shows.map(|ty| shown(&ty, make)));
    let hides = [
        by_hand("write!(f, \"no {}\", self.code)"),
        by_hand("f.debug_struct(\"Bad\").field(\"code\", &self.code).finish()"),
    ];
    each_has(0, &hides.map(|ty| shown(&ty, make)));

    // It is the text of one case, and the `Debug` is the one of all of them.
    let cases = bad(all, "\"b\"");
    each_has(
        1,
        &[shown(&cases, MAKE), shown(&bad("\"b\"", all), MAKE_OTHER)],
    );
    each_has(0, &[shown(&cases, MAKE_OTHER)]);
    let above = cases
        .replace("#[error(\"no {self:?}\")] Text", "Text")
        .replace(
            "#[derive(Debug, Error)]",
            "#[derive(Debug, derive_more::Display)] #[display(\"no {self:?}\")]",
        )
        .replace("#[error", "#[display");
    each_has(1, &[shown(&above, MAKE), shown(&above, MAKE_OTHER)]);
    let by_hand = |pattern: &str, text: &str| {
        let own = format!(
            "impl fmt::Debug for Bad {{ fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {{
                match self {{ Bad::Text({pattern}) => f.write_str({text}), Bad::Other {{ name, .. }} => f.write_str(name), _ => Ok(()) }} }} }}"
        );
        format!("{} {own}", bad(all, all).replace("Debug, ", ""))
    };
    let both = [MAKE, MAKE_OTHER];
    each_has(1, &both.map(|make| shown(&by_hand("x", "x"), make)));
    let only_other = by_hand("_", "\"no\"");
    each_has(1, &[shown(&only_other, MAKE_OTHER)]);
    each_has(0, &[shown(&only_other, MAKE)]);

    // Each field has a `Debug` of its own.
    let inside = |derive: &str, field: &str| {
        let ty = format!(
            "pub struct Part {{ name: String, code: u8 }}
             impl fmt::Debug for Part {{ fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {{ write!(f, \"{{}}\", self.{field}) }} }}
             {derive} #[error(\"no {{self:?}}\")] pub struct Bad {{ part: Part }}"
        );
        shown(&ty, "Err(Bad { part: Part { name, code: 1 } })")
    };
    let usual = "#[derive(Debug, Error)]";
    each_has(
        0,
        &[
            inside(usual, "code"),
            inside("#[derive(std::fmt::Debug, Error)]", "code"),
        ],
    );
    each_has(
        1,
        &[
            inside(usual, "name"),
            // These can take a function for each field.
            inside(
                "#[derive(derivative::Derivative, Error)] #[derivative(Debug)]",
                "code",
            ),
            inside("#[derive(derive_more::Debug, Error)]", "code"),
            inside(
                "#[cfg_attr(a, derive(Debug))] #[cfg_attr(b, derive(lib::Debug))] #[derive(Error)]",
                "code",
            ),
        ],
    );
}

/// Others have a `Display` too, and we do not know what `{part.text}` is for them.
#[test]
fn a_text_of_another_library() {
    let ty = |derive: &str, text: &str| {
        format!(
            "use lib::Display as Shows; #[derive(Debug, {derive})] {text}\n pub struct Bad {{ name: String }}"
        )
    };
    let make = "Err(Bad { name })";
    let shows = [
        ty("parse_display::Display", "#[display(\"{name.0}\")]"),
        ty("parse_display::Display", "#[display(\"no\")]"),
        ty("Shows", "#[display(\"no\")]"),
        ty("Both", "#[display(\"no\")]").replace("lib::Display as Shows;", "all::*; mod all { #[cfg(a)] pub use derive_more::Display as Both; #[cfg(b)] pub use lib::Display as Both; }"),
        ty("Display", "#[display(\"no\")]"),
        ty("lib::Error", "#[error(\"no\")]"),
        ty("Error, Shows", "#[display(\"no\")]"),
        // The attribute is for the other one.
        ty("Error, lib::EnumDisplay", "#[display(\"no\")]"),
        ty("derive_more::Display", "#[error(\"no\")]"),
        ty("Error", "/// no"),
        // Nobody knows which of the two is there.
        ty(
            "Clone",
            "#[cfg_attr(a, derive(Error), error(\"no\"))] #[cfg_attr(b, derive(Shows))]",
        ),
        // A field in a field, if a library can do that at some time.
        ty("Error", "#[error(\"{name.0}\")]"),
    ];
    each_has(1, &shows.map(|ty| shown(&ty, make)));
    let hides = [
        ty("Text", "#[display(\"no\")]").replace(
            "lib::Display as Shows;",
            "derive_more::Display as Text; use lib::*;",
        ),
        ty("Error", "#[error(\"no\")]"),
        ty(
            "derive_more::Error, derive_more::Display",
            "#[display(\"no\")]",
        ),
        ty("derive_more::with_trait::Display", "#[display(\"no\")]"),
        ty("Error, derive_more::Display", "#[display(\"no\")]"),
        ty("Error, displaydoc::Display", "/// no"),
        ty(
            "Clone",
            "#[cfg_attr(a, derive(Error), error(\"no\"))] #[cfg_attr(b, derive(displaydoc::Display))] /// no",
        ),
    ];
    each_has(0, &hides.map(|ty| shown(&ty, make)));
}

/// This is no error, so a normal rule sees it too.
#[test]
fn a_value_with_a_text_of_another_library() {
    let code = |library: &str, text: &str| {
        let code = format!(
            "{OWN} struct Part {{ text: String }}
             #[derive({library}::Display)] #[display(\"{text}\")] struct Search {{ part: Part, code: u8 }} {}",
            full("f { see(Search { part: Part { text: p.name }, code: 1 }.to_string()) }")
        );
        look(&sql(), &code).routes.len()
    };
    assert_eq!(code("parse_display", "select {part.text}"), 1);
    assert_eq!(code("derive_more", "select {part}"), 1);
    assert_eq!(code("derive_more", "select {self:?}"), 1);
    assert_eq!(code("derive_more", "select {code}"), 0);
}

/// With `displaydoc`, the docs are the text.
#[test]
fn a_text_in_the_docs() {
    let ty = |docs: &str| {
        format!(
            "#[derive(Debug, displaydoc::Display)] pub enum Bad {{
                /// it is {{0}}
                Other(u8), // {{0}}
                {docs}
                Text(String), /// gone
                Gone }}"
        )
    };
    let shows = [
        ty("/// no {0}"),
        ty("/// no {0}\n/// at all"),
        ty("/// no\n #[allow(dead_code)] /// it is {0}"),
        ty("/** no {0:?} */"),
        // Docs are an attribute.
        ty("#[doc = \"no {0}\"]"),
        ty("#[doc = \"no {0}\"]").replace("#[derive", "/// All that can go wrong.\n#[derive"),
        ty("#[doc = include_str!(\"no.md\")]"),
        ty("/// no\n#[doc = include_str!(\"no.md\")]"),
        ty("#[doc(hidden)]").replace("#[derive", "/// All that can go wrong.\n#[derive"),
        // This does not compile, so it is something that we do not know.
        ty(""),
        ty("/// no").replace("displaydoc::Display", "Clone"),
    ];
    each_has(1, &shows.map(|ty| shown(&ty, MAKE)));
    let hides = [
        ty("/// no"),
        ty("/// no\n// {0}"),
        ty("#[doc = \"no\"]"),
        ty("/// no\n#[doc(hidden)]"),
        ty("/// no").replace("Debug,", "Debug, thiserror::Error,"),
        ty("/// no\n #[allow(dead_code)]"),
    ];
    each_has(0, &hides.map(|ty| shown(&ty, MAKE)));
}

/// `#[error("no {0}")]` shows the text of another error, and that can hide something too.
#[test]
fn an_error_in_an_error() {
    let ty = |outer: &str, inner: &str| {
        format!(
            "#[derive(Debug, Error)] pub enum Bad {{ #[error({outer})] In(Inner), #[error(\"b\")] Gone }}
             #[derive(Debug, Error)] pub enum Inner {{ #[error({inner})] Text(String), #[error(\"c\")] Gone }}"
        )
    };
    let make = "Err(Bad::In(Inner::Text(name)))";
    each_has(
        1,
        &[
            shown(&ty("transparent", "\"{0}\""), make),
            shown(&ty("\"a {0}\"", "\"{0}\""), make),
            shown(&ty("\"a {0:?}\"", "\"no\""), make),
            shown(&ty("\"a {}\", .0.text()", "\"no\""), make),
        ],
    );
    each_has(
        0,
        &[
            shown(&ty("transparent", "\"no\""), make),
            shown(&ty("\"a {0}\"", "\"no\""), make),
            shown(&ty("\"a\"", "\"{0}\""), make),
            shown(&ty("transparent", "\"no\""), make).replace("In(Inner)", "In(Box<Inner>)"),
        ],
    );
    // One that has itself in it.
    let itself = |text: &str| {
        shown(
            &format!(
                "#[derive(Error)] pub enum Bad {{ #[error(\"a {{0}}\")] In(Box<Bad>), #[error({text})] Text(String) }}"
            ),
            "Err(Bad::In(Box::new(Bad::Text(name))))",
        )
    };
    each_has(1, &[itself("\"{0}\"")]);
}

/// A `?`, a `from` and a case as a function all say which case the new error is.
#[test]
fn a_new_error_is_one_case() {
    let ty = |db: &str, other: &str| {
        format!(
            "#[derive(Debug, Error)] pub enum Bad {{
                #[error({db})] Db(#[from] Fault), #[error({other})] Text(String),
                #[error(\"{{name}}\")] Io {{ #[from] source: std::io::Error, name: String }} }}"
        )
    };
    let makes = [
        "find(name)?; Ok(1)",
        "Ok(find(name)?)",
        "find(name).map_err(Bad::Db)?; Ok(1)",
        "find(name).map_err(Bad::from)",
        "find(name).map_err(|e| Bad::Db(e))",
        "find(name).map_err(|e| Bad::from(e))",
        "match find(name) { Ok(x) => Ok(x), Err(e) => Err(e.into()) }",
        "match find(name) { Ok(x) => Ok(x), Err(e) => Err(Bad::from(e)) }",
    ];
    each_has(0, &makes.map(|make| shown(&ty("\"no\"", "\"{0}\""), make)));
    each_has(1, &makes.map(|make| shown(&ty("\"{0}\"", "\"no\""), make)));
    // The old error keeps its fields.
    let see = |field: &str| format!("if let Bad::Db(x) = e {{ see(x.{field}) }}");
    let of_field = |field| makes.map(|make| uses(&ty("\"no\"", "\"no\""), make, &see(field)));
    each_has(0, &of_field("code"));
    each_has(1, &of_field("text"));
    // An own `from` can do anything.
    let own = "impl From<Fault> for Bad { fn from(x: Fault) -> Self { Bad::Text(x.text) } }";
    let own = format!(
        "{} {own}",
        ty("\"no\"", "\"{0}\"").replace("#[from] Fault", "Fault")
    );
    each_has(1, &[shown(&own, makes[0]), shown(&own, makes[3])]);
    // Here we do not know the type of the old error, or which case it gets into.
    let open = ty("\"no\"", "\"{0}\"");
    each_has(1, &[shown(&open, "Err(name)?")]);
    let more = open.replace("Db(#[from] Fault)", "Db(#[from] lib::Fault)");
    each_has(1, &[shown(&more, makes[0])]);
    // `derive_more` writes one for each case with one field.
    let more = "#[derive(derive_more::Display, derive_more::From)] pub enum Bad {
        #[display(\"no\")] Db(Fault), #[display(\"{_0}\")] Text(String) }";
    each_has(0, &[shown(more, makes[0]), shown(more, makes[6])]);
    each_has(1, &[shown(more, "check(name)?; Ok(1)")]);
    // With two fields it needs both, so somebody else wrote this one.
    let two = more.replace("Db(Fault)", "Db(Fault, u8)");
    each_has(1, &[shown(&format!("{two} from_all!(Bad);"), makes[0])]);
}

#[test]
fn an_error_with_more_than_one_from() {
    let ty = "pub struct Of<T> { text: String, x: T }
        fn load(name: String) -> Result<u8, Of<u8>> { Err(Of { text: name, x: 1 }) }
        fn get(name: String) -> Result<String, Fault> { Ok(name) }
        #[derive(Debug, Error)] pub enum Bad {
            #[error(\"no\")] Small(#[from] Of<u8>), #[error(\"{0}\")] Large(#[from] Of<u16>),
            #[error(\"no\")] Db(#[from] Fault), #[error(\"{0}\")] Text(#[from] String) }";
    let load = "load(name)?; Ok(1)";
    each_has(0, &[shown(ty, load)]);
    each_has(
        1,
        &[shown(&ty.replace("<u8, Of<u8>>", "<u8, Of<u16>>"), load)],
    );
    let own = "impl From<Of<u8>> for Bad { fn from(x: Of<u8>) -> Self { Bad::Text(x.text) } }";
    let own = format!("{} {own}", ty.replace("#[from] Of<u8>", "Of<u8>"));
    let own = own.replace("\"{0}\")] Large", "\"no\")] Large");
    let makes = [
        load,
        "load(name).map_err(Bad::from)",
        "load(name).map_err(|e| Bad::from(e))",
        "load(name).map_err(|e| e.into())",
        "load(name).map_err(Into::into)",
    ];
    each_has(1, &makes.map(|make| shown(&own, make)));
    // This is about what is in the `Ok`.
    each_has(1, &[shown(ty, "Err(get(name).map(Bad::from)?)")]);
}

/// A rule can ask for all that `go` gives, and that must not change what comes after it.
#[test]
fn an_error_that_is_a_sink_too() {
    let ty = "#[derive(Debug, Error)] pub enum Bad { #[error(\"no\")] Db(#[from] Fault) }";
    for (field, expected) in [("text", 2), ("code", 1)] {
        let see = format!("if let Bad::Db(x) = e {{ see(x.{field}) }}");
        let code = full(&uses(ty, "find(name)?; Ok(1)", &see));
        let project = support::project(&format!("{OWN}\n{code}"));
        let go = value_of(project.named("crate::go"));
        let taint = sql().sink(go).through_errors();
        let found = find_routes(&project, &taint, Options::default());
        assert_eq!(found.routes.len(), expected, "{field}");
    }
}

/// The `Result` of a library can have an error that somebody chose.
#[test]
fn the_error_of_a_library() {
    for (ty, from_library) in [
        ("rusqlite::Result<u8, Fault>", false),
        ("anyhow::Result<u8, Fault>", false),
        ("sqlx::Result<u8, Fault>", false),
        ("Result<u8, Fault>", false),
        ("rusqlite::Result<u8>", true),
        ("diesel::QueryResult<u8>", true),
    ] {
        let code = |sql: &str, load: &str| {
            let ty = format!(
                "fn load(name: String) -> {ty} {{ Err(lib::made(name)) }}
                 #[derive(Debug, Error)] pub enum Bad {{
                    #[error({sql})] Sql(#[from] rusqlite::Error), #[error({sql})] Query(#[from] diesel::result::Error),
                    #[error({load})] Load(#[from] Fault) }}"
            );
            shown(&ty, "let x = load(name)?; Ok(x)")
        };
        let expected = [usize::from(from_library), usize::from(!from_library)];
        let found = [("\"{0}\"", "\"no\""), ("\"no\"", "\"{0}\"")];
        assert_eq!(
            found.map(|(sql, load)| count(&code(sql, load))),
            expected,
            "{ty}"
        );
    }
}

/// The same for a value that is no error, with a struct or a case that a method calls.
#[test]
fn a_case_as_a_function() {
    let own = "struct Row(String); struct Both((String, u8)); struct Any<T>(T); enum Q { Raw(String), Fixed(u8) }";
    let see = [
        ("p.names.into_iter().map(Row)", "x.0", 1),
        (
            "p.names.iter().cloned().map(Q::Raw)",
            "if let Q::Raw(y) = x { y }",
            1,
        ),
        (
            "p.names.iter().cloned().map(Q::Raw)",
            "if let Q::Fixed(y) = x { y }",
            0,
        ),
        ("p.names.into_iter().zip(ids).map(Both)", "x.0.0", 1),
        ("p.all.into_iter().map(Both)", "x.0.0", 1),
        ("Some(p.name).map(Row)", "x.0", 1),
        ("p.name.parse::<String>().map(Row)", "x.0", 1),
        ("lib::each(p.names, Row)", "x.0", 1),
        // Nobody knows what this one gives to `Any`.
        (
            "lib::each(Fault { text: p.name, code: 1 }, Any)",
            "x.0.code",
            1,
        ),
    ];
    for (all, x, expected) in see {
        let code = format!("{own} f {{ for x in {all} {{ see({x}) }} }}");
        assert_eq!(count(&code), expected, "{code}");
        let closure = |name: &str| (format!("map({name})"), format!("map(|y| {name}(y))"));
        let with_closure = ["Row", "Both", "Q::Raw"]
            .map(closure)
            .iter()
            .fold(code, |code, (from, to)| code.replace(from, to));
        assert_eq!(count(&with_closure), expected, "{with_closure}");
    }
}

/// The same for a `Display` that somebody wrote.
#[test]
fn a_text_that_is_written_by_hand() {
    let by_hand = |body: &str| {
        let ty = format!(
            "pub enum Bad {{ Text(String), Other {{ name: String, code: u8 }}, Gone }}
             impl fmt::Display for Bad {{ fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {{ {body} }} }}"
        );
        shown(&ty, MAKE)
    };
    let hides = [
        "write!(f, \"no\")",
        "match self { Bad::Text(_) => write!(f, \"no\"), Bad::Other { name, .. } => f.write_str(name), Bad::Gone => Ok(()) }",
        "match self { Self::Text(..) => write!(f, \"no\"), Self::Other { name, code: _ } => f.write_str(name), _ => Ok(()) }",
        "match *self { Bad::Text(_) | Bad::Gone => write!(f, \"no\"), Bad::Other { ref name, .. } => f.write_str(name) }",
        "match &*self { &Bad::Text(_) => write!(f, \"no\"), _ => Ok(()) }",
        "f.write_str(match self { Bad::Text(_) => \"no\", _ => \"gone\" })",
        "let text = match self { Bad::Text(_) => \"no\", _ => \"gone\" }; write!(f, \"{text}\")",
        "if let Bad::Other { name, .. } = self { return f.write_str(name); } write!(f, \"no\")",
        "use Bad::*; match self { Text(_) => write!(f, \"no\"), Other { name, .. } => f.write_str(name), Gone => Ok(()) }",
    ];
    each_has(0, &hides.map(by_hand));
    let shows = [
        "match self { Bad::Text(x) => write!(f, \"no {x}\"), _ => Ok(()) }",
        "match self { Bad::Text(x) => f.write_str(x), _ => Ok(()) }",
        "match self { Bad::Text(x) => x.fmt(f), _ => Ok(()) }",
        "match self { Bad::Text(x) if x.len() > 1 => fmt::Display::fmt(x, f), _ => Ok(()) }",
        "match self { Bad::Gone => Ok(()), other => write!(f, \"{}\", other.text()) }",
        "match self { x @ Bad::Text(_) => show(x, f), _ => Ok(()) }",
        "match self { Bad::Gone | Bad::Other { .. } => Ok(()), Bad::Text(x) => f.pad(x) }",
        "if let Bad::Text(x) = self { return f.write_str(x); } write!(f, \"no\")",
        "match self { Bad::Text(_) => write!(f, \"{self:?}\"), _ => Ok(()) }",
        "match self { Bad::Text(_) => show(self, f), _ => Ok(()) }",
        "match self.kind() { 1 => Ok(()), _ => write!(f, \"no\") }",
        "match self { lib::Any(x) => f.write_str(x), _ => Ok(()) }",
        "fmt::Debug::fmt(self, f)",
    ];
    each_has(1, &shows.map(by_hand));
    // Each system has its own text, or there is one for each `T`.
    let two = |first: &str, second: &str| {
        let one = |text: &str, attribute: &str| {
            format!(
                "{attribute} impl fmt::Display for Bad {{
                    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {{ f.write_str({text}) }} }}"
            )
        };
        let both = [one(first, "#[cfg(unix)]"), one(second, "#[cfg(windows)]")];
        let ty = format!("pub struct Bad {{ name: String }} {}", both.concat());
        shown(&ty, "Err(Bad { name })")
    };
    each_has(
        1,
        &[two("\"no\"", "&self.name"), two("&self.name", "\"no\"")],
    );

    // Another build has the `Debug` of a macro, which shows all fields.
    let or_derived = |around: &str| {
        shown(
            &format!(
                "{around} #[derive(Error)] #[error(\"no {{self:?}}\")] pub struct Bad {{ name: String }}
                 #[cfg(not(a))] impl fmt::Debug for Bad {{
                     fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {{ f.write_str(\"no\") }} }}"
            ),
            "Err(Bad { name })",
        )
    };
    each_has(1, &[or_derived("#[cfg_attr(a, derive(Debug))]")]);
    each_has(0, &[or_derived("")]);

    // Which field a pattern has is not always clear.
    let of_struct = |fields: &str, make: &str, pattern: &str| {
        let ty = format!(
            "pub struct Bad {fields} impl fmt::Display for Bad {{
                fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {{ let {pattern} = self; f.pad(x) }} }}"
        );
        shown(&ty, make)
    };
    let named = |pattern| {
        of_struct(
            "{ name: String, code: u8 }",
            "Err(Bad { name, code: 1 })",
            pattern,
        )
    };
    let tuple = |pattern| of_struct("(u8, u8, String);", "Err(Bad(1, 2, name))", pattern);
    each_has(
        0,
        &[
            named("Bad { code: x, .. }"),
            tuple("Bad(_, x, _)"),
            tuple("Bad(_, x, ..)"),
        ],
    );
    each_has(
        1,
        &[
            named("Bad { name: x, .. }"),
            tuple("Bad(_, _, x)"),
            tuple("Bad(.., x)"),
        ],
    );
    // This can be another name for a `Bad`, or a macro that takes it apart.
    each_has(1, &[named("lib::Any { code: x, .. }")]);
}

/// Twice as many cases or uses must not take more than about twice as long.
#[test]
fn an_error_with_many_cases() {
    let time = |cases: usize, uses: usize| {
        let all: String = (0..cases)
            .map(|n| format!("#[error(\"no {{0}}\")] C{n}(String), "))
            .collect();
        let see = "see(e.to_string());".repeat(uses);
        let code = format!(
            "{OWN} #[derive(Error)] pub enum Bad {{ {all} #[error(\"no\")] Text(String) }}
             fn go(name: String) -> Result<u8, Bad> {{ {MAKE} }} {}",
            full(&format!("f {{ if let Err(e) = go(p.name) {{ {see} }} }}"))
        );
        let taint = sql().through_errors();
        work_time(|| assert_eq!(look(&taint, &code).routes.len(), 0))
    };
    let (few, many) = (time(200, 50), time(800, 50));
    assert!(many < few * 12, "{few:?} {many:?}");
    let (few, many) = (time(50, 100), time(50, 400));
    assert!(many < few * 12, "{few:?} {many:?}");
}

/// Each case has an error with as many cases, and each of those too.
#[test]
fn many_cases_in_many_cases() {
    let time = |cases: usize| {
        let ty = |name: &str, field: &str| {
            let cases = (0..cases).map(|n| format!("#[error(\"{{0}}\")] C{n}({field}), "));
            let cases: String = cases.collect();
            format!("#[derive(Error)] pub enum {name} {{ {cases} }} ")
        };
        let types = [
            ty("Bad", "Second"),
            ty("Second", "Third"),
            ty("Third", "u8"),
        ];
        let see = "see(e.to_string());".repeat(20);
        let code = format!(
            "{OWN} {} fn go(name: String) -> Result<u8, Bad> {{ Err(lib::make(name)) }} {}",
            types.concat(),
            full(&format!("f {{ if let Err(e) = go(p.name) {{ {see} }} }}"))
        );
        let taint = sql().through_errors();
        work_time(|| drop(look(&taint, &code)))
    };
    let (few, many) = (time(15), time(60));
    assert!(many < few * 16, "{few:?} {many:?}");
}
