use std::collections::{BTreeMap, HashSet};

use zeroday_sdk::{
    Code, Example, Findings, Kind, Literal, Plugin, ProjectCx, Taint, any_of, call, method,
    parse_to_number, value_of, web_request_params,
};

/// Reports a redirect to an address that a visitor can choose. A link to your site can then
/// end at a page that looks the same and asks for a password.
///
/// To fix it, start the address with a fixed host or path, such as `/users/`, or only
/// allow a fixed list of values. If any page of your own site is fine, check that it starts
/// with one `/`, and not with `//` or `/\`, because a browser reads those as another host.
///
/// It does not look at what `replace` puts into an address, and it misses an address that
/// gets into the redirect through an error that your framework turns into an answer.
pub struct OpenRedirect;

const STAYS_HERE: &str = "Does `function` make sure that the address in `matched` cannot lead to a \
                          host that the visitor chose? That is so if it starts with a fixed host \
                          and a `/`, or with a fixed path such as `/users/`, if the whole host or \
                          address is compared with allowed ones, or if the function stops for \
                          everything that does not start with `/` and also for what starts with \
                          `//` or `/\\`.";

/// Functions that get the address as argument 0.
const REDIRECTS: &[&str] = &[
    "actix_web::web::Redirect::to",
    "actix_web_lab::web::Redirect::to",
    "axum::response::Redirect::found",
    "axum::response::Redirect::permanent",
    "axum::response::Redirect::temporary",
    "axum::response::Redirect::to",
    "loco_rs::controller::format::redirect",
    "loco_rs::prelude::format::redirect",
    "poem::web::Redirect::moved_permanent",
    "poem::web::Redirect::permanent",
    "poem::web::Redirect::see_other",
    "poem::web::Redirect::temporary",
    "rocket::response::Redirect::found",
    "rocket::response::Redirect::moved",
    "rocket::response::Redirect::permanent",
    "rocket::response::Redirect::temporary",
    "rocket::response::Redirect::to",
    "salvo::prelude::Redirect::found",
    "salvo::prelude::Redirect::other",
    "salvo::prelude::Redirect::permanent",
    "salvo::prelude::Redirect::temporary",
    "salvo::writer::Redirect::found",
    "salvo::writer::Redirect::other",
    "salvo::writer::Redirect::permanent",
    "salvo::writer::Redirect::temporary",
    "salvo::writing::Redirect::found",
    "salvo::writing::Redirect::other",
    "salvo::writing::Redirect::permanent",
    "salvo::writing::Redirect::temporary",
    "salvo_core::prelude::Redirect::found",
    "salvo_core::prelude::Redirect::other",
    "salvo_core::prelude::Redirect::permanent",
    "salvo_core::prelude::Redirect::temporary",
    "salvo_core::writer::Redirect::found",
    "salvo_core::writer::Redirect::other",
    "salvo_core::writer::Redirect::permanent",
    "salvo_core::writer::Redirect::temporary",
    "salvo_core::writing::Redirect::found",
    "salvo_core::writing::Redirect::other",
    "salvo_core::writing::Redirect::permanent",
    "salvo_core::writing::Redirect::temporary",
    "tide::Redirect::new",
    "tide::Redirect::permanent",
    "tide::Redirect::see_other",
    "tide::Redirect::temporary",
    "tower_http::services::Redirect::permanent",
    "tower_http::services::Redirect::temporary",
    "tower_http::services::redirect::Redirect::permanent",
    "tower_http::services::redirect::Redirect::temporary",
    "warp::redirect",
    "warp::redirect::found",
    "warp::redirect::permanent",
    "warp::redirect::redirect",
    "warp::redirect::see_other",
    "warp::redirect::temporary",
];

/// The same with something else before it.
const REDIRECTS_WITH_MORE: &[&str] = &[
    "actix_web::web::Redirect::new",
    "actix_web::web::redirect",
    "actix_web_lab::web::Redirect::new",
    "salvo::prelude::Redirect::with_status_code",
    "salvo::writer::Redirect::with_status_code",
    "salvo::writing::Redirect::with_status_code",
    "salvo_core::prelude::Redirect::with_status_code",
    "salvo_core::writer::Redirect::with_status_code",
    "salvo_core::writing::Redirect::with_status_code",
    "tower_http::services::Redirect::with_status_code",
    "tower_http::services::redirect::Redirect::with_status_code",
];

/// Methods of a `Url` or `Uri` that do not change its host. What they get does not matter.
const KEEPS_HOST: &[&str] = &[
    "append_key_only",
    "append_pair",
    "clear",
    "extend_pairs",
    "path_and_query",
    "set_fragment",
    "set_path",
    "set_query",
];

/// Methods that put a value into a text, as in `address.replace("{}", id)` or
/// `regex.replace(address, id)`. The start of the text is what counts.
const FILLS_IN: &[&str] = &["replace", "replace_all", "replacen", "try_replace_all"];

impl Plugin for OpenRedirect {
    fn id(&self) -> &'static str {
        "open-redirect"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let mut address = Taint::new()
            .source(web_request_params())
            .cleaned_by(parse_to_number())
            .cleaned_by(call("rocket::uri!"))
            // This only writes what comes after the `?`.
            .cleaned_by(call("serde_urlencoded::to_string"))
            // A link to the site cannot choose the headers of whoever opens it.
            .cleaned_by(method("headers"))
            .cleaned_by(method("connection_info"))
            // Yes or no, and never an address.
            .cleaned_by(method("is_match"))
            .only_passes(call("Url::parse_with_params").arg(0));
        for &name in REDIRECTS {
            address = address.sink(call(name).arg(0));
        }
        for &name in REDIRECTS_WITH_MORE {
            address = address.sink(call(name).arg(1));
        }
        // `format::render().redirect(address)` of loco.
        address = address.sink(method("redirect").after("format::render").arg(0));
        for &name in KEEPS_HOST {
            address = address.only_passes(method(name).receiver());
        }
        for &name in FILLS_IN {
            address = address.only_passes(method(name).receiver());
            address = address.only_passes(method(name).arg(0));
        }
        let mut address = address.names_so_far_are_from_libraries();
        // An empty list would be listed as a mistake.
        let headers = location_headers(cx);
        if !headers.is_empty() {
            address = address.sink(value_of(headers));
        }
        for safe in [
            from_headers(cx),
            cx.find(is_after_a_host),
            cx.find(gets_another_host),
        ] {
            if !safe.is_empty() {
                address = address.cleaned_by(value_of(safe));
            }
        }
        for (number, texts) in texts_by_host(cx) {
            address = match number {
                Some(number) => address.only_passes(any_of(texts).arg(number)),
                None => address.cleaned_by(any_of(texts)),
            };
        }
        for route in cx.taint(address) {
            out.report_route(&route, "a visitor can choose where this redirect goes")
                .dismiss_if_yes("stays_here", STAYS_HERE);
        }
    }

    fn examples(&self) -> Vec<Example> {
        [bugs(), safe_ones()].into_iter().flatten().collect()
    }
}

/// What is written into a `Location` header, such as `next` in `.header(LOCATION, next)` or
/// `("Location", next)`.
fn location_headers<'a>(cx: &ProjectCx<'a>) -> Vec<Code<'a>> {
    let mut found = Vec::new();
    for code in cx.find(is_location) {
        let Some(around) = code.parent() else {
            continue;
        };
        let parts = match around.kind() {
            Kind::List { items } if items.len() == 2 => items,
            Kind::Call { args, .. } | Kind::MethodCall { args, .. } => args,
            _ => continue,
        };
        // A `"location"` can also be a city.
        let is_header = code.name() == "LOCATION" || sets_a_header(around);
        // This says where something new is. No browser goes there.
        let statement = code.around().take_while(|code| !is_statement(*code)).last();
        let is_new = statement.is_some_and(|code| code.inside().any(says_created));
        let mut parts = parts.iter().map(|&part| code.at(part));
        if is_header && !is_new && parts.any(|part| part == code) {
            found.extend(parts.next());
        }
    }
    found
}

/// Whether this is the status of an answer that made something new.
fn says_created(code: Code) -> bool {
    match code.kind() {
        Kind::Path { .. } => code.name() == "CREATED" || code.text().ends_with("::Created"),
        Kind::Literal(Literal::Number) => {
            code.text() == "201" && code.parent().is_some_and(|call| call.name() == "status")
        }
        _ => false,
    }
}

fn is_location(code: Code) -> bool {
    match code.kind() {
        Kind::Literal(Literal::Text) => code
            .text()
            .trim_matches('"')
            .eq_ignore_ascii_case("location"),
        Kind::Path { .. } => code.name() == "LOCATION" && code.is_named("header::LOCATION"),
        _ => false,
    }
}

/// Whether this is a call such as `.insert_header(..)` or `headers.insert(..)`, or in one.
/// In axum it can also be a list in a tuple.
fn sets_a_header(code: Code) -> bool {
    let is_header = |text: &str| text.to_ascii_lowercase().contains("header");
    std::iter::once(code)
        .chain(code.around())
        .take(3)
        .any(|code| match code.kind() {
            Kind::Call { callee, .. } => is_header(code.at(*callee).text()),
            Kind::MethodCall { receiver, .. } => {
                let map = code.at(*receiver);
                let is_map = ["headers", "headers_mut()"]
                    .iter()
                    .any(|end| map.text().ends_with(end))
                    || map
                        .created_by()
                        .is_some_and(|made| made.text().contains("HeaderMap"));
                is_header(code.name()) || is_map && code.name() != "get"
            }
            Kind::List { items } => items
                .iter()
                .any(|&item| code.at(item).text().starts_with("StatusCode::")),
            _ => false,
        })
}

fn is_statement(code: Code) -> bool {
    matches!(
        code.kind(),
        Kind::Arm { .. }
            | Kind::Block { .. }
            | Kind::Closure { .. }
            | Kind::Function { .. }
            | Kind::If { .. }
    )
}

/// Every use of an input with only headers, such as `Host(host)`.
fn from_headers<'a>(cx: &ProjectCx<'a>) -> Vec<Code<'a>> {
    // A type of your own with such a name can hold anything.
    let types = cx.find(|code| matches!(code.kind(), Kind::TypeDef { .. }));
    let own: HashSet<&str> = types.into_iter().map(Code::name).collect();
    cx.find(|code| {
        let input = match code.kind() {
            Kind::Path { .. } => code.created_by(),
            _ => None,
        };
        input.is_some_and(|input| match input.kind() {
            Kind::Param { ty: Some(ty), .. } => {
                let ty = input.at(*ty).name();
                matches!(ty, "HeaderMap" | "Host" | "TypedHeader") && !own.contains(ty)
            }
            _ => false,
        })
    })
}

/// Whether some code is the `uri.into_parts()` of an address that gets another host after it,
/// with `parts.authority = Some(host)`. That host still counts.
fn gets_another_host(code: Code) -> bool {
    let is_of_this = |part: Code| match part.kind() {
        Kind::Assign { target, .. } => match part.at(*target).kind() {
            Kind::Field { of, name } if part.text_of(*name) == "authority" => {
                let made = part.at(*of).created_by();
                made.is_some_and(|made| made.inside().any(|part| part == code))
            }
            _ => false,
        },
        _ => false,
    };
    matches!(code.kind(), Kind::MethodCall { .. })
        && code.name() == "into_parts"
        && code
            .function()
            .is_some_and(|function| function.inside().any(is_of_this))
}

/// Whether some code is a sum such as `"/users/".to_owned() + name`, or the `name` in
/// `address.push_str(name)` if the address already has such a start.
fn is_after_a_host(code: Code) -> bool {
    if let Kind::Binary { op, .. } = code.kind() {
        return code.text_of(*op) == "+" && has_a_host(code);
    }
    // Most of what is added is a fixed text, which needs no look at the function.
    if matches!(code.kind(), Kind::Literal(_)) {
        return false;
    }
    let Some((call, text)) = code
        .parent()
        .and_then(|call| Some((call, added(call).filter(|(_, value)| *value == code)?.0)))
    else {
        return false;
    };
    let (Some(made), Some(function)) = (text.created_by(), call.function()) else {
        return false;
    };
    let is_started = match made.kind() {
        Kind::Let {
            value: Some(value), ..
        } => has_a_host(made.at(*value)),
        _ => false,
    };
    let is_block = |code: &Code| matches!(code.kind(), Kind::Block { .. });
    let blocks: Vec<Code> = call.around().filter(is_block).collect();
    // One in another `if` may not have run.
    let is_sure = |part: &Code| {
        part.around()
            .find(is_block)
            .is_some_and(|block| blocks.contains(&block))
    };
    let mut before = function.inside().take_while(|&part| part != call);
    let is_started = is_started
        || before.any(|part| {
            added(part).is_some_and(|(text, value)| {
                has_a_host(value) && text.created_by() == Some(made) && is_sure(&part)
            })
        });
    is_started && !is_replaced(made)
}

/// The `a` and `b` in `a.push_str(b)` or `a += b`.
fn added(code: Code) -> Option<(Code, Code)> {
    let (text, value) = match code.kind() {
        Kind::MethodCall { receiver, args, .. }
            if args.len() == 1 && matches!(code.name(), "push" | "push_str") =>
        {
            (*receiver, args[0])
        }
        Kind::Assign {
            target,
            op: Some(op),
            value,
        } if code.text_of(*op) == "+=" => (*target, *value),
        _ => return None,
    };
    Some((code.at(text), code.at(value)))
}

/// Whether a variable can lose the start that it was made with.
fn is_replaced(made: Code) -> bool {
    let is_it = |code: Code| code.created_by() == Some(made);
    let changes = |part: Code| match part.kind() {
        Kind::Assign {
            target, op: None, ..
        } => is_it(part.at(*target)),
        Kind::MethodCall { receiver, .. } => {
            let name = part.name();
            matches!(name, "clear" | "drain" | "replace_range" | "truncate")
                && is_it(part.at(*receiver))
        }
        _ => false,
    };
    made.function()
        .is_none_or(|function| function.inside().any(changes))
}

/// Methods that give the same text again.
const SAME_TEXT: &[&str] = &[
    "as_str",
    "clone",
    "into",
    "into_owned",
    "to_owned",
    "to_string",
];

/// Whether some code starts with a text that has a fixed host or path, such as `"/users/"`.
fn has_a_host(mut code: Code) -> bool {
    loop {
        code = match code.kind() {
            Kind::Binary { left, op, .. } if code.text_of(*op) == "+" => code.at(*left),
            Kind::Borrow { value, .. } => code.at(*value),
            Kind::MethodCall { receiver, .. } if SAME_TEXT.contains(&code.name()) => {
                code.at(*receiver)
            }
            Kind::Call { args, .. } if args.len() == 1 && code.is_named("String::from") => {
                code.at(args[0])
            }
            Kind::Macro { .. } => {
                return code.is_named("format") && host_arguments(code).is_empty();
            }
            _ => {
                return fixed_text(code)
                    .is_some_and(|text| host_end(&format!("{text}{VALUE}")) <= text.len());
            }
        };
    }
}

/// Every `format!`, by the number of an argument that can change the host of an address. Those
/// that start with a fixed host or path have none.
fn texts_by_host<'a>(cx: &ProjectCx<'a>) -> BTreeMap<Option<usize>, Vec<Code<'a>>> {
    let mut found: BTreeMap<_, Vec<_>> = BTreeMap::new();
    let taken_apart = taken_apart(cx);
    let texts = cx.macros("format").into_iter();
    for code in texts.filter(|code| !taken_apart.contains(code)) {
        let numbers = host_arguments(code);
        if numbers.is_empty() {
            found.entry(None).or_default().push(code);
        }
        for number in numbers {
            found.entry(Some(number)).or_default().push(code);
        }
    }
    found
}

/// Every macro in an address that the code only makes to read the parts of it, as in
/// `Url::parse(&format!("http://localhost{uri}"))?.query_pairs()`. Its start does not matter.
fn taken_apart<'a>(cx: &ProjectCx<'a>) -> Vec<Code<'a>> {
    let is_read = |code: Code| {
        let is_method = matches!(code.kind(), Kind::MethodCall { .. });
        is_method && matches!(code.name(), "query" | "query_pairs")
    };
    let mut found = Vec::new();
    for read in cx.find(is_read) {
        let start = std::iter::successors(Some(read), |code| code.receiver()).last();
        let mut from: Vec<Code> = start.into_iter().collect();
        // The address, and a text that it was made of.
        for _ in 0..2 {
            let made = from.iter().flat_map(|code| code.inside());
            let made = made.filter_map(Code::created_by);
            let made = made.filter(|code| matches!(code.kind(), Kind::Let { .. }));
            from = from.iter().copied().chain(made).collect();
        }
        let parts = from.into_iter().flat_map(Code::inside);
        found.extend(parts.filter(|code| matches!(code.kind(), Kind::Macro { .. })));
    }
    found
}

/// The numbers of the arguments that can change the host, if a `format!` makes an address. In
/// `"https://{host}/a?name={}"` that is the one for `{host}`.
fn host_arguments(format: Code) -> Vec<usize> {
    let args = format.args();
    let all = (1..args.len()).collect();
    let Some(text) = args.first().and_then(|&text| fixed_text(text)) else {
        return all;
    };
    let mut rest = &text[..];
    let mut address = String::new();
    let mut numbers = Vec::new();
    let mut next = 1;
    while let Some(at) = rest.find(['{', '}']) {
        address += &rest[..at];
        let (brace, after) = rest[at..].split_at(1);
        if let Some(after) = after.strip_prefix(brace) {
            address += brace;
            rest = after;
            continue;
        }
        let Some((inside, after)) = after.split_once('}') else {
            return all;
        };
        let name = inside.split(':').next().unwrap_or_default().trim();
        let is_it = |arg: &Code| match arg.kind() {
            Kind::Named { .. } => arg.name() == name,
            _ => arg.text() == name,
        };
        let number = match name.parse::<usize>() {
            Ok(number) => number.checked_add(1),
            Err(_) if name.is_empty() => {
                next += 1;
                Some(next - 1)
            }
            Err(_) => args.iter().position(is_it),
        };
        // `{:.*}` and `{:1$}` use more than one argument.
        let is_plain = !inside.contains(".*") && !inside.contains('$');
        let Some(number) = number.filter(|&number| is_plain && number < args.len()) else {
            return all;
        };
        if starts_with_slash(args[number]) {
            address.push('/');
        }
        address.push(VALUE);
        numbers.push(number);
        rest = after;
    }
    address += rest;
    numbers.truncate(address[..host_end(&address)].matches(VALUE).count());
    numbers
}

/// Stands for a part of an address that we do not know.
const VALUE: char = '\0';

/// What is between the quotes of a text. A `\` counts as something that we do not know,
/// because it can be a `/` or nothing at all, and browsers read it as a `/` too.
fn fixed_text(code: Code) -> Option<String> {
    if !matches!(code.kind(), Kind::Literal(Literal::Text | Literal::Char)) {
        return None;
    }
    let quotes = ['"', '\''];
    let (start, end) = (code.text().find(quotes)?, code.text().rfind(quotes)?);
    let text = code.text().get(start + 1..end)?;
    Some(text.replace('\\', &VALUE.to_string()))
}

/// Where the host of an address surely ends. What comes after it cannot change the host. If
/// that is not sure, it is the end of the address. In `/{next}` the value can change it,
/// because `//example.com` is another host.
fn host_end(address: &str) -> usize {
    let all = address.len();
    // This can be empty, as in `{prefix}/{next}`.
    let first = all - address.trim_start_matches(VALUE).len();
    let Some(sign) = address[first..].find(['/', '?', '#']) else {
        return all;
    };
    let sign = first + sign;
    let (before, after) = (&address[first..sign], &address[sign..]);
    let is_start = before.is_empty() || before.ends_with([':', VALUE]);
    if let Some(host) = after.strip_prefix("//").filter(|_| is_start) {
        // Browsers skip more slashes.
        let end = host.find(['/', '?', '#']).filter(|&end| end > 0);
        return end.map_or(all, |end| sign + 2 + end);
    }
    // In `https:/{next}` it does not end at all.
    match after.strip_prefix('/').filter(|_| before.is_empty()) {
        _ if before.ends_with(':') => all,
        Some(path) if path.starts_with(VALUE) => all - path.trim_start_matches(VALUE).len(),
        _ => sign,
    }
}

/// Whether some code is the path of an address, which always starts with a `/`.
fn starts_with_slash(mut code: Code) -> bool {
    if let Some(made) = code.created_by() {
        code = match made.kind() {
            Kind::Let {
                pattern,
                value: Some(value),
                ..
            } if matches!(made.at(*pattern).kind(), Kind::Binding { .. }) && !is_replaced(made) => {
                made.at(*value)
            }
            Kind::Param { ty: Some(ty), .. } => {
                return matches!(made.at(*ty).name(), "OriginalUri" | "Uri");
            }
            _ => return false,
        };
    }
    loop {
        code = match code.kind() {
            Kind::Borrow { value, .. } => code.at(*value),
            Kind::MethodCall { receiver, .. } => match code.name() {
                "path" | "path_and_query" | "uri" => return code.targets().is_empty(),
                "map" | "map_or" | "unwrap" | "unwrap_or" | "unwrap_or_default"
                | "unwrap_or_else"
                    if code.args().into_iter().all(is_same_text) =>
                {
                    code.at(*receiver)
                }
                name if SAME_TEXT.contains(&name) => code.at(*receiver),
                _ => return false,
            },
            _ => return false,
        };
    }
}

/// Whether this is a fixed text, or something like `|path| path.as_str()`.
fn is_same_text(code: Code) -> bool {
    let code = match code.kind() {
        Kind::Closure { body, .. } => code.at(*body),
        _ => code,
    };
    match code.kind() {
        Kind::MethodCall { receiver, .. } => {
            let is_variable = matches!(code.at(*receiver).kind(), Kind::Path { .. });
            is_variable && (code.name() == "path" || SAME_TEXT.contains(&code.name()))
        }
        // The name of a method, as in `map(PathAndQuery::as_str)`.
        Kind::Path { .. } => code.created_by().is_none() && SAME_TEXT.contains(&code.name()),
        _ => matches!(code.kind(), Kind::Literal(_)),
    }
}

fn bugs() -> Vec<Example> {
    let bug = |code| Example::bug("stays_here", code);
    vec![
        bug(r#"
use axum::response::Redirect;
async fn login(Query(p): Query<Params>, Form(user): Form<User>) -> Result<Redirect, Error> {
    check_password(&user)?;
    Ok(Redirect::to(p.next.as_deref().unwrap_or("/")))
}"#),
        // `//example.com` starts with a slash too.
        bug(r#"
use axum::response::Redirect;
async fn back(Query(p): Query<Params>) -> Redirect {
    if !p.next.starts_with('/') { return Redirect::to("/"); }
    Redirect::to(&p.next)
}"#),
        // Browsers read `/\example.com` like `//example.com`.
        bug(r#"
use axum::response::Redirect;
async fn back(Query(p): Query<Params>) -> Redirect {
    if !p.next.starts_with('/') || p.next.starts_with("//") { return Redirect::to("/"); }
    Redirect::to(&p.next)
}"#),
        // `https://example.com.evil.com` starts the same.
        bug(r#"
use axum::response::Redirect;
async fn back(Query(p): Query<Params>) -> Redirect {
    if !p.next.starts_with("https://example.com") { return Redirect::to("/"); }
    Redirect::to(&p.next)
}"#),
        // Any host can have an address with that name in it.
        bug(r#"
async fn leave(p: web::Query<Params>) -> HttpResponse {
    if !p.to.contains("example.com") { return HttpResponse::BadRequest().finish(); }
    HttpResponse::Found().insert_header(("Location", p.to.clone())).finish()
}"#),
        bug(r#"
async fn folder(uri: Uri) -> Response {
    let to = format!("{}/", uri.path());
    Response::builder().status(301).header(header::LOCATION, to).body(Body::empty()).unwrap()
}"#),
        // It is valid, but it can be of any host.
        bug(r#"
use axum::response::Redirect;
async fn done(Form(form): Form<Done>) -> Result<Redirect, Error> {
    let url = Url::parse(&form.return_to).map_err(|_| Error::BadUrl)?;
    if url.scheme() != "https" { return Err(Error::BadUrl); }
    Ok(Redirect::to(url.as_str()))
}"#),
        // It goes on after the warning.
        bug(r#"
use axum::response::Redirect;
async fn go(Query(p): Query<Params>) -> Redirect {
    if p.next.starts_with("//") || !p.next.starts_with('/') { warn!("odd address {}", p.next); }
    Redirect::to(&p.next)
}"#),
    ]
}

fn safe_ones() -> Vec<Example> {
    let safe = |code| Example::safe("stays_here", code);
    vec![
        safe(
            r#"
use axum::response::Redirect;
async fn back(Query(p): Query<Params>) -> Redirect {
    let is_ours = p.next.starts_with('/') && !p.next.starts_with("//") && !p.next.contains('\\');
    if !is_ours { return Redirect::to("/"); }
    Redirect::to(&p.next)
}"#,
        ),
        safe(
            r#"
use axum::response::Redirect;
async fn back(Query(p): Query<Params>) -> Result<Redirect, Error> {
    let url = Url::parse(&p.next)?;
    if url.scheme() != "https" || url.host_str() != Some("example.com") { return Err(Error::BadUrl); }
    Ok(Redirect::to(url.as_str()))
}"#,
        ),
        safe(
            r#"
use axum::response::Redirect;
async fn user(Query(p): Query<Params>) -> Redirect {
    let to = ["/users", p.name.as_str(), "posts"].join("/");
    Redirect::to(&to)
}"#,
        ),
        safe(
            r#"
async fn allow(p: web::Query<Params>, app: web::Data<App>) -> HttpResponse {
    let Some(client) = app.clients.get(&p.client_id) else { return HttpResponse::NotFound().finish() };
    if !client.redirect_uris.iter().any(|uri| *uri == p.redirect_uri) {
        return HttpResponse::BadRequest().finish();
    }
    HttpResponse::Found().insert_header((header::LOCATION, p.redirect_uri.clone())).finish()
}"#,
        ),
        safe(
            r#"
async fn folder(uri: Uri) -> Response {
    let to = format!("/{}/", uri.path().trim_matches(['/', '\\']));
    Response::builder().status(301).header(header::LOCATION, to).body(Body::empty()).unwrap()
}"#,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check;

    #[test]
    fn examples_fit() {
        check(OpenRedirect).examples_fit();
    }

    /// Counts what is reported for a visitor's `p.next` and `p.id: u64`.
    #[track_caller]
    fn finds(code: &str, count: usize) {
        let code = format!(
            "use axum::response::Redirect;
            struct Params {{ next: String, name: String, id: u64 }}
            async fn f(Query(p): Query<Params>, uri: Uri, headers: HeaderMap, Host(host): Host, s: State<App>) {{ {code}; }}"
        );
        check(OpenRedirect).file("src/lib.rs", &code).finds(count);
    }

    #[test]
    fn redirects_are_known() {
        for code in [
            "Redirect::to(&p.next)",
            "Redirect::permanent(&p.next)",
            "axum::response::Redirect::temporary(&p.next)",
            "actix_web::web::Redirect::to(p.next)",
            "actix_web::web::Redirect::new(\"/a\", p.next)",
            "rocket::response::Redirect::to(p.next)",
            "warp::redirect::see_other(p.next.parse::<Uri>()?)",
            "warp::redirect(p.next.parse::<Uri>()?)",
            "use salvo::prelude::*; res.render(Redirect::other(&p.next))",
            "poem::web::Redirect::see_other(p.next)",
            "tide::Redirect::new(p.next)",
            "use loco_rs::prelude::*; format::redirect(&p.next)",
            "HttpResponse::Found().insert_header((LOCATION, p.next)).finish()",
            "HttpResponse::Found().append_header((\"Location\", p.next)).finish()",
            "Response::builder().status(302).header(header::LOCATION, &p.next).body(b)",
            "Response::builder().status(302).header(\"location\", format!(\"{}\", p.next)).body(b)",
            "let mut h = HeaderMap::new(); h.insert(header::LOCATION, p.next.parse()?)",
            "r.headers_mut().insert(\"location\", HeaderValue::from_str(&p.next)?)",
            "(StatusCode::FOUND, [(header::LOCATION, p.next)])",
            "(StatusCode::FOUND, [(\"location\", p.next)])",
            "warp::reply::with_header(reply, \"location\", p.next)",
            "(StatusCode::FOUND, AppendHeaders([(\"Location\", p.next)]))",
            "let mut h = HeaderMap::new(); h.insert(\"Location\", p.next.parse()?)",
            "rocket::http::Header::new(\"Location\", p.next)",
            "use loco_rs::prelude::*; format::render().redirect(&p.next)",
            // Only the header has that word in it.
            "HttpResponse::Found().insert_header((\"X-Created-By\", \"a\")).insert_header((LOCATION, p.next)).finish()",
        ] {
            let code = code.replace("(LOCATION", "(http::header::LOCATION");
            let code = code.replace("(header::", "(http::header::");
            finds(&code, 1);
        }
    }

    #[test]
    fn the_start_of_an_address_counts() {
        for (text, count) in [
            ("format!(\"{}\", p.next)", 1),
            ("format!(\"/{}\", p.next)", 1),
            ("format!(\"//{}/a\", p.next)", 1),
            ("format!(\"https://{}/a\", p.next)", 1),
            ("format!(\"https://{}.example.com/\", p.next)", 1),
            ("format!(\"https://example.com{}\", p.next)", 1),
            ("format!(\"{}?id={}\", p.next, p.id)", 1),
            ("format!(\"{BASE}{}\", p.next)", 1),
            ("format!(\"{1}/{0}\", BASE, p.next)", 1),
            ("format!(\"{next}/a\", next = p.next)", 1),
            ("format!(\"{:.*}/\", 9, p.next)", 1),
            ("{ let next = p.next; format!(\"{next}/a\") }", 1),
            ("format!(\"{}/\", uri.path())", 1),
            ("\"/\".to_owned() + &p.next", 1),
            ("Url::parse(BASE)?.join(&p.next)?", 1),
            ("format!(\"/users/{}\", p.next)", 0),
            ("format!(\"/{}/{}\", p.id, p.next)", 0),
            ("format!(\"https://example.com/{}\", p.next)", 0),
            ("format!(\"https://{BASE}/{}\", p.next)", 0),
            ("format!(\"{}/users/{}\", s.base, p.next)", 0),
            // Without a `BASE`, a second `/` makes it another host.
            ("format!(\"{0}/{1}\", BASE, p.next)", 1),
            ("format!(\"{0}/a/{1}\", BASE, p.next)", 0),
            ("format!(\"{}{}/\", s.base, uri.path())", 1),
            ("format!(\"https://example.com{}\", uri.path())", 0),
            (r#"format!("/\\{}", p.next)"#, 1),
            (r##"format!(r"/\{}", p.next)"##, 1),
            (r#"format!("/\t{}", p.next)"#, 1),
            ("r\"/\".to_owned() + &p.next", 1),
            ("find_base(\"/a/\") + &p.next", 1),
            ("{ let mut a = String::from(\"/a/\"); a += &p.next; a }", 0),
            (
                "{ let mut a = String::from(\"/a/\"); a.clear(); a.push_str(&p.next); a }",
                1,
            ),
            (
                "{ let mut a = uri.path().to_string(); if b { a = p.next; } format!(\"https://example.com{a}\") }",
                1,
            ),
            (
                "{ let a = uri.path_and_query().map(|p| p.as_str()).unwrap_or(\"/\"); format!(\"https://example.com{a}\") }",
                0,
            ),
            (
                "{ let into = &p.next; let a = uri.path_and_query().map(|p| p.as_str()).unwrap_or(into); format!(\"https://example.com{a}\") }",
                1,
            ),
            (
                "{ let a = uri.path_and_query().map(|p| p.as_str().trim_matches('/')).unwrap_or(\"\"); format!(\"https://example.com{a}\") }",
                1,
            ),
            ("format!(\"/login?next={}\", p.next)", 0),
            ("format!(\"?next={}\", p.next)", 0),
            ("format!(r#\"/a/{}\"#, p.next)", 0),
            ("{ let next = p.next; format!(\"/users/{next}\") }", 0),
            ("\"/users/\".to_string() + &p.next", 0),
            ("String::from(\"/users/\") + &p.next + \"/a\"", 0),
            (
                "{ let mut a = String::from(\"/users/\"); a.push_str(&p.next); a }",
                0,
            ),
            (
                "{ let mut a = s.base.clone(); a.push('?'); a.push_str(&p.next); a }",
                0,
            ),
            (
                "{ let mut a = s.base.clone(); a.push('/'); a.push_str(&p.next); a }",
                1,
            ),
            (
                "{ let mut a = s.base.clone(); if b { a.push('?'); } a.push_str(&p.next); a }",
                1,
            ),
            (
                "{ let mut a = p.next; a.push('?'); a.push_str(&p.name); a }",
                1,
            ),
            ("s.address.replace(\"{}\", &p.next)", 0),
            ("p.next.replace(\"a\", \"b\")", 1),
            ("REGEX.replace_all(&p.next, \"b\")", 1),
            ("find_page(REGEX.is_match(&p.next))", 0),
        ] {
            finds(&format!("Redirect::to(&({text}))"), count);
        }
    }

    #[test]
    fn other_redirects_are_left_alone() {
        for code in [
            "Redirect::to(\"/\")",
            "Redirect::to(&s.home)",
            "Redirect::to(&p.id.to_string())",
            "Redirect::to(if p.next.is_empty() { \"/a\" } else { \"/b\" })",
            "if [\"/a\", \"/b\"].contains(&p.next.as_str()) { Redirect::to(&p.next); }",
            "rocket::response::Redirect::to(rocket::uri!(user(name = p.next)))",
            "let mut u = Url::parse(BASE)?; u.query_pairs_mut().append_pair(\"a\", &p.next); Redirect::to(u.as_str())",
            "let mut u = Url::parse(BASE)?; u.set_query(Some(&p.next)); u.set_path(&p.name); Redirect::to(u.as_str())",
            "Redirect::to(Url::parse_with_params(BASE, &[(\"a\", &p.next)])?.as_str())",
            // Only whoever opens the page can choose these, and not a link to it.
            "Redirect::to(headers.get(REFERER)?.to_str()?)",
            "Redirect::permanent(&format!(\"https://{host}{}\", uri.path()))",
            "Redirect::permanent(&format!(\"https://{host}{uri}\"))",
            "let path = uri.path_and_query().map(|p| p.as_str()).unwrap_or(\"/\"); Redirect::permanent(&format!(\"https://{host}{path}\"))",
            "let mut parts = uri.into_parts(); parts.authority = Some(host.parse()?); Redirect::permanent(&Uri::from_parts(parts)?.to_string())",
            "let to = Uri::builder().scheme(\"https\").authority(host).path_and_query(uri.path()).build()?; Redirect::permanent(&to.to_string())",
            // A new thing, and a place on a map.
            "HttpResponse::Created().insert_header((http::header::LOCATION, p.next)).finish()",
            "(StatusCode::CREATED, [(http::header::LOCATION, p.next)])",
            "Response::builder().status(201).header(http::header::LOCATION, p.next).body(b)",
            "map.insert(\"location\", p.next)",
            "let a = [(\"location\", p.next)]",
            "answer.headers().get(http::header::LOCATION)",
        ] {
            finds(code, 0);
        }
    }

    /// Each `{}` is a value, and the number says how many of them can change the host.
    #[test]
    fn the_host_ends_where_it_is_sure() {
        for (address, count) in [
            ("{}", 1),
            ("/{}", 1),
            ("//{}/a", 1),
            ("///{}", 1),
            ("https:{}", 1),
            ("https:/{}", 1),
            ("https:///{}", 1),
            ("https://{}/{}", 1),
            ("https://a.com{}", 1),
            ("https://a.com:{}/{}", 1),
            ("https://{}@a.com/{}", 1),
            ("{}{}", 2),
            ("{}/{}", 2),
            ("/{}{}", 2),
            ("{}//{}/{}", 2),
            ("{}://{}/{}", 2),
            ("/{}/{}", 1),
            ("{}/a/{}", 1),
            ("{}?a={}", 1),
            ("{}.a.com/{}", 1),
            ("/a{}", 0),
            ("/a/{}", 0),
            ("a/{}", 0),
            ("?a={}", 0),
            ("#{}", 0),
            ("https://a.com/{}", 0),
            ("https://a.com?a={}", 0),
        ] {
            let address = address.replace("{}", "\0");
            let found = address[..host_end(&address)].matches(VALUE).count();
            assert_eq!(found, count, "{address:?}");
        }
    }

    #[test]
    fn an_address_that_is_taken_apart_counts() {
        for code in [
            "let url = Url::parse(&format!(\"http://a{uri}\"))?; let to = url.query_pairs().next()?.1; Redirect::to(&to)",
            "let all = format!(\"http://a{uri}\"); let url = Url::parse(&all)?; let to = url.query()?; Redirect::to(to)",
            "let to = Url::parse(&format!(\"http://a{uri}\"))?.query()?.to_owned(); Redirect::to(&to)",
        ] {
            finds(code, 1);
        }
    }

    /// Names of your own that look like those of a library.
    #[test]
    fn own_types_can_hold_anything() {
        for code in [
            "impl Params { fn path(&self) -> &str { &self.next } }
            async fn f(Query(p): Query<Params>) { Redirect::to(&format!(\"https://example.com{}\", p.path())); }",
            "struct Host(String);
            impl<S> FromRequestParts<S> for Host { async fn from_request_parts(p: &mut Parts, s: &S) -> Self { make(p) } }
            async fn f(host: Host) { Redirect::to(&host.0); }",
        ] {
            let code = format!("use axum::response::Redirect; struct Params {{ next: String }} {code}");
            check(OpenRedirect).file("src/lib.rs", &code).finds(1);
        }
    }

    #[test]
    fn a_new_host_from_a_visitor_counts() {
        finds(
            "let mut parts = uri.into_parts(); parts.authority = Some(p.next.parse()?); Redirect::to(&Uri::from_parts(parts)?.to_string())",
            1,
        );
    }
}
