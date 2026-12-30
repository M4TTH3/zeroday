//! How web servers write the inputs in an address.

/// An address without the names of its inputs, such as `/users/{}` for `/users/{id}`. Each server
/// has its own way to write one:
///
/// - axum: `{id}` and `{*rest}`, or `:id` and `*rest` before version 0.8
/// - actix: `{id}` and `{id:[0-9]+}`
/// - rocket: `<id>` and `<rest..>`
/// - poem: `:id`, `:id<[0-9]+>`, `<[0-9]+>` and `*rest`
/// - salvo: `{id}`, `{id:num}`, `{id|[0-9]+}` and `{**rest}`, or the same with `<id>`
pub fn pattern_of(path: &str) -> String {
    let mut pattern = String::new();
    let mut rest = path;
    while let Some(first) = rest.chars().next() {
        let is_start = pattern.is_empty() || pattern.ends_with('/');
        let input = match first {
            // This stands for a `{`.
            '{' if rest.starts_with("{{") => None,
            '{' | '<' => match in_brackets(rest) {
                Some("?") => None,
                Some(inside) => Some((inside.len() + 2, without_name(inside))),
                // Nobody closes it, so there is no input after it.
                None => break,
            },
            ':' | '*' if is_start => input_without_brackets(rest),
            _ => None,
        };
        let (length, input) = match input {
            Some((length, input)) => (length, format!("{{{input}}}")),
            None if rest.starts_with("{?}") => (3, "{?}".to_owned()),
            None if rest.starts_with("{{") => (2, "{{".to_owned()),
            None => (first.len_utf8(), first.to_string()),
        };
        pattern.push_str(&input);
        rest = &rest[length..];
    }
    pattern.push_str(rest);
    // Only in a raw text such as `r"[\d]"`, there is one `\` and not two.
    pattern.replace(r"\\", r"\")
}

/// What is in the brackets that a text starts with. A `[0-9]{2}` can have some of its own.
fn in_brackets(text: &str) -> Option<&str> {
    let (open, close) = match text.starts_with('{') {
        true => ('{', '}'),
        false => ('<', '>'),
    };
    let mut depth = 0;
    let mut is_escaped = false;
    for (at, letter) in text.char_indices() {
        match letter {
            _ if std::mem::take(&mut is_escaped) => {}
            '\\' => is_escaped = true,
            _ if letter == open => depth += 1,
            _ if letter == close => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return Some(&text[1..at]);
        }
    }
    None
}

fn is_in_a_name(letter: char) -> bool {
    letter.is_alphanumeric() || matches!(letter, '_' | '-')
}

/// What `id:[0-9]+` or `*rest` says about an input, but for its name.
fn without_name(inside: &str) -> String {
    let signs = match inside.starts_with('*') {
        true => inside.find(is_in_a_name).unwrap_or(inside.len()),
        false => 0,
    };
    let (signs, inside) = inside.split_at(signs);
    let rule = inside.trim_start_matches(is_in_a_name);
    match rule.is_empty() || rule.starts_with([':', '|']) || rule == ".." {
        true => format!("{signs}{rule}"),
        // It has no name.
        false => format!("{signs}:{inside}"),
    }
}

/// The same for the `:id<[0-9]+>` or `*rest` that a text starts with, with its length.
fn input_without_brackets(text: &str) -> Option<(usize, String)> {
    let name = text[1..].trim_start_matches(is_in_a_name);
    let length = text.len() - name.len();
    if length == 1 {
        return None;
    }
    if text.starts_with('*') {
        return Some((length, "*".to_owned()));
    }
    let rule = Some(name).filter(|rule| rule.starts_with('<'));
    Some(match rule.and_then(in_brackets) {
        Some(rule) => (length + rule.len() + 2, format!(":{rule}")),
        None => (length, String::new()),
    })
}

#[cfg(test)]
mod tests {
    use super::pattern_of;

    #[test]
    fn a_pattern_has_no_names() {
        for (path, pattern) in [
            ("/", "/"),
            ("", ""),
            ("/users/me", "/users/me"),
            // The text around an input is a part of the address.
            ("/files/{name}.json", "/files/{}.json"),
            ("/items/{id}:cancel", "/items/{}:cancel"),
            ("/items:all", "/items:all"),
            // No input, or not a whole one.
            ("/a/{{id}}/{id}", "/a/{{id}}/{}"),
            ("/a/{id", "/a/{id"),
            ("/ä/{größe}/é", "/ä/{}/é"),
            // Nobody knows a part of it.
            ("{?}/a{?}/{id}", "{?}/a{?}/{}"),
            // axum and actix
            ("/users/{id}/edit", "/users/{}/edit"),
            ("/users/{user_id}", "/users/{}"),
            ("/users/:id/edit", "/users/{}/edit"),
            ("/files/{*path}", "/files/{*}"),
            ("/files/*path", "/files/{*}"),
            ("/files/*", "/files/*"),
            ("/u/{id:[0-9]+}", "/u/{:[0-9]+}"),
            (r"/u/{id:\d{2,3}}/a", r"/u/{:\d{2,3}}/a"),
            (r"/u/{id:\\d+}", r"/u/{:\d+}"),
            (r"/u/{id:a\}b}/c", r"/u/{:a\}b}/c"),
            ("/u/{path:a/.*}", "/u/{:a/.*}"),
            ("/u/{name}.{end}", "/u/{}.{}"),
            ("/u/from-{a}-to-{b:x}", "/u/from-{}-to-{:x}"),
            // rocket
            ("/u/<id>/<rest..>", "/u/{}/{..}"),
            ("/u/<_>", "/u/{}"),
            // poem
            (r"/u/:id<\d+>/a", r"/u/{:\d+}/a"),
            (r"/u/<\d+>", r"/u/{:\d+}"),
            // salvo
            ("/u/<id:num(1..=9)>", "/u/{:num(1..=9)}"),
            ("/u/{id|[0-9]+}", "/u/{|[0-9]+}"),
            ("/u/{**rest}/{*+a}/{*?b}", "/u/{**}/{*+}/{*?}"),
            // warp
            ("/a/{}", "/a/{}"),
            // These are no inputs.
            ("/v1/jobs:stop", "/v1/jobs:stop"),
            ("/a/:/b", "/a/:/b"),
            ("/a/**", "/a/**"),
        ] {
            assert_eq!(pattern_of(path), pattern, "{path}");
        }
    }

    #[test]
    fn a_long_address_is_no_problem() {
        let open = "/{a".repeat(200_000);
        assert_eq!(pattern_of(&open), open);
        let count = pattern_of(&"/{a:b}".repeat(200_000)).len();
        assert_eq!(count, "/{:b}".len() * 200_000);
    }
}
