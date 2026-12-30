use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};

use zeroday_sdk::{Code, Example, Findings, Kind, Literal, Plugin, ProjectCx, Type};

/// Reports where a password, token or key is written to a log or into the text of an
/// error. Others can often read those, such as whoever gets a bug report.
///
/// This mostly happens by accident. A struct with a field `password` has
/// `#[derive(Debug)]`, and then something logs all of it with `{:?}`. Or a function has
/// `#[instrument]`, which logs every input. Only the place that prints it is reported, and
/// not the struct.
///
/// To fix it, use a type that hides its text, such as `secrecy::SecretString`, or write
/// `impl Debug` by hand. For `#[instrument]`, add `skip(password)`.
///
/// It goes by names, so it misses a password that is called `text`, and one that is put into
/// another text first. It also misses an `impl Debug` or an error type that shows a secret,
/// and `println!`, which often shows one to whoever asked for it.
pub struct SecretInLog;

const IS_SECRET: &str = "Does `matched` hold a full password, access token, API key or private \
                         key that somebody could log in, sign or decrypt with? It does not if \
                         `function` hid, hashed or shortened it before that line, or if its \
                         name means something else there, such as a word that a parser read, \
                         the name or ID of a secret, or a number.";

/// The last words of a name for something secret. With `password`, that is also
/// `admin_password`, but not `password_hash`.
const SECRET: &[&str] = &[
    "access token",
    "api key",
    "api token",
    "apikey",
    "auth token",
    "bearer token",
    "bot token",
    "client secret",
    "encryption key",
    "db pass",
    "github token",
    "gitlab token",
    "id token",
    "jwt",
    "jwt token",
    "login token",
    "mnemonic",
    "oauth token",
    "oidc token",
    "passphrase",
    "passwd",
    "password",
    "private key",
    "refresh token",
    "reset token",
    "secret",
    "secret access key",
    "secret key",
    "seed phrase",
    "secret token",
    "session token",
    "smtp pass",
];

/// Words that make it something else, such as `has_password` or `encrypted_private_key`.
const NOT_SECRET: &[&str] = &[
    "bad",
    "encrypted",
    "expired",
    "has",
    "hashed",
    "hidden",
    "invalid",
    "is",
    "masked",
    "missing",
    "needs",
    "no",
    "public",
    "redacted",
    "requires",
    "use",
    "wrong",
];

/// Next to these, a `token` is one to log in with, and not a word that a parser read.
const ABOUT_LOGIN: &[&str] = &[
    "access_token",
    "api_key",
    "authoriz",
    "bearer",
    "credential",
    "jwt",
    "login",
    "oauth",
    "password",
];

/// Macros that write to a log or make the text of an error. Not `println!` and
/// `eprintln!`, which often show a secret to whoever asked for it.
const PRINTS: &[&str] = &[
    "anyhow",
    "assert",
    "bail",
    "crit",
    "dbg",
    "debug",
    "debug_span",
    "ensure",
    "error",
    "error_span",
    "event",
    "eyre",
    "info",
    "info_span",
    "log",
    "panic",
    "span",
    "todo",
    "trace",
    "trace_span",
    "unimplemented",
    "unreachable",
    "warn",
    "warn_span",
];

/// What gets the text of an error, as in `x.map_err(|_| format!(..))`.
const ERRORS: &[&str] = &[
    "Err",
    "context",
    "expect",
    "map_err",
    "ok_or",
    "ok_or_else",
    "with_context",
    "wrap_err",
    "wrap_err_with",
];

/// Methods that give the same text again.
const SAME_TEXT: &[&str] = &[
    "as_bytes",
    "as_deref",
    "as_ref",
    "as_str",
    "borrow",
    "clone",
    "cloned",
    "expect",
    "into_inner",
    "into_string",
    "ok",
    "to_owned",
    "to_string",
    "to_string_lossy",
    "trim",
    "unwrap",
    "unwrap_or",
    "unwrap_or_default",
    "unwrap_or_else",
];

/// Functions that get the path of a file, by the end of their full name.
const OPENS: &[&str] = &[
    "File::open",
    "Path::new",
    "PathBuf::from",
    "fs::read",
    "fs::read_to_string",
];

/// Functions that give their input in another form, such as `hex::encode(key)`.
const SAME_IN_OTHER_FORM: &[&str] = &["encode", "encode_upper", "from_utf8", "from_utf8_lossy"];

/// Types that hold text or bytes, and print all of it.
const TEXT: &[&str] = &[
    "Bytes",
    "BytesMut",
    "CString",
    "HeaderValue",
    "OsString",
    "String",
    "str",
    "u8",
];

/// Types that print what is in them.
const PRINTS_INSIDE: &[&str] = &[
    "(tuple)",
    "Arc",
    "BTreeMap",
    "BTreeSet",
    "BinaryHeap",
    "Box",
    "Cow",
    "Data",
    "Extension",
    "Form",
    "HashMap",
    "HashSet",
    "IndexMap",
    "Json",
    "LazyLock",
    "LinkedList",
    "Mutex",
    "OnceCell",
    "OnceLock",
    "Option",
    "Path",
    "Query",
    "Rc",
    "RefCell",
    "Result",
    "RwLock",
    "State",
    "Vec",
    "VecDeque",
];

impl Plugin for SecretInLog {
    fn id(&self) -> &'static str {
        "secret-in-log"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let types = Types::of(cx);
        let is_print = |code: Code| match code.kind() {
            Kind::Macro { .. } if code.name() == "format" => is_error(code),
            Kind::Macro { .. } => PRINTS.contains(&code.name()),
            _ => false,
        };
        for (value, is_debug) in cx.find(is_print).into_iter().flat_map(printed) {
            if let Some(name) = secret_in(value) {
                out.report(value, format!("this writes `{name}` to a log or an error"))
                    .dismiss_if_no("is_secret", IS_SECRET);
            } else if is_debug && let Some(what) = types.shown_by(value) {
                let message =
                    format!("this writes a whole value to a log or an error, with {what}");
                out.report(value, message);
            }
        }
        for input in cx.find(is_instrumented).into_iter().flat_map(logged) {
            if let Some(name) = secret_in(input) {
                let message = format!("`#[instrument]` writes `{name}` to the log");
                out.report(input, message)
                    .dismiss_if_no("is_secret", IS_SECRET);
            } else if let Some(what) = types.shown_by(input) {
                let message = format!("`#[instrument]` writes this to the log, with {what}");
                out.report(input, message);
            }
        }
    }

    fn examples(&self) -> Vec<Example> {
        [bugs(), safe_ones()].into_iter().flatten().collect()
    }
}

fn bugs() -> Vec<Example> {
    let bug = |code| Example::bug("is_secret", code);
    vec![
        bug(r#"
fn connect(user: &str, password: &str) -> Result<Connection, Error> {
    debug!("connecting as {user} with {password}");
    Connection::open(user, password)
}"#),
        bug(r#"
#[tracing::instrument(skip(self))]
async fn send(&self, url: &str, access_token: Option<&str>) -> Result<Response, Error> {
    self.http.get(url).bearer_auth(access_token.unwrap_or_default()).send().await
}"#),
        bug(r#"
fn decode(private_key: &str) -> Result<Vec<u8>, String> {
    base64::decode(private_key).map_err(|e| format!("{private_key} is no private key: {e}"))
}"#),
        // The check is about something else.
        bug(r#"
fn check(headers: &HeaderMap, sessions: &Sessions) -> Result<User, Error> {
    let token = headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("");
    if token.len() < 20 { return Err(Error::TooShort); }
    sessions.find(token).ok_or_else(|| { warn!("no session for {token}"); Error::NotFound })
}"#),
        // A short version is made, but not used.
        bug(r#"
fn load(path: &Path) -> anyhow::Result<Client> {
    let api_key = std::fs::read_to_string(path)?;
    let short = &api_key[..4];
    tracing::info!(key = %api_key, "loaded the key");
    Client::new(&api_key, short)
}"#),
        bug(r#"
async fn refresh(client: &Client, refresh_token: String) -> anyhow::Result<Session> {
    let answer = client.refresh(&refresh_token).await?;
    if answer.is_empty() { anyhow::bail!("could not refresh with {}", refresh_token); }
    Ok(Session::new(answer))
}"#),
        // It is hashed, but only after it was logged.
        bug(r#"
#[instrument(skip(db))]
async fn login(db: &Db, name: &str, password: &str) -> Result<User, Error> {
    let password = hash(password);
    db.find_user(name, &password).await
}"#),
        bug(r#"
fn open(path: &Path, encryption_key: &str) -> Result<Store, Error> {
    let name = mask(&path.display().to_string());
    trace!("opening {name} with {encryption_key}");
    Store::open(path, encryption_key)
}"#),
    ]
}

fn safe_ones() -> Vec<Example> {
    let safe = |code| Example::safe("is_secret", code);
    vec![
        // The name of a secret, and not what is in it.
        safe(
            r#"
fn load(store: &Store, names: &[String]) {
    for secret in names {
        if !store.has_file_called(secret) { warn!("there is no secret called {secret}"); }
    }
}"#,
        ),
        safe(
            r#"
fn login_statement(words: &mut Lexer) -> anyhow::Result<Statement> {
    let token = words.next_word();
    match token {
        "LOGIN" => Ok(Statement::Login),
        _ => anyhow::bail!("expected LOGIN but found {token}"),
    }
}"#,
        ),
        safe(
            r#"
fn show(config: &Config) {
    let api_key = if config.api_key.is_some() { "set" } else { "not set" };
    info!("the API key is {api_key}");
}"#,
        ),
        safe(
            r#"
fn show(config: &Config) {
    let password = "*".repeat(config.password.len());
    debug!("user {} with password {password}", config.user);
}"#,
        ),
        safe(
            r#"
fn show(user: &User, access_token: &str) {
    let access_token = mask(access_token);
    info!("{} uses {access_token}", user.name);
}"#,
        ),
        safe(
            r#"
fn start(vault: &Vault) -> Result<(), Error> {
    // Only the ID, such as `keys/42`.
    let private_key = vault.id_of_newest_key();
    info!("signing with the key {private_key}");
    vault.sign_with(private_key)
}"#,
        ),
        safe(
            r#"
fn describe(field: &Field) -> anyhow::Result<()> {
    let password = field.label();
    if field.is_empty() { anyhow::bail!("please fill in {password}"); }
    Ok(())
}"#,
        ),
    ]
}

/// The types of the project.
struct Types<'a> {
    /// By their full name. With a `#[cfg]`, several can have the same.
    named: HashMap<String, Vec<Code<'a>>>,
    /// Fields with the path of a file, as in `fs::read(&config.private_key)`.
    opened: HashSet<&'a str>,
    /// What [`Types::shown_by`] said about a type before.
    known: RefCell<HashMap<String, Option<String>>>,
}

impl<'a> Types<'a> {
    fn of(cx: &ProjectCx<'a>) -> Self {
        let mut named: HashMap<_, Vec<_>> = HashMap::new();
        for ty in cx.files().flat_map(|file| file.types()) {
            for name in ty.full_names() {
                named.entry(name).or_default().push(ty);
            }
        }
        let is_opened = |call: Code| {
            let is_one = |name: &String| OPENS.iter().any(|opens| name.ends_with(opens));
            matches!(call.kind(), Kind::Call { .. }) && call.full_names().iter().any(is_one)
        };
        let paths = cx.find(is_opened).into_iter().filter_map(|call| {
            let path = without_calls(*call.args().first()?);
            matches!(path.kind(), Kind::Field { .. }).then(|| path.name())
        });
        Types {
            named,
            opened: paths.collect(),
            known: RefCell::default(),
        }
    }

    /// The secret that `{:?}` shows for a value, such as `password` of `Config`.
    fn shown_by(&self, value: Code<'a>) -> Option<String> {
        let ty = type_of(value)?;
        let mut known = self.known.borrow_mut();
        let shown = known.entry(format!("{ty:?}"));
        shown.or_insert_with(|| self.shown_by_type(ty)).clone()
    }

    /// Looks into a type and everything in it. This is a loop, because types can be in each
    /// other any number of times.
    fn shown_by_type(&self, ty: Type) -> Option<String> {
        let mut seen = HashSet::new();
        let mut todo = VecDeque::from([ty]);
        while let Some(ty) = todo.pop_front() {
            if !seen.insert(format!("{ty:?}")) {
                continue;
            }
            let mut prints_inside = PRINTS_INSIDE.contains(&last(&ty.name));
            if let Some(definitions) = self.named.get(&ty.name) {
                let printed = definitions.iter().filter(|ty| derives_debug(**ty));
                let printed: Vec<_> = printed.flat_map(|ty| fields(*ty)).collect();
                prints_inside = !printed.is_empty();
                for field in printed {
                    if field.is_secret() && !self.opened.contains(field.name) {
                        return Some(format!("`{}` of `{}`", field.name, field.owner.name()));
                    }
                    todo.extend(field.code.type_of());
                }
            }
            todo.extend(ty.args.into_iter().filter(|_| prints_inside));
        }
        None
    }
}

/// A field that `{:?}` shows.
struct Shown<'a> {
    name: &'a str,
    code: Code<'a>,
    /// The type it is in.
    owner: Code<'a>,
}

impl Shown<'_> {
    fn is_secret(&self) -> bool {
        is_text_field(self.code) && is_secret(self.name, || self.owner.text())
    }
}

/// The name of a value, if it is a secret.
fn secret_in(value: Code<'_>) -> Option<&str> {
    let value = without_calls(value);
    let function = || value.function().map_or("", Code::text);
    let is_text = || value.type_of().as_ref().is_none_or(holds_text);
    let is_it = is_secret(value.name(), function) && !is_fixed_text(value) && is_text();
    is_it.then(|| value.name())
}

/// The type of a value. clap writes `Args::parse()`, so that has to give an `Args`.
fn type_of(value: Code) -> Option<Type> {
    value.type_of().or_else(|| {
        let value = without_calls(value);
        let Kind::Let {
            pattern,
            value: Some(from),
            ..
        } = value.created_by()?.kind()
        else {
            return None;
        };
        let names = value.at(*from).full_names();
        let name = names.iter().find_map(|name| name.strip_suffix("::parse"))?;
        let is_all = matches!(value.at(*pattern).kind(), Kind::Binding { .. });
        is_all.then(|| Type {
            name: name.to_owned(),
            args: Vec::new(),
        })
    })
}

/// The fields that `#[derive(Debug)]` shows, of a struct or of all cases of an enum. One
/// without a name has that of what it is in, as in `ApiKey(String)`.
fn fields(owner: Code<'_>) -> Vec<Shown<'_>> {
    // Such as `#[debug(skip)]`, `#[derivative(Debug = "ignore")]` and `#[derive_where(skip)]`.
    let hides = |attribute: Code| match attribute.name() {
        "debug" | "derive_where" => true,
        "derivative" | "educe" => attribute.inside().any(|code| code.name() == "Debug"),
        _ => false,
    };
    let is_shown = |code: &Code| !code.attributes().into_iter().any(hides);
    let mut found = Vec::new();
    let mut todo = vec![owner];
    while let Some(code) = todo.pop() {
        if let Kind::TypeDef { parts, .. } | Kind::Variant { parts, .. } = code.kind() {
            let parts = parts.iter().map(|&part| code.at(part)).filter(is_shown);
            for part in parts {
                let name = match (part.kind(), part.name()) {
                    (Kind::Variant { .. }, _) => {
                        todo.push(part);
                        continue;
                    }
                    (_, "") => code.name(),
                    (_, name) => name,
                };
                found.push(Shown {
                    name,
                    code: part,
                    owner,
                });
            }
        }
    }
    found
}

/// Whether a type prints all of its fields. That is not so for `impl Debug` by hand.
fn derives_debug(definition: Code) -> bool {
    definition.attributes().iter().any(|attribute| {
        let is_derive = ["cfg_attr", "derive", "derivative", "derive_where", "educe"]
            .contains(&attribute.name());
        let mut args = attribute.args().into_iter();
        is_derive && args.any(|arg| arg.inside().any(|code| code.name() == "Debug"))
    })
}

/// Whether all of a type is text, such as `Option<String>`. Not a `Path`, which only says
/// where a secret is.
fn holds_text(ty: &Type) -> bool {
    let is_text = |ty: &Type| {
        let name = last(&ty.name);
        let is_around = PRINTS_INSIDE.contains(&name) && !ty.args.is_empty();
        TEXT.contains(&name) || is_around || !ty.is_known()
    };
    ty.with_parts().all(is_text)
}

/// Whether a field is text or bytes. If we cannot tell what is in it, it can be something
/// that hides its text.
fn is_text_field(field: Code) -> bool {
    let Kind::FieldDef { ty, .. } = field.kind() else {
        return false;
    };
    // `[u8; 32]` has no name.
    let written = field.at(*ty).text();
    match field.type_of() {
        Some(ty) if ty.with_parts().all(Type::is_known) => holds_text(&ty),
        Some(ty) => holds_text(&ty) && written.contains("[u8"),
        None => written.starts_with("[u8"),
    }
}

fn last(name: &str) -> &str {
    name.rsplit("::").next().unwrap_or(name)
}

fn is_secret<'t>(name: &str, around: impl Fn() -> &'t str) -> bool {
    let words = words(name);
    if words.split(' ').any(|word| NOT_SECRET.contains(&word)) {
        return false;
    }
    let ends_with = |end: &&str| {
        let before = words.strip_suffix(end);
        before.is_some_and(|before| before.is_empty() || before.ends_with(' '))
    };
    let is_for_login = || {
        let around = around().to_lowercase();
        ABOUT_LOGIN.iter().any(|word| around.contains(word))
    };
    SECRET.iter().any(ends_with) || words == "token" && is_for_login()
}

/// `admin password` for `admin_password`, `AdminPassword`, `ADMIN_PASSWORD` and
/// `admin_password2`.
fn words(name: &str) -> String {
    let mut words = String::new();
    let mut before = '_';
    for letter in name.chars() {
        if letter == '_' || letter.is_uppercase() && before.is_lowercase() {
            words.push(' ');
        }
        if letter != '_' {
            words.extend(letter.to_lowercase());
        }
        before = letter;
    }
    let words = words.trim_end_matches(|letter: char| letter.is_numeric() || letter == ' ');
    words.trim_start().to_owned()
}

/// The `x` in `&x.as_str()` and `hex::encode(x)`.
fn without_calls(mut code: Code) -> Code {
    loop {
        code = match code.kind() {
            Kind::Borrow { value, .. } | Kind::Unary { value, .. } | Kind::OrReturn { value } => {
                code.at(*value)
            }
            Kind::MethodCall { receiver, .. } if SAME_TEXT.contains(&code.name()) => {
                code.at(*receiver)
            }
            Kind::Call { args, .. } | Kind::MethodCall { args, .. }
                if args.len() == 1 && SAME_IN_OTHER_FORM.contains(&code.name()) =>
            {
                code.at(args[0])
            }
            _ => return code,
        }
    }
}

/// Whether a variable is always the same text, as in `let password = "***"`.
fn is_fixed_text(value: Code) -> bool {
    let is_fixed = |created: Code| match created.kind() {
        Kind::Let {
            value: Some(from), ..
        } => {
            // With `mut`, it can be something else later.
            let can_change = created.text().starts_with("let mut ");
            !can_change && matches!(created.at(*from).kind(), Kind::Literal(_))
        }
        _ => false,
    };
    value.created_by().is_some_and(is_fixed)
}

/// Whether a `format!` makes the text of an error. In `get(format!(..)).map_err(..)` it
/// does not.
fn is_error(format: Code) -> bool {
    let mut inner = format;
    let is_line = |code: &Code| matches!(code.kind(), Kind::Function { .. } | Kind::Let { .. });
    let mut around = format.around().take_while(|code| !is_line(code));
    around.any(|code| {
        let is_input = code.args().contains(&inner);
        inner = code;
        is_input && ERRORS.contains(&code.name())
    })
}

/// Each value that a macro prints, and whether it does so with `{:?}`.
fn printed(print: Code<'_>) -> Vec<(Code<'_>, bool)> {
    let args = print.args();
    if print.name() == "dbg" {
        return args.into_iter().map(|arg| (arg, true)).collect();
    }
    let is_format = |arg: &Code| {
        // In `info!(target: "a", "{x}")`, the first text belongs to a name.
        let before = print.text()[..start_in(print, *arg)].trim_end();
        *arg.kind() == Kind::Literal(Literal::Text) && !before.ends_with(':')
    };
    let format = args.iter().position(is_format);
    let holes = format.map_or(Vec::new(), |at| holes(args[at].text()));
    let end = format.map_or(0, |at| start_in(print, args[at]) + args[at].text().len());
    let mut number = 0;
    let mut found = Vec::new();
    for (index, &arg) in args.iter().enumerate() {
        let (label, value) = match arg.kind() {
            Kind::Named { name, value } => (arg.text_of(*name), arg.at(*value)),
            _ => ("", arg),
        };
        let start = start_in(print, value);
        if format.is_none_or(|format| index < format) {
            // `info!(password = ?x, "text")`
            let is_debug = print.text()[..start].trim_end().ends_with('?');
            found.push((value, is_debug));
            continue;
        }
        let name = match label {
            // `{name}` in the text is an argument too.
            "" if start < end => value.name().to_owned(),
            "" => {
                number += 1;
                (number - 1).to_string()
            }
            label => label.to_owned(),
        };
        let hole = holes.iter().find(|hole| hole.0 == name);
        found.extend(hole.map(|hole| (value, hole.1)));
    }
    found
}

/// Where some code starts in the text of the code around it.
fn start_in(outer: Code, inner: Code) -> usize {
    inner.text().as_ptr() as usize - outer.text().as_ptr() as usize
}

/// The name or number of each `{}`, and whether it is `{:?}`.
fn holes(format: &str) -> Vec<(String, bool)> {
    let mut number = 0;
    let format = format.replace("{{", "");
    let holes = format.split('{').skip(1);
    let holes = holes.filter_map(|hole| Some(hole.split_once('}')?.0));
    let read = |hole: &str| {
        let (name, style) = hole.split_once(':').unwrap_or((hole, ""));
        let mut name = name.trim().to_owned();
        if name.is_empty() {
            name = number.to_string();
            number += 1;
        }
        (name, style.trim_end().ends_with('?'))
    };
    holes.map(read).collect()
}

/// The `#[instrument(..)]` of a function, also inside a `#[cfg_attr(..)]`.
fn instrument(function: Code<'_>) -> Option<&str> {
    let mut attributes = function.attributes().into_iter();
    let is_it = |code: Code| code.name() == "instrument";
    let attribute =
        attributes.find(|a| is_it(*a) || a.name() == "cfg_attr" && a.inside().any(is_it));
    attribute.map(Code::text)
}

fn is_instrumented(code: Code) -> bool {
    matches!(code.kind(), Kind::Function { .. }) && instrument(code).is_some()
}

/// The inputs that `#[instrument]` writes to the log. One in `skip(..)` is left out, and a
/// field with the same name takes its place. In `fields(id = %token)`, it is there again.
fn logged(function: Code<'_>) -> Vec<Code<'_>> {
    let text = instrument(function).unwrap_or_default();
    let skipped = inside(text, "skip(").split(',').map(str::trim);
    let skipped: Vec<&str> = skipped.collect();
    let fields = inside(text, "fields(").split(',').map(|field| {
        let field = field.trim();
        // `fields(token)` is empty, but `fields(%token)` is not.
        let short = if field.starts_with(['%', '?']) {
            field
        } else {
            ""
        };
        let (name, value) = field.split_once('=').unwrap_or((field, short));
        let value = value.trim().trim_start_matches(['%', '?', '&']);
        (name.trim(), value)
    });
    let fields: Vec<(&str, &str)> = fields.collect();
    let is_logged = |name: &str| {
        let is_skipped = text.contains("skip_all") || skipped.contains(&name);
        let is_replaced = fields.iter().any(|field| field.0 == name);
        !is_skipped && !is_replaced || fields.iter().any(|field| field.1 == name)
    };
    let Kind::Function { params, .. } = function.kind() else {
        return Vec::new();
    };
    let parts = params.iter().flat_map(|&param| function.at(param).inside());
    let inputs = parts.filter(|code| matches!(code.kind(), Kind::Binding { .. }));
    inputs.filter(|input| is_logged(input.name())).collect()
}

/// What comes after `start` in some text, up to the bracket that closes it.
fn inside<'t>(text: &'t str, start: &str) -> &'t str {
    let Some((_, rest)) = text.split_once(start) else {
        return "";
    };
    let mut depth = 1;
    let end = rest.find(|letter| {
        depth += match letter {
            '(' => 1,
            ')' => -1,
            _ => 0,
        };
        depth == 0
    });
    &rest[..end.unwrap_or(rest.len())]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check;

    #[test]
    fn examples_fit() {
        check(SecretInLog).examples_fit();
    }

    #[track_caller]
    fn finds(code: &str, count: usize) {
        check(SecretInLog).file("src/lib.rs", code).finds(count);
    }

    const CONFIG: &str =
        "#[derive(Clone, Debug)] pub struct Config { user: String, password: String }";

    /// The path of a file with a key is no secret.
    #[test]
    fn a_field_with_a_path_is_fine() {
        let code = "#[derive(Debug)] struct Tls { private_key: String }
            fn f(tls: Tls) { info!(\"{tls:?}\"); let key = ";
        finds(&format!("{code} fs::read(&tls.private_key)?; }}"), 0);
        finds(&format!("{code} Path::new(&tls.private_key); }}"), 0);
        finds(&format!("{code} parse(&tls.private_key)?; }}"), 1);
    }

    #[test]
    fn a_secret_in_a_log_or_an_error() {
        for code in [
            r#"fn f(password: &str) { info!("a {password}"); }"#,
            r#"fn f(password: &str) { log::debug!("a {} {}", 1, password.trim()); }"#,
            r#"fn f(password: &str) { tracing::warn!(%password, "a"); }"#,
            r#"fn f(password: &str) { tracing::warn!(login = ?password, "a {}", 1); }"#,
            r#"fn f(s: &S) { error!("a {x}", x = s.admin_password); }"#,
            r#"fn f(s: &S) { error!("a {:?}", s.api_key()); }"#,
            r#"fn f(key: SecretString) { let api_key = key.expose_secret(); trace!("{api_key}"); }"#,
            r#"fn f(private_key: &[u8]) { dbg!(private_key); }"#,
            r#"fn f(secret_access_key: Option<String>) { log!(Level::Info, "{secret_access_key:?}"); }"#,
            r#"fn f(jwt: &str) -> anyhow::Result<()> { bail!("bad {jwt}") }"#,
            r#"fn f(jwt: &str) { ensure!(jwt.len() > 3, "bad {jwt}"); }"#,
            r#"fn f(jwt: &str) -> Result<(), String> { Err(format!("bad {jwt}")) }"#,
            r#"fn f(jwt: &str) { read(jwt).map_err(|e| Error::new(format!("bad {jwt}")))?; }"#,
            r#"fn f(token: &str) { get().bearer_auth(token); info!("sent {token}"); }"#,
            r#"fn f(jwt: &str) { assert!(jwt.len() > 3, "bad {jwt}"); }"#,
            r#"fn f(jwt: &str) { read(jwt).expect(&format!("bad {jwt}")); }"#,
            r#"fn f(password2: &str) { info!("a {password2}"); }"#,
            r#"fn f(password: &str) { info!("{} {}", password, "a"); }"#,
            r#"fn f(password: &str) { info!(target: "a", "{password}"); }"#,
            r#"fn f(password: SecretString) { info!("{}", password.expose_secret()); }"#,
            r#"fn f(private_key: &[u8]) { info!("{}", hex::encode(private_key)); }"#,
            r#"fn f(private_key: &[u8]) { info!("{}", BASE64.encode(&private_key)); }"#,
            r#"fn f(password: &[u8]) { info!("{}", String::from_utf8_lossy(password)); }"#,
        ] {
            finds(code, 1);
        }
    }

    /// A name such as `sanitize` says little, so that is up to the model.
    #[test]
    fn a_variable_can_come_from_anywhere() {
        for value in [
            "mask(raw)",
            "unmask(raw)",
            "sanitize(raw)",
            "form.hash_map().get(name)",
            "{ hash(user); raw }",
        ] {
            let code = r#"fn f(raw: &str) { let password = VALUE; info!("{password}"); }"#;
            finds(&code.replace("VALUE", value), 1);
        }
        finds(
            r#"fn f(raw: &str) { let mut password = ""; password = raw; info!("{password}"); }"#,
            1,
        );
    }

    #[test]
    fn a_struct_that_shows_its_secret() {
        for code in [
            r#"fn f(c: Config) { info!("{:?}", c); }"#,
            r#"fn f(c: &Config) { info!("{c:#?}"); }"#,
            r#"fn f(c: Arc<Config>) { info!(config = ?c, "a"); }"#,
            r#"fn f(c: Option<Config>) { dbg!(&c); }"#,
            r#"fn new() -> Config { todo!() } fn f() { let c = new(); info!("{0:?}", c); }"#,
            r#"#[derive(Debug)] struct App { all: Vec<Config> } fn f(app: &App) { info!("{app:?}"); }"#,
            r#"#[derive(Debug)] enum Login { None, ApiKey(String) } fn f(l: Login) { info!("{l:?}"); }"#,
            r#"#[derive(Debug)] enum Login { Token { token: String } } fn f(l: Login) { info!("{l:?}"); }"#,
            r#"#[derive(Debug)] struct AccessToken(String); fn f(t: AccessToken) { info!("{t:?}"); }"#,
            r#"#[derive(Debug)] struct Keys { private_key: [u8; 32] } fn f(k: Keys) { info!("{k:?}"); }"#,
            r#"#[derive(Derivative)] #[derivative(Debug)] struct S { password: String } fn f(s: S) { info!("{s:?}"); }"#,
            r#"#[cfg_attr(feature = "a", derive(Debug))] struct S { password: String } fn f(s: S) { info!("{s:?}"); }"#,
            r#"#[derive(Debug)] struct S { password: Option<[u8; 32]> } fn f(s: S) { info!("{s:?}"); }"#,
            r#"#[derive(Debug)] struct S<T> { of: T } fn f(s: S<u8>, t: S<Config>) { info!("{s:?} {t:?}"); }"#,
            r#"fn f(c: &Arc<Mutex<Config>>) { info!("{c:?}"); }"#,
            r#"fn f(c: Config) { info!("{:?} {}", c, "a"); }"#,
            r#"fn f() { let c = Config::parse(); info!("{c:?}"); }"#,
            // These attributes do not hide it.
            r#"#[derive(Debug)] struct S { #[arg(help = "debug")] password: String } fn f(s: S) { info!("{s:?}"); }"#,
            r#"#[derive(Debug)] struct S { #[cfg(debug_assertions)] password: String } fn f(s: S) { info!("{s:?}"); }"#,
            // The other one with this name does not count.
            r#"#[cfg(a)] #[derive(Debug)] struct S { password: String } #[cfg(not(a))] #[derive(Debug)] struct S;
                fn f(s: S) { info!("{s:?}"); }"#,
        ] {
            finds(&format!("{CONFIG} {code}"), 1);
        }
    }

    #[test]
    fn instrument_logs_every_input() {
        for code in [
            "#[instrument] fn f(password: &str) {}",
            "#[tracing::instrument(skip(self), err)] fn f(&self, access_token: Option<&str>) {}",
            "#[cfg_attr(feature = \"log\", tracing::instrument(level = \"debug\"))] fn f(password: String) {}",
            "#[instrument(fields(id = %a.b(1)))] fn f(Json(config): Json<Config>) {}",
            "#[instrument(skip(db))] fn f(db: &Db, config: &Config) {}",
            "impl Config { #[instrument] fn f(&self) {} }",
            "#[instrument(skip_all, fields(id = 1, token = %access_token))] fn f(access_token: &str) {}",
            "#[instrument(fields(?password))] fn f(password: &str) {}",
        ] {
            finds(&format!("{CONFIG} {code}"), 1);
        }
        for code in [
            "#[instrument(skip(password))] fn f(password: &str) {}",
            "#[instrument(skip_all)] fn f(password: &str, config: Config) {}",
            "#[instrument(skip(self, config))] fn f(&self, config: Config) {}",
            "#[instrument(fields(password = \"hidden\"))] fn f(password: &str) {}",
            "#[instrument(fields(password))] fn f(password: &str) {}",
            "#[instrument(skip_all, fields(length = password.len()))] fn f(password: &str) {}",
            "#[instrument] fn f(password: SecretString, password_hash: &str) {}",
            "#[inline] fn f(password: &str) {}",
        ] {
            finds(&format!("{CONFIG} {code}"), 0);
        }
    }

    #[test]
    fn types_that_hide_it_are_fine() {
        for code in [
            r#"struct S { password: String } fn f(s: S) { info!("{s:?}"); }"#,
            r#"struct S { password: String } impl Debug for S { fn fmt(&self, f: &mut Formatter) -> Result { f.write_str("S") } }
                #[derive(Debug)] struct App { s: S } fn f(app: App) { info!("{app:?}"); }"#,
            r#"#[derive(Debug)] struct S { password: SecretString } fn f(s: S) { info!("{s:?} {:?}", s.password); }"#,
            r#"#[derive(Debug)] struct S { password: Zeroizing<String> } fn f(s: S) { info!("{s:?}"); }"#,
            r#"#[derive(Debug)] struct S { password: Hidden } struct Hidden(String); fn f(s: S) { info!("{s:?}"); }"#,
            r#"#[derive(Derivative)] #[derivative(Debug)] struct S { #[derivative(Debug = "ignore")] password: String }
                fn f(s: S) { info!("{s:?}"); }"#,
            r#"#[derive(Educe)] #[educe(Debug)] struct S { #[educe(Debug(ignore))] password: String } fn f(s: S) { info!("{s:?}"); }"#,
            r#"#[derive(derive_more::Debug)] struct S { #[debug(skip)] password: String } fn f(s: S) { info!("{s:?}"); }"#,
            r#"#[derive_where(Debug)] struct S { #[derive_where(skip)] password: String } fn f(s: S) { info!("{s:?}"); }"#,
            // It can be a type that hides its text.
            r#"use a::*; #[derive(Debug)] struct S { password: Option<Hidden> } fn f(s: S) { info!("{s:?}"); }"#,
            r#"#[derive(Debug)] struct S { private_key: Secret<[u8; 32]> } fn f(s: S) { info!("{s:?}"); }"#,
            // Somebody wrote what this shows.
            r#"#[derive(Debug)] struct S { password: String } fn f(s: S) { info!("{s}"); }"#,
            // Nothing prints it.
            r#"#[derive(Debug)] struct S { password: String } fn f(s: S) { save(s); info!("{:?}", 1); }"#,
        ] {
            finds(code, 0);
        }
    }

    #[test]
    fn other_things_with_such_a_name_are_fine() {
        for code in [
            r#"fn f(password_hash: &str, token_count: &str, public_key: &str, key: &str) {
                info!("{password_hash} {token_count} {public_key} {key}"); }"#,
            r#"fn f(password: bool, secret: u64) { info!("{password} {secret}"); }"#,
            r#"fn f(has_password: X, encrypted_private_key: &str) { info!("{has_password} {encrypted_private_key}"); }"#,
            r#"fn f(private_key: &Path) { info!("{} {private_key:?}", private_key.display()); }"#,
            r#"fn f(password: &str) { info!("{} {}", password.len(), password.is_empty()); }"#,
            r#"fn f(password: &str) { info!("the password is {}", mask(password)); }"#,
            r#"fn f() { let password = "***"; info!("{password}"); }"#,
            r#"fn f(api_key: &str) { info!("{}", &api_key[..4]); }"#,
            // What a parser calls a word.
            r#"fn f(token: &str) -> anyhow::Result<()> { bail!("did not expect {token}") }"#,
            r#"#[derive(Debug)] struct Word { token: String, line: u32 } fn f(w: Word) { info!("{w:?}"); }"#,
        ] {
            finds(code, 0);
        }
    }

    #[test]
    fn it_has_to_be_a_log_or_an_error() {
        for code in [
            r#"fn f(password: &str) { login(format!("{password}")).map_err(|e| Error::new(e))?; }"#,
            r#"fn f(api_key: &str) { let header = format!("Bearer {api_key}"); }"#,
            r#"fn f(api_key: &str) { println!("Your key: {api_key}"); }"#,
            r#"fn f(password: &str) { info!("the password is set"); }"#,
            r#"fn f(password: &str) { ensure!(password.len() > 8, "too short"); }"#,
        ] {
            finds(code, 0);
        }
    }

    #[test]
    fn only_a_name_needs_a_question() {
        let questions = |code: &str| {
            let found = check(SecretInLog).file("src/lib.rs", code).run();
            found[0].questions().len()
        };
        assert_eq!(
            questions(r#"fn f(password: &str) { info!("{password}"); }"#),
            1
        );
        assert_eq!(
            questions(&format!(
                r#"{CONFIG} fn f(c: Config) {{ info!("{{c:?}}"); }}"#
            )),
            0
        );
    }
}
