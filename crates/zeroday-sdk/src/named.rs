//! Finds secrets by the name of what holds them, as in
//! `let password = String::from("...")`.

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;
use zeroday_ast::{Kind, Literal, NodeId, Tree};

use crate::secrets::is_like_a_secret;

static NAME: LazyLock<Regex> = LazyLock::new(|| {
    let words = "pass(word|wd|phrase)?|pwd|secret|token|credential|auth";
    let keys = "(api|access|private|signing|encryption|raw)_?key|^keys?$";
    Regex::new(&format!("(?i)({words}|{keys})")).expect("the pattern is valid")
});

/// A list of this many numbers can be a key.
const KEY_LENGTH: usize = 8;

/// The values in a file that belong to something with the name of a secret.
pub fn find(tree: &Tree) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    for id in tree.nodes() {
        for value in values(tree, id) {
            for part in tree.inside(value) {
                let span = tree.node(part).span;
                let mut range = span.start as usize..span.end as usize;
                let is_secret = match tree.kind(part) {
                    Kind::Literal(Literal::Text) => {
                        let text = tree.text(span);
                        range.start += text.find('"').map_or(0, |at| at + 1);
                        range.end = span.start as usize + text.rfind('"').unwrap_or(text.len());
                        let text = tree.source().get(range.clone()).unwrap_or_default();
                        text.len() >= 6 && is_like_a_secret(text)
                    }
                    Kind::List { items } => {
                        let is_number =
                            |&item: &NodeId| *tree.kind(item) == Kind::Literal(Literal::Number);
                        items.len() >= KEY_LENGTH && items.iter().all(is_number)
                    }
                    _ => false,
                };
                if is_secret {
                    found.push(range);
                }
            }
        }
    }
    found
}

/// What a piece of code gives to something with the name of a secret.
fn values(tree: &Tree, id: NodeId) -> Vec<NodeId> {
    let is_named = |id: NodeId| {
        let name = tree.kind(tree.name_node(id)).name();
        name.is_some_and(|name| NAME.is_match(tree.text(name)))
    };
    match tree.kind(id) {
        Kind::Global { value, .. } if is_named(id) => value.iter().copied().collect(),
        Kind::Named { value, .. } if is_named(id) => vec![*value],
        Kind::Let { pattern, value, .. } if is_named(*pattern) => value.iter().copied().collect(),
        Kind::Assign { target, value, .. } if is_named(*target) => vec![*value],
        Kind::Binary { left, right, .. } => match (is_named(*left), is_named(*right)) {
            (true, false) => vec![*right],
            (false, true) => vec![*left],
            _ => Vec::new(),
        },
        // `.password("...")`, `set("password", "...")` and
        // `var("PASSWORD").unwrap_or("...")`.
        Kind::MethodCall { receiver, args, .. }
            if is_named(id) || has_name(tree, args) || is_about_a_secret(tree, *receiver) =>
        {
            args.clone()
        }
        Kind::Call { callee, args } => {
            let segments = match tree.kind(*callee) {
                Kind::Path { segments, .. } => &segments[..],
                _ => &[],
            };
            let mut segments = segments.iter().map(|&part| tree.text(part));
            match segments.any(|part| NAME.is_match(part)) || has_name(tree, args) {
                true => args.clone(),
                false => Vec::new(),
            }
        }
        // `json!({ "password": "..." })`, which is read like a list.
        Kind::List { items: parts } | Kind::Macro { args: parts, .. } if has_name(tree, parts) => {
            parts.clone()
        }
        _ => Vec::new(),
    }
}

/// Whether one of these is a text such as `"DB_PASSWORD"`, or a name such as
/// `password` in `m!(password: "...")`.
fn has_name(tree: &Tree, nodes: &[NodeId]) -> bool {
    nodes.iter().any(|&node| {
        let span = tree.node(node).span;
        let text = tree.text(span);
        let after = tree.source()[span.end as usize..].trim_start();
        let is_key = matches!(tree.kind(node), Kind::Path { .. })
            && after.starts_with(':')
            && !after.starts_with("::");
        let is_word = |text: &str| {
            text.chars()
                .all(|c| c.is_alphanumeric() || "_-.".contains(c))
        };
        (is_key || *tree.kind(node) == Kind::Literal(Literal::Text))
            && is_word(text.trim_matches('"'))
            && NAME.is_match(text)
    })
}

/// Whether a chain of calls has a text such as `"DB_PASSWORD"` in it.
fn is_about_a_secret(tree: &Tree, mut node: NodeId) -> bool {
    loop {
        node = match tree.kind(node) {
            Kind::Call { args, .. } => return has_name(tree, args),
            Kind::MethodCall { args, .. } if has_name(tree, args) => return true,
            Kind::MethodCall { receiver, .. } => *receiver,
            Kind::OrReturn { value } => *value,
            _ => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::secrets::{find_in_code, hide};

    fn hidden(code: &str) -> String {
        let tree = zeroday_rust::read(code.to_owned());
        assert_eq!(tree.unread(), [], "{code}");
        hide(code, 0..code.len(), &find_in_code(&tree))
    }

    #[test]
    fn values_of_things_named_like_a_secret_are_hidden() {
        for code in [
            r#"const SIGNING_KEY: &[u8] = b"Winter2024";"#,
            r#"const PASSWORDS: [&str; 1] = ["Winter2024"];"#,
            r#"fn f() { let password = String::from("Winter2024"); }"#,
            r#"fn f() { A { secret: Secret::new("Winter2024") } }"#,
            r#"fn f() { self.token = "Winter2024".into(); }"#,
            r#"fn f() { env::var("DB_PASSWORD").unwrap_or("Winter2024".to_string()) }"#,
            r#"fn f() { if password == "Winter2024" {} }"#,
            r#"fn f() { map.insert("api_key", "Winter2024"); }"#,
            r##"fn f() { load(r#"{"password": "Winter2024"}"#) }"##,
            r#"fn f() { json!({ "a": { "password": String::from("Winter2024") } }) }"#,
            r#"fn f() { connect!(password: String::from("Winter2024")) }"#,
        ] {
            let result = hidden(code);
            assert!(!result.contains("Winter2024"), "{result}");
        }
        let bytes = "const RAW_KEY: [u8; 8] = [0x8f, 0x1a, 3, 4, 5, 6, 7, 8];";
        assert!(hidden(bytes).contains("= <hidden, "));
    }

    #[test]
    fn other_values_stay() {
        for code in [
            r#"const NAMES: [&str; 1] = ["Winter2024"];"#,
            r#"fn f() { let password = read("password.txt"); }"#,
            "const KEYS: [u8; 3] = [1, 2, 3];",
        ] {
            assert_eq!(hidden(code), code);
        }
    }

    /// Else the model would see other code than the compiler.
    #[test]
    fn a_comment_cannot_hide_code() {
        for code in [
            "fn f() { if /*://:*/!/*@*/m.is_ok() {} }",
            "fn f() { /*://:*/x.unwrap()/*@*/ }",
            "// -----BEGIN PRIVATE KEY-----\nfn f() { x.unwrap(); }",
            "fn f() { a1b2c3d4e5f6g7h8.x.y.get(1); }",
        ] {
            let result = hidden(code);
            let code = code.replace("-----BEGIN PRIVATE KEY-----", "");
            for part in ["!", "x.unwrap()", "a1b2c3d4e5f6g7h8"] {
                assert_eq!(result.contains(part), code.contains(part), "{result}");
            }
        }
    }
}
