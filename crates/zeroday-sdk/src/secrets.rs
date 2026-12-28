//! Finds passwords and keys in code, so they can be left out of everything we
//! write or send.
//!
//! There are three signs. The text has the form of a well known kind of key, it
//! looks random, or it is given to something with a name like `password`. A
//! plain word such as `"changeme"` has none of them and stays.

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;
use zeroday_ast::{Span, Tree};

use crate::named;

/// Finds every secret in a text, from top to bottom.
pub fn find(text: &str) -> Vec<Range<usize>> {
    // The secret is the last group, or everything if there is none.
    let value = |pattern: &Regex| -> Vec<Range<usize>> {
        let groups = pattern.captures_iter(text);
        groups
            .filter_map(|groups| Some(groups.iter().flatten().last()?.range()))
            .collect()
    };
    let mut found: Vec<Range<usize>> = SURE.iter().flat_map(value).collect();
    let likely = LIKELY.iter().flat_map(value);
    found.extend(likely.filter(|range| is_like_a_secret(&text[range.clone()])));
    found.extend(RUN.find_iter(text).map(|m| m.range()).filter(|range| {
        let mut parts = text[range.clone()].split(['-', '_', '.']);
        is_uuid(&text[range.clone()]) || parts.any(looks_random)
    }));
    merge(found)
}

/// Finds every secret in a Rust file.
///
/// A secret is always a part of one text, number or comment. So nobody can write
/// a comment that makes the code after it look like a secret.
pub fn find_in_code(tree: &Tree) -> Vec<Range<usize>> {
    let tokens = tree.tokens(tree.node(tree.root()).span);
    let mut found = Vec::new();
    for range in find(tree.source()) {
        if let Some(token) = piece_at(tokens, range.start) {
            let is_value = tree.text(token).contains(['"', '\''])
                || tree.text(token).starts_with(|c: char| c.is_ascii_digit());
            if is_value {
                found.push(range.start..range.end.min(token.end as usize));
            }
            continue;
        }
        let comments = tree.comments();
        let first = comments.partition_point(|span| span.end as usize <= range.start);
        let hidden = comments[first..].iter();
        let hidden = hidden.take_while(|span| (span.start as usize) < range.end);
        found
            .extend(hidden.map(|span| {
                range.start.max(span.start as usize)..range.end.min(span.end as usize)
            }));
    }
    found.extend(named::find(tree));
    merge(found)
}

/// The one with this byte in it.
fn piece_at(pieces: &[Span], at: usize) -> Option<Span> {
    let index = pieces.partition_point(|span| span.end as usize <= at);
    let piece = pieces.get(index)?;
    (piece.start as usize <= at).then_some(*piece)
}

fn merge(mut found: Vec<Range<usize>>) -> Vec<Range<usize>> {
    found.sort_by_key(|range| (range.start, range.end));
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in found {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

/// Whether a value that is given to a password or key is a real one. A plain
/// word is most likely an example.
pub(crate) fn is_like_a_secret(value: &str) -> bool {
    let letters = value.as_bytes().windows(2);
    let changes =
        letters.filter(|pair| pair[0].is_ascii_lowercase() && pair[1].is_ascii_uppercase());
    value.contains(|c: char| c.is_ascii_digit() || "!@#$%^&*".contains(c))
        || value.len() >= 16 && !value.contains([' ', '_', '-', '.', '/']) && changes.count() >= 4
}

/// What is shown in place of a secret, such as `<hidden, 24 letters and digits>`.
pub fn describe(secret: &str) -> String {
    let has = |test: fn(char) -> bool| secret.contains(test);
    let mut kinds = Vec::new();
    if has(char::is_alphabetic) {
        kinds.push("letters");
    }
    if has(|c| c.is_ascii_digit()) {
        kinds.push("digits");
    }
    if has(|c| !c.is_alphanumeric()) {
        kinds.push("symbols");
    }
    let last = kinds.pop().unwrap_or("letters");
    let kinds = match kinds.is_empty() {
        true => last.to_owned(),
        false => format!("{} and {last}", kinds.join(", ")),
    };
    format!("<hidden, {} {kinds}>", secret.chars().count())
}

/// The text of `part`, without the secrets. `secrets` comes from [`find`] on
/// the whole file.
pub fn hide(text: &str, part: Range<usize>, secrets: &[Range<usize>]) -> String {
    let mut result = String::new();
    let mut done = part.start;
    let first = secrets.partition_point(|secret| secret.end <= part.start);
    for secret in &secrets[first..] {
        if secret.start >= part.end {
            break;
        }
        result.push_str(&text[done..secret.start.max(done)]);
        result.push_str(&describe(&text[secret.clone()]));
        done = secret.end.min(part.end);
    }
    result.push_str(&text[done..part.end]);
    result
}

fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("the pattern is valid")
}

/// These are secrets, whatever is in them.
static SURE: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"-----BEGIN [A-Z ]*PRIVATE KEY-----[^-]*(?:-----END [A-Z ]*PRIVATE KEY-----)?",
        // The password in `postgres://user:password@host`.
        r#"://[^\s:/@"']*:([^\s"']+)@"#,
        r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b",
        r"\beyJ[\w-]+\.[\w-]+\.[\w-]*",
        // In SQL.
        r"(?i)\b(?:password|identified\s+by)\s+'([^'\n]+)'",
    ]
    .map(pattern)
    .into()
});

/// The name of something that holds a secret.
const NAME: &str = r"(?:pass(?:word|wd|phrase)?|pwd|secret|token|credential|auth
    |(?:api|access|private|signing|encryption)_?key|\bkey)";

/// These are only secrets if they do not look like plain words.
static LIKELY: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    let named = format!(
        // Given to something with such a name, as in `password = "..."`,
        // `"token": "..."` or `.password("...")`.
        r#"(?ix) {NAME} \w* \\?["']?
        (?: \s* : \s* &? (?:'\w+\s+)? \w+ )?    # a type, as in `KEY: &str`
        \s* (?: ={{1,3}} | : | => | \( | , ) \s*
        (?: b? r? \#* \\?"([^"\\\n]{{6,}}) | '([^'\n]{{6,}}?)' )"#
    );
    // Without quotes, as in `?api_key=...` or `Server=db;Password=...;`.
    let bare = format!(r#"(?ix) {NAME} \w* = ([^\s&;"'<>(){{}}]{{6,}})"#);
    let settings = r#"(?mi: ^ \s* (?:export\s+)? [\w.-]* (?: PASS | PWD | SECRET | TOKEN | KEY ) [\w.-]*
        \s* [=:] \s* ([^\s"'(){};,<>]{6,}) \s* $ )"#;
    let known = r"\b(?:gh[a-z]_|github_pat_|glpat-|npm_|xox[a-z]-|[sr]k[-_]|AIza)[\w-]{16,}";
    let header = r"(?i)\b(?:bearer|basic) ([\w.~+/=-]{8,})";
    [&named, &bare, &format!("(?x){settings}"), known, header]
        .map(pattern)
        .into()
});

/// Letters and digits in one piece.
static RUN: LazyLock<Regex> = LazyLock::new(|| pattern(r"[A-Za-z0-9][A-Za-z0-9+/=_.-]{15,}"));

fn is_uuid(text: &str) -> bool {
    let lengths = text.split('-').map(str::len);
    lengths.eq([8, 4, 4, 4, 12]) && text.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

/// Random text changes between letters and digits all the time. Names do not.
fn looks_random(part: &str) -> bool {
    let bytes = part.as_bytes();
    let changes = bytes
        .windows(2)
        .filter(|pair| {
            pair[0].is_ascii_digit() && pair[1].is_ascii_alphabetic()
                || pair[0].is_ascii_alphabetic() && pair[1].is_ascii_digit()
        })
        .count();
    part.len() >= 16 && changes >= 3
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hidden(text: &str) -> String {
        hide(text, 0..text.len(), &find(text))
    }

    #[test]
    fn real_secrets_are_hidden() {
        for (text, secret) in [
            (
                r#"const API_KEY: &str = "q7Vx2mLr90TzKd4WbN8sYcE1";"#,
                "q7Vx2mLr90TzKd4WbN8sYcE1",
            ),
            (
                r#"let url = "postgres://app:Vt7kPz31qLm@db.prod/main";"#,
                "Vt7kPz31qLm",
            ),
            (
                r#"let url = "postgres://app:hunter/2@db.prod/main";"#,
                "hunter/2",
            ),
            (
                r#"const ADMIN_PASSWORD: &'static str = "Winter2024!";"#,
                "Winter2024!",
            ),
            (
                r#"let auth = "Basic YWRtaW46aHVudGVyMjAyNA==";"#,
                "YWRtaW46aHVudGVyMjAyNA==",
            ),
            (
                r#"sign(b"b81f0c6de2a94477a3c05d9e6f12ab38")"#,
                "b81f0c6de2a94477a3c05d9e6f12ab38",
            ),
            (r#"Client::new().password("hunter22")"#, "hunter22"),
            (r#"{"token": "abc123def"}"#, "abc123def"),
            ("DB_PASSWORD=Winter2024!\n", "Winter2024!"),
            ("  api_key: abcd-1234\n", "abcd-1234"),
            (
                "id = 550e8400-e29b-41d4-a716-446655440000",
                "550e8400-e29b-41d4-a716-446655440000",
            ),
            (
                r#"f("ghp_abcdefghijklmnopqrst1")"#,
                "ghp_abcdefghijklmnopqrst1",
            ),
            (
                "let p = \"pässword1\"; let password = \"pässword1\";",
                "password = \"pässword1",
            ),
        ] {
            let result = hidden(text);
            assert!(!result.contains(secret), "{result}");
            assert!(result.contains("<hidden, "), "{result}");
        }
    }

    #[test]
    fn secrets_in_settings_and_text_are_hidden() {
        for (text, secret) in [
            (r#"{\"password\":\"Winter2024\"}"#, "Winter2024"),
            ("Server=db;Password=Winter2024!;", "Winter2024!"),
            ("https://a.b/c?api_key=Winter2024&d=e", "Winter2024"),
            ("postgres://app:hunterpassword@db", "hunterpassword"),
            ("postgres://app:p@ssw0rdK1@db", "ssw0rdK1"),
            ("CREATE USER a PASSWORD 'hunterpass'", "hunterpass"),
            ("CREATE USER a IDENTIFIED BY 'hunter!'", "hunter!"),
            (
                "API_TOKEN = \"qVxmLrTzKdWbNsYcEqVxmLrT\"",
                "qVxmLrTzKdWbNsYcEqVxmLrT",
            ),
            ("password == \"Winter2024\"", "Winter2024"),
        ] {
            let result = hidden(text);
            assert!(!result.contains(secret), "{result}");
        }
    }

    #[test]
    fn a_whole_private_key_is_hidden() {
        let key = "-----BEGIN RSA PRIVATE KEY-----\nabc\ndef\n-----END RSA PRIVATE KEY-----";
        let result = hidden(&format!("let k = \"{key}\";"));
        assert_eq!(result, format!("let k = \"{}\";", describe(key)));
    }

    #[test]
    fn normal_code_stays() {
        for text in [
            r#"const API_KEY: &str = "your-api-key-here";"#,
            r#"let password = "changeme";"#,
            r#"let key = "STRIPE_SECRET_KEY";"#,
            r#"let token = "/oauth/token";"#,
            r#"let target = "x86_64-unknown-linux-gnu";"#,
            "let token = lexer.next_token(source2);",
            "use crate::handlers::user_settings_v2::find_by_id;",
            r#"include_str!("../../assets/images/logo_2024_final.svg")"#,
            "https://example.com/docs/getting-started/version-2",
        ] {
            assert_eq!(hidden(text), text);
        }
    }

    #[test]
    fn a_part_never_shows_half_a_secret() {
        let text = r#"let password = "Winter2024!";"#;
        let secrets = find(text);
        assert_eq!(
            hide(text, 0..20, &secrets),
            "let password = \"<hidden, 11 letters, digits and symbols>"
        );
        assert_eq!(
            hide(text, 20..text.len(), &secrets),
            "<hidden, 11 letters, digits and symbols>\";"
        );
    }

    #[test]
    fn hidden_text_says_what_it_was() {
        assert_eq!(describe("abc123"), "<hidden, 6 letters and digits>");
        assert_eq!(describe("12345"), "<hidden, 5 digits>");
    }
}
