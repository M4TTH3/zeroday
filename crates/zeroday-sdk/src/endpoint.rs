use std::fmt;

use zeroday_ast::Place;
use zeroday_flow::HttpMethod;

use crate::{Code, RuleRun};

/// Something that answers the requests with one method at one address of a web server. You get
/// them from [`ProjectCx::endpoints`](crate::ProjectCx::endpoints).
///
/// `get(load).post(save)` has two, and so has a router that is used at two addresses.
///
/// Printed, it looks like `POST /api/users`.
#[derive(Clone, Copy)]
pub struct Endpoint<'a> {
    run: &'a RuleRun<'a>,
    found: &'a zeroday_flow::Endpoint,
}

impl<'a> Endpoint<'a> {
    pub(crate) fn new(run: &'a RuleRun<'a>, found: &'a zeroday_flow::Endpoint) -> Self {
        Endpoint { run, found }
    }

    fn all(self, places: &[Place]) -> Vec<Code<'a>> {
        let places = places.iter();
        places.map(|&at| Code::new(self.run, at)).collect()
    }

    /// Where it is given to the router, such as `save` in `post(save)`. This is a good place
    /// for a finding. For a function with `#[post("/users")]` that we see in no router, it is the
    /// function.
    pub fn code(self) -> Code<'a> {
        Code::new(self.run, self.found.at)
    }

    /// The function or closure that answers. Empty if we do not know it, for example because it
    /// is from a library. There can be several, such as one for each `#[cfg]`.
    pub fn handlers(self) -> Vec<Code<'a>> {
        self.all(&self.found.code)
    }

    /// The method, such as [`HttpMethod::Post`].
    pub fn method(self) -> HttpMethod {
        self.found.method
    }

    /// The whole address as it is written in the code, such as `/api/users/{id}`, also if the
    /// parts of it are in different functions.
    ///
    /// Each part that we do not know is [`UNKNOWN`](crate::UNKNOWN), which is `{?}`, and `/*` at
    /// the end stands for everything below it. If [`Endpoint::is_served`] is `false`, there can be
    /// more in front.
    pub fn path(self) -> &'a str {
        &self.found.path
    }

    /// The address without the names in it, such as `/users/{}` for `/users/{id}`,
    /// `/users/:id` and `/users/<name>`. A server cannot tell two endpoints apart if this is the
    /// same.
    ///
    /// Everything else stays, because a server can tell that apart: `/files/{name}.json` is
    /// `/files/{}.json`, `/users/{id:[0-9]+}` is `/users/{:[0-9]+}`, and `/files/{*rest}` is
    /// `/files/{*}`.
    pub fn pattern(self) -> String {
        without_names(self.path())
    }

    /// What is around it for sure, from the inside to the outside. Each is what a method such as
    /// `layer`, `route_layer`, `wrap`, `guard` or `with_state` gets, so `auth` for
    /// `.layer(auth)`. [`Code::parent`] is the call itself.
    ///
    /// In axum, warp and poem, a layer is only around what was added before it. In actix, rocket
    /// and salvo the order does not matter.
    pub fn layers(self) -> Vec<Code<'a>> {
        self.all(&self.found.layers)
    }

    /// What may be around it. We cannot tell for a layer in an `if` or behind a `#[cfg]`, and for
    /// a function of a library that gets the router and that we do not know. If nobody calls
    /// `fn add(scope: Scope) -> Scope`, the `scope` counts too. There are at most 100.
    pub fn possible_layers(self) -> Vec<Code<'a>> {
        self.all(&self.found.possible_layers)
    }

    /// Whether every request goes through this function or type first, because it is one of the
    /// [`Endpoint::layers`].
    ///
    /// It is found in `layer(from_fn(require_login))` and `wrap(Auth::new())`, and also if a
    /// variable or one of your functions gives the layer. We do not look at what it does there.
    ///
    /// It is `false` if the layer is not always used, as in `option_layer(auth)`, or if it is
    /// only data for others, as in `with_state(auth)` and `Extension(auth)`. We also do not
    /// know what a method of a library does, so `auth.unless("/open")` and `Auth::new().realm("a")`
    /// do not count. If that is fine, ask for the method: `is_behind("lib::Auth::realm")`.
    pub fn is_behind(self, name: &str) -> bool {
        self.run.check_name("is_behind", name);
        let project = self.run.sources.project();
        let mut layers = self.found.layers.iter();
        layers.any(|&layer| zeroday_flow::is_behind(project, layer, name))
    }

    /// Whether the function that answers has an input with this type, so that nobody gets in
    /// without it. It is `false` if we do not know the function.
    ///
    /// The type also counts behind a reference, as a part of a tuple, and in `Extension`,
    /// `ReqData`, `Arc`, `Box` or `Rc`. Not in anything else: anybody can send a `Json<User>`,
    /// and `State<Repo<User>>` only knows the users. If you have such a type yourself, ask for
    /// it by its own name.
    pub fn has_input(self, ty: &str) -> bool {
        self.run.check_name("has_input", ty);
        let project = self.run.sources.project();
        let has_it = |&handler: &Place| zeroday_flow::has_input(project, handler, ty);
        let handlers = &self.found.code;
        !handlers.is_empty() && handlers.iter().all(has_it)
    }

    /// The code that starts its server, such as `axum::serve(listener, app)`. If we do not find
    /// that, it is the last place where we saw the router. Two endpoints with the same one are in
    /// the same server.
    pub fn server(self) -> Code<'a> {
        Code::new(self.run, self.found.server)
    }

    /// Whether [`Endpoint::server`] is where the server starts. Otherwise there can be more in
    /// front of the address, and more layers. That is so for a router that a library gives
    /// to others, or that nobody uses.
    pub fn is_served(self) -> bool {
        self.found.is_served
    }
}

/// See [`Endpoint::pattern`].
fn without_names(path: &str) -> String {
    let mut found = String::new();
    let mut rest = path;
    while let Some(first) = rest.chars().next() {
        let is_start = found.is_empty() || found.ends_with('/');
        let end = match first {
            '{' | '<' => end_of_input(rest),
            // `:id` and `*rest`, but not the `/*` for everything below an address. In poem, a
            // `:id<[0-9]+>` can come with a rule.
            ':' | '*' if is_start => rest.find(['/', '<']).or(Some(rest.len())),
            _ => None,
        };
        let input = end.map_or("", |end| &rest[..end]);
        match (first, input.len()) {
            (_, 0 | 1) => found.push(first),
            (':', _) => found.push_str("{}"),
            ('*', _) => found.push_str("{*}"),
            (_, len) => match without_name(&input[1..len - 1]) {
                Some(inside) => found.extend(["{", &inside, "}"]),
                None => found.push_str(input),
            },
        }
        rest = &rest[input.len().max(first.len_utf8())..];
    }
    found
}

/// Where the bracket at the start of a text closes. There can be others inside, as in
/// `{id:[0-9]{4}}`. `None` if it does not close.
fn end_of_input(text: &str) -> Option<usize> {
    let (open, close) = match text.starts_with('{') {
        true => ('{', '}'),
        false => ('<', '>'),
    };
    let mut depth = 0_usize;
    let mut is_escaped = false;
    for (at, letter) in text.char_indices() {
        if letter == '\\' || is_escaped {
            is_escaped = !is_escaped;
        } else if letter == open {
            depth += 1;
        } else if letter == close {
            depth -= 1;
            if depth == 0 {
                return Some(at + letter.len_utf8());
            }
        }
    }
    None
}

/// What is left of `*rest`, `path..` or `id:[0-9]+` without the name. `None` if there is no
/// name in it, as in `{{`, which stands for a bracket in axum.
fn without_name(input: &str) -> Option<String> {
    let is_mark = |letter: char| matches!(letter, '*' | '+' | '?');
    let is_name = |letter: char| letter.is_alphanumeric() || matches!(letter, '_' | '-');
    let named = input.trim_start_matches(is_mark);
    let rule = named.trim_start_matches(is_name);
    let is_rule = matches!(rule, "" | "..") || rule.starts_with([':', '|']);
    let marks = &input[..input.len() - named.len()];
    is_rule.then(|| format!("{marks}{rule}"))
}

impl fmt::Display for Endpoint<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.method(), self.path())
    }
}

impl fmt::Debug for Endpoint<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self} at {:?}", self.code())
    }
}

#[cfg(test)]
mod tests {
    use super::without_names;

    #[test]
    fn a_pattern_only_leaves_out_the_names() {
        for (path, expected) in [
            ("/", "/"),
            ("/users/{id}/edit", "/users/{}/edit"),
            ("/users/:id/edit", "/users/{}/edit"),
            ("/users/<user-id>/edit", "/users/{}/edit"),
            ("/users/{}", "/users/{}"),
            // The text around it is a part of the address.
            ("/files/{name}.json", "/files/{}.json"),
            ("/v{major}.{minor}", "/v{}.{}"),
            ("/items/{id}:cancel", "/items/{}:cancel"),
            ("/items:all", "/items:all"),
            // The rules say which requests it is for.
            ("/users/{id:[0-9]+}", "/users/{:[0-9]+}"),
            ("/users/{id:[^/]+}/a", "/users/{:[^/]+}/a"),
            ("/users/{id:[0-9]{4}}/a", "/users/{:[0-9]{4}}/a"),
            (r"/users/{id:\{x}/a", r"/users/{:\{x}/a"),
            ("/users/{id|[a-z]+}", "/users/{|[a-z]+}"),
            ("/users/:id<[0-9]+>/a", "/users/{}<[0-9]+>/a"),
            // More than one part.
            ("/files/{*rest}", "/files/{*}"),
            ("/files/*rest", "/files/{*}"),
            ("/files/<path..>", "/files/{..}"),
            // Everything below it, and what we do not know.
            ("/files/*", "/files/*"),
            ("{?}/a{?}/{id}", "{?}/a{?}/{}"),
            // No input, or not a whole one.
            ("/a/{{id}}", "/a/{{id}}"),
            ("/a/{id", "/a/{id"),
            ("/ä/{größe}/é", "/ä/{}/é"),
        ] {
            assert_eq!(without_names(path), expected, "{path}");
        }
    }
}
