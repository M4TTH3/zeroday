//! Checks how the text of a `format!` is taken apart. The code comes from the Rust reader.

use zeroday_ast::{FormatPart, Kind};

/// The parts of the second argument. A value is its number and its style.
fn parts(args: &str) -> Vec<String> {
    parts_in(&format!("write!(to, {args})"))
}

fn parts_in(code: &str) -> Vec<String> {
    let tree = zeroday_rust::read(format!("fn f() {{ {code}; }}"));
    let args = tree.nodes().find_map(|id| match tree.kind(id) {
        Kind::Macro { args, .. } => Some(args),
        _ => None,
    });
    let parts = tree.format_parts(args.unwrap(), 1);
    let show = |part: &FormatPart| match part {
        FormatPart::Text(text) => (*text).to_owned(),
        FormatPart::Value { arg, style } => {
            format!(
                "<{}{style}>",
                arg.map_or("-".to_owned(), |arg| arg.to_string())
            )
        }
    };
    parts.iter().map(show).collect()
}

#[test]
fn a_text_has_parts() {
    for (args, expected) in [
        ("\"a {} b {:?}\", x, y", &["a ", "<2>", " b ", "<3?>"][..]),
        ("\"{1}{}{0:>5}\", x, y", &["<3>", "<2>", "<2>5>"]),
        // The names in the text come last.
        ("\"{name}{}{name:?}\", x", &["<3>", "<2>", "<4?>"]),
        ("\"{a}{}\", x, a = y", &["<3>", "<2>"]),
        ("\"{:.*}{}\", 2, x, y", &["<3.*>", "<4>"]),
        ("\"{:w$}{}\", x, y", &["<2w$>", "<3>"]),
        ("\"{{{}}} }}\", x", &["{", "<2>", "}", " }"]),
        ("r#\"\"{}\"\"#, x", &["\"", "<2>", "\""]),
        ("\"\\u{e9}{}\", x", &["\\u{e9}", "<2>"]),
        // Nothing is there for these.
        ("\"{}{}{5}\", x", &["<2>", "<->", "<->"]),
        ("\"\"", &[]),
        ("TEXT, x", &[]),
    ] {
        assert_eq!(parts(args), expected, "{args}");
    }
}

/// The `target` in the text is a variable, and not the name of the log.
#[test]
fn what_is_before_a_text_is_not_for_it() {
    for (code, expected) in [
        (
            "info!(target: \"a\", \"{target} {}\", x)",
            ["<3>", " ", "<2>"],
        ),
        ("info!(id = 1, \"{id} {}\", x)", ["<3>", " ", "<2>"]),
        ("info!(user, \"{id} {}\", x, id = 1)", ["<3>", " ", "<2>"]),
    ] {
        assert_eq!(parts_in(code), expected, "{code}");
    }
}
