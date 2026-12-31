//! Which HTTP status an answer can have, as far as the code says it.

use std::collections::{BTreeSet, HashSet};

use zeroday_ast::{ExitKind, Kind, NodeId};

use crate::field_values::Reached;
use crate::texts::constant;
use crate::{Code, Exit};

/// How many pieces of code are read for one answer.
const MAX_PIECES: usize = 500;

/// The names of all statuses in the `http` crate.
#[rustfmt::skip]
const NAMES: [(u16, &str); 61] = [
    (100, "CONTINUE"), (101, "SWITCHING_PROTOCOLS"), (102, "PROCESSING"),
    (103, "EARLY_HINTS"), (200, "OK"), (201, "CREATED"), (202, "ACCEPTED"),
    (203, "NON_AUTHORITATIVE_INFORMATION"), (204, "NO_CONTENT"), (205, "RESET_CONTENT"),
    (206, "PARTIAL_CONTENT"), (207, "MULTI_STATUS"), (208, "ALREADY_REPORTED"), (226, "IM_USED"),
    (300, "MULTIPLE_CHOICES"), (301, "MOVED_PERMANENTLY"), (302, "FOUND"), (303, "SEE_OTHER"),
    (304, "NOT_MODIFIED"), (305, "USE_PROXY"), (307, "TEMPORARY_REDIRECT"),
    (308, "PERMANENT_REDIRECT"), (400, "BAD_REQUEST"), (401, "UNAUTHORIZED"),
    (402, "PAYMENT_REQUIRED"), (403, "FORBIDDEN"), (404, "NOT_FOUND"),
    (405, "METHOD_NOT_ALLOWED"), (406, "NOT_ACCEPTABLE"),
    (407, "PROXY_AUTHENTICATION_REQUIRED"), (408, "REQUEST_TIMEOUT"), (409, "CONFLICT"),
    (410, "GONE"), (411, "LENGTH_REQUIRED"), (412, "PRECONDITION_FAILED"),
    (413, "PAYLOAD_TOO_LARGE"), (414, "URI_TOO_LONG"), (415, "UNSUPPORTED_MEDIA_TYPE"),
    (416, "RANGE_NOT_SATISFIABLE"), (417, "EXPECTATION_FAILED"), (418, "IM_A_TEAPOT"),
    (421, "MISDIRECTED_REQUEST"), (422, "UNPROCESSABLE_ENTITY"), (423, "LOCKED"),
    (424, "FAILED_DEPENDENCY"), (425, "TOO_EARLY"), (426, "UPGRADE_REQUIRED"),
    (428, "PRECONDITION_REQUIRED"), (429, "TOO_MANY_REQUESTS"),
    (431, "REQUEST_HEADER_FIELDS_TOO_LARGE"), (451, "UNAVAILABLE_FOR_LEGAL_REASONS"),
    (500, "INTERNAL_SERVER_ERROR"), (501, "NOT_IMPLEMENTED"), (502, "BAD_GATEWAY"),
    (503, "SERVICE_UNAVAILABLE"), (504, "GATEWAY_TIMEOUT"),
    (505, "HTTP_VERSION_NOT_SUPPORTED"), (506, "VARIANT_ALSO_NEGOTIATES"),
    (507, "INSUFFICIENT_STORAGE"), (508, "LOOP_DETECTED"),
    (511, "NETWORK_AUTHENTICATION_REQUIRED"),
];

impl<'a> Exit<'a> {
    /// Whether the function did not stop with an error or panic, and did not refuse either. An
    /// answer with a status of 400 or more is a refusal, such as `StatusCode::NOT_FOUND`. If only
    /// one way to this value is no refusal, or nobody knows, this is `true`.
    ///
    /// The value can be from another function of yours. After `return refuse();` this is `false` if
    /// all that `refuse` can give is an `Err(..)` or a refusal. It is also `false` for
    /// `AppError::not_found("..").into_response()` if that puts a 404 into a field of the error,
    /// see [`Exit::possible_statuses`].
    ///
    /// This is for what only has to happen if the visitor got what they wanted. A transaction or a
    /// lock also has to end if a handler refuses, so ask [`Exit::is_error`] for those.
    pub fn ends_well(&self) -> bool {
        let is_good = |answer: &Answer| matches!(answer, Answer::Status(..400));
        !self.is_error()
            && answers(self).is_none_or(|all| all.is_empty() || all.iter().any(is_good))
    }

    /// Whether the function stops with an error or a panic here, such as `Err(..)`, `x?` or
    /// `bail!(..)`. An answer such as `StatusCode::NOT_FOUND` is none, and neither is
    /// `return save()`, which can give an error.
    ///
    /// ```
    /// use zeroday_sdk::{Exit, FileCx, Findings};
    ///
    /// /// After an error, everybody knows that nothing was saved. All other ways have to say how
    /// /// the transaction ends, also if the visitor gets a "not found".
    /// fn check_file(cx: &FileCx, out: &mut Findings) {
    ///     for begin in cx.method_calls("begin") {
    ///         let is_open = begin.if_it_says(true);
    ///         let mut exits =
    ///             is_open.exits_without(|code| matches!(code.name(), "commit" | "rollback"));
    ///         exits.retain(|exit| !exit.is_error());
    ///         if let Some(exit) = exits.first() {
    ///             out.report(exit.code, "this leaves the transaction open");
    ///         }
    ///     }
    /// }
    /// ```
    pub fn is_error(&self) -> bool {
        matches!(self.kind, ExitKind::Error | ExitKind::Panic)
    }

    /// Every HTTP status that this can answer with, from small to large. `None` if the code does
    /// not say it for one of the ways, as for a `Json(user)` or an error of your own. Most of the
    /// time a `Json(user)` is a 200, but the function that gets it can still change that.
    ///
    /// It knows `StatusCode::NOT_FOUND`, a tuple with it, `HttpResponse::NotFound()`,
    /// `Response::builder().status(404)` and the like, in an `Ok(..)`, an `Err(..)` and in
    /// `find(id).ok_or(StatusCode::NOT_FOUND)?`. It goes through variables that never change,
    /// constants and functions of your own. If the status is in a field, as in
    /// `(self.status, self.text).into_response()`, or an input, it looks at what is in there for
    /// this call, such as `AppError::not_found("..")`. That does not work if something can change
    /// the field later, as a `fn with_status(mut self, ..)` does. For an `Err(..)` with an error of
    /// your own it is always `None`.
    ///
    /// ```
    /// use zeroday_sdk::{Code, Exit};
    ///
    /// /// Where a handler tells a visitor that something is there, but not for them.
    /// fn tells_too_much<'a>(handler: Code<'a>) -> Vec<Exit<'a>> {
    ///     let mut exits = handler.exits_without(|_| false);
    ///     exits.retain(|exit| exit.possible_statuses().is_some_and(|all| all.contains(&403)));
    ///     exits
    /// }
    /// ```
    pub fn possible_statuses(&self) -> Option<Vec<u16>> {
        let all = answers(self)?.into_iter().map(|answer| match answer {
            Answer::Status(status) => Some(status),
            Answer::Error => None,
        });
        let all: Vec<u16> = all.collect::<Option<_>>()?;
        (!all.is_empty()).then_some(all)
    }
}

/// What a visitor gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Answer {
    Status(u16),
    /// An error, and we do not know its status.
    Error,
}

/// Which part of a value counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Part {
    /// All of it. It can be an answer, or a `Result` with one.
    All,
    /// What is in the `Ok`.
    Good,
    /// What is in the `Err`.
    Bad,
    /// It has to be an answer, and no `Result`.
    Answer,
    /// The part of a tuple with this number, which has to be an answer.
    Item(usize),
    /// It has to be a status or the number of one, such as `404`.
    Status,
}

/// Some code to read.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Job<'a> {
    at: Reached<'a>,
    part: Part,
    /// Whether it is in an `Err`.
    is_error: bool,
}

impl<'a> Job<'a> {
    fn new(code: Code<'a>, part: Part) -> Self {
        Job {
            at: Reached::by_nobody(code),
            part,
            is_error: false,
        }
    }

    /// Other code of the same function.
    fn to(&self, code: Code<'a>, part: Part) -> Self {
        Job {
            at: self.at.at(code),
            part,
            is_error: self.is_error,
        }
    }

    fn error(&self, code: Code<'a>) -> Self {
        Job {
            is_error: true,
            ..self.to(code, Part::Answer)
        }
    }

    /// The same part of other values.
    fn all(&self, values: impl IntoIterator<Item = Reached<'a>>) -> Found<'a> {
        let jobs = values.into_iter().map(|at| Job { at, ..self.clone() });
        Found::AnyOf(jobs.collect())
    }
}

/// What reading some code gave.
enum Found<'a> {
    Status(u16),
    /// The answer is one of these. Without any, this never gives one.
    AnyOf(Vec<Job<'a>>),
    /// An error that nobody knows more about, or one of these.
    ErrorOr(Vec<Job<'a>>),
    /// Only a call of the function around it can say this.
    Input,
    Unknown,
}

/// Everything that a function can answer with here. `None` if we do not know all of it.
fn answers(exit: &Exit) -> Option<BTreeSet<Answer>> {
    let (found, has_inputs) = read_all(exit, false);
    // It is more to read if each call of a function counts by itself, and most do not need it.
    match has_inputs {
        true => read_all(exit, true).0.or(found),
        false => found,
    }
}

/// The answers, and whether they need what the calls of a function say. With `by_call`, that is
/// what they are from.
fn read_all(exit: &Exit, by_call: bool) -> (Option<BTreeSet<Answer>>, bool) {
    let mut found = BTreeSet::new();
    let mut todo = Vec::new();
    let mut seen = HashSet::new();
    let mut has_inputs = false;
    let mut next = start(exit.code, exit.kind, Part::All);
    loop {
        if add(next, &mut found, &mut todo).is_none() {
            return (None, has_inputs);
        }
        let Some(job) = todo.pop() else {
            return (Some(found), has_inputs);
        };
        // A function that calls itself gives nothing new.
        if !seen.insert(job.clone()) {
            next = Found::AnyOf(vec![]);
            continue;
        }
        if seen.len() > MAX_PIECES {
            return (None, has_inputs);
        }
        let is_error = job.is_error || job.part == Part::Bad;
        next = read(job, by_call);
        has_inputs |= matches!(next, Found::Input);
        if is_error && matches!(next, Found::Input | Found::Unknown) {
            next = Found::ErrorOr(vec![]);
        }
    }
}

fn add<'a>(next: Found<'a>, found: &mut BTreeSet<Answer>, todo: &mut Vec<Job<'a>>) -> Option<()> {
    match next {
        Found::Status(status) => {
            found.insert(Answer::Status(status));
        }
        Found::AnyOf(jobs) => todo.extend(jobs),
        Found::ErrorOr(jobs) => {
            found.insert(Answer::Error);
            todo.extend(jobs);
        }
        Found::Input | Found::Unknown => return None,
    }
    Some(())
}

/// What a function gives where it ends.
fn start<'a>(code: Code<'a>, kind: ExitKind, part: Part) -> Found<'a> {
    let job = |code, part| Found::AnyOf(vec![Job::new(code, part)]);
    if kind == ExitKind::Panic {
        return Found::AnyOf(vec![]);
    }
    // The code of an error can be all of `find()?` or `bail!(..)`, and that is not what it gives.
    let error = (kind == ExitKind::Error).then_some(code);
    let Some(value) = Exit { code, kind }.value().or(error) else {
        return Found::Unknown;
    };
    match (kind, value.kind()) {
        (ExitKind::Error, _) if part == Part::Good => Found::AnyOf(vec![]),
        (ExitKind::Error, _) if !matches!(part, Part::All | Part::Bad) => Found::Unknown,
        (ExitKind::Error, &Kind::OrReturn { value }) => job(code.at(value), Part::Bad),
        (ExitKind::Error, Kind::Macro { .. }) => Found::ErrorOr(vec![]),
        _ => job(value, part),
    }
}

fn read(job: Job<'_>, by_call: bool) -> Found<'_> {
    let (code, part) = (job.at.code, job.part);
    if part == Part::Status
        && let Some(status) = number(code)
    {
        return Found::Status(status);
    }
    let same = |node| Found::AnyOf(vec![job.to(code.at(node), part)]);
    match *code.kind() {
        Kind::Block { .. } | Kind::If { .. } | Kind::Match { .. } | Kind::Macro { .. } => {
            let last = code.last_values();
            match last == [code] {
                true => if_it_goes_on(code),
                false => {
                    let last = last.into_iter().map(|value| job.to(value, part));
                    Found::AnyOf(last.collect())
                }
            }
        }
        // The function is over here, and that is another exit.
        Kind::Return { .. } | Kind::Break { .. } | Kind::Continue { .. } => Found::AnyOf(vec![]),
        Kind::Borrow { value, .. } | Kind::Named { value, .. } | Kind::Await { value } => {
            same(value)
        }
        Kind::OrReturn { value } if !matches!(part, Part::Bad | Part::Item(_)) => {
            Found::AnyOf(vec![job.to(code.at(value), Part::Good)])
        }
        Kind::Async { .. } => read_functions(&job, vec![code], false),
        Kind::Path { .. } => read_name(&job),
        Kind::Field { of: on, name } => field_of(&job, code.at(on), code.text_of(name)),
        Kind::List { ref items } if let Part::Item(number) = part => {
            let is_tuple = code.text().starts_with('(');
            match items.get(number).filter(|_| is_tuple) {
                Some(&item) => Found::AnyOf(vec![job.to(code.at(item), Part::Answer)]),
                None => Found::Unknown,
            }
        }
        // In axum, the status is the first one of a tuple, whatever comes after it. In actix, it is
        // the last one of a pair.
        Kind::List { ref items } if code.text().starts_with('(') => match items[..] {
            [first, last] if !is_status(code.at(first)) && named(code.at(last)).is_some() => {
                Found::AnyOf(vec![job.to(code.at(last), Part::Answer)])
            }
            [first, _, ..] => Found::AnyOf(vec![job.to(code.at(first), Part::Answer)]),
            _ => Found::Unknown,
        },
        Kind::Call { .. } | Kind::MethodCall { .. } => {
            let own = code.possible_bodies().unwrap_or_default();
            match code.kind() {
                _ if !own.is_empty() => read_functions(&job, own, by_call),
                // Nobody knows which part of the `Ok(..)` it is.
                _ if matches!(part, Part::Item(_)) => Found::Unknown,
                Kind::Call { .. } => read_call(&job),
                _ => read_method(&job),
            }
        }
        _ => Found::Unknown,
    }
}

/// For code that has no value that we can read, but that maybe never gets to its end.
fn if_it_goes_on(code: Code<'_>) -> Found<'_> {
    match code.always_leaves() {
        true => Found::AnyOf(vec![]),
        false => Found::Unknown,
    }
}

/// Everything that some functions, closures or `async` blocks can give. With `is_call`, the code
/// calls them, and what it gives them counts.
fn read_functions<'a>(job: &Job<'a>, functions: Vec<Code<'a>>, is_call: bool) -> Found<'a> {
    let mut all = Vec::new();
    let mut has_error = false;
    for function in functions {
        for exit in function.exits_without(|_| false) {
            match start(exit.code, exit.kind, job.part) {
                Found::Status(_) | Found::Input | Found::Unknown => return Found::Unknown,
                Found::ErrorOr(_) => has_error = true,
                Found::AnyOf(jobs) => all.extend(jobs.into_iter().map(|found| Job {
                    at: match (is_call, found.at.code) {
                        (true, code) => job.at.inside(function, code),
                        (false, code) => job.at.at(code),
                    },
                    is_error: job.is_error || found.is_error,
                    ..found
                })),
            }
        }
    }
    match has_error {
        true => Found::ErrorOr(all),
        false => Found::AnyOf(all),
    }
}

/// A status such as `StatusCode::NOT_FOUND`, a variable that never changes, or a constant.
fn read_name<'a>(job: &Job<'a>) -> Found<'a> {
    let code = job.at.code;
    if let Some(status) = named(code) {
        return Found::Status(status);
    }
    let project = code.project();
    let values = match code.source().names.variable(code.place.node) {
        // After `let b = &mut HttpResponse::NotFound();`, a `b.status(..)` changes it.
        Some(_) if code.is_mutable_reference() => return Found::Unknown,
        Some(_) => code.each_made_from(),
        None => {
            let constants = project.calls().constants(project, code.place);
            let constants = constants.into_iter().flatten();
            let values = constants.map(|place| constant(Code { place, ..code }));
            values.collect::<Option<_>>().unwrap_or_default()
        }
    };
    if !values.is_empty() {
        return job.all(values.into_iter().map(|value| job.at.at(value)));
    }
    if let Some(given) = job.at.given() {
        return job.all([given]);
    }
    match code.created_by() {
        Some(by) if matches!(by.kind(), Kind::Param { .. }) => Found::Input,
        _ => read_part(job).unwrap_or(Found::Unknown),
    }
}

/// For the `status` in `let (status, text) = x;` or `let Failed { status, .. } = x;`, that part of
/// the `x`.
fn read_part<'a>(job: &Job<'a>) -> Option<Found<'a>> {
    let code = job.at.code;
    let names = &code.source().names;
    let mut versions = names.versions_of(code.place.node);
    // With a `#[cfg(..)]` there can be more.
    let (Some(one), None) = (versions.next(), versions.next()) else {
        return None;
    };
    let name = code.at(names.created_at(one));
    let Kind::Binding { mutable: false, .. } = name.kind() else {
        return None;
    };
    let mut around = name.around();
    let mut part = around.next()?;
    let mut field = None;
    if let Kind::Named { .. } = part.kind() {
        field = Some(part.name());
        part = around.next()?;
    }
    let Kind::Pattern { path, ref parts } = *part.kind() else {
        return None;
    };
    let by = around.next()?;
    let value = by
        .value()
        .filter(|_| matches!(by.kind(), Kind::Let { .. }))?;
    let number = || {
        let number = parts.iter().position(|&one| part.at(one) == name)?;
        // Nobody knows how many parts a `..` stands for.
        let is_rest = |&one: &NodeId| part.at(one).text() == "..";
        (!parts[..number].iter().any(is_rest)).then_some(number)
    };
    match (path, field) {
        (Some(path), _) if part.at(path).is_a_struct() => Some(match field {
            Some(field) => field_of(job, value, field),
            None => field_of(job, value, &number()?.to_string()),
        }),
        (None, None) if part.text().starts_with('(') => {
            let part = Part::Item(number()?);
            Some(Found::AnyOf(vec![job.to(value, part)]))
        }
        _ => None,
    }
}

/// What a field has in some value, as in `self.status`.
fn field_of<'a>(job: &Job<'a>, on: Code<'a>, field: &str) -> Found<'a> {
    match job.at.at(on).field_values(field) {
        Some(values) => job.all(values),
        None => Found::Input,
    }
}

/// What a function of a library gives.
fn read_call<'a>(job: &Job<'a>) -> Found<'a> {
    let (code, part) = (job.at.code, job.part);
    let Some(first) = code.arg(0) else {
        return made_by(code).map_or(Found::Unknown, |made| match made {
            Made::Status(status) => Found::Status(status),
            _ => Found::Unknown,
        });
    };
    match (code.name(), part) {
        ("Ok", Part::All | Part::Good) => return Found::AnyOf(vec![job.to(first, Part::Answer)]),
        ("Err", Part::All | Part::Bad) => return Found::AnyOf(vec![job.error(first)]),
        ("Ok", Part::Bad) | ("Err", Part::Good) => return Found::AnyOf(vec![]),
        ("Ok" | "Err", Part::Answer) => return Found::Unknown,
        _ => {}
    }
    match made_by(code) {
        Some(Made::Status(status)) => Found::Status(status),
        Some(Made::Number) => Found::AnyOf(vec![job.to(first, Part::Status)]),
        Some(Made::Arg(number)) => match code.arg(number) {
            Some(arg) => Found::AnyOf(vec![job.to(arg, part)]),
            None => Found::Unknown,
        },
        None => Found::Unknown,
    }
}

/// What a method of a library gives.
fn read_method<'a>(job: &Job<'a>) -> Found<'a> {
    let (code, part) = (job.at.code, job.part);
    let args = code.args();
    let Some(on) = code.receiver() else {
        return Found::Unknown;
    };
    let good = || job.to(on, Part::Good);
    match (code.name(), &args[..]) {
        ("status" | "with_status", &[status]) => Found::AnyOf(vec![job.to(status, Part::Status)]),
        ("expect" | "unwrap", _) => Found::AnyOf(vec![good()]),
        ("map_err" | "ok_or" | "ok_or_else", _) if part == Part::Good => Found::AnyOf(vec![good()]),
        ("ok_or", &[error]) if part != Part::Answer => {
            let good = (part == Part::All).then(good);
            Found::AnyOf(good.into_iter().chain([job.error(error)]).collect())
        }
        ("map_err" | "ok_or_else", &[error]) if part != Part::Answer => {
            let good = (part == Part::All).then(good).into_iter();
            match closure_answers(job, error) {
                Some(errors) => {
                    let errors = errors.into_iter().map(|one| job.error(one.at.code));
                    Found::AnyOf(good.chain(errors).collect())
                }
                None => Found::ErrorOr(good.collect()),
            }
        }
        ("unwrap_or", &[other]) => Found::AnyOf(vec![good(), job.to(other, Part::Answer)]),
        ("unwrap_or_else", &[other]) => match closure_answers(job, other) {
            Some(others) => Found::AnyOf(others.into_iter().chain([good()]).collect()),
            None => Found::Unknown,
        },
        (name, _) if keeps_the_status(name) => Found::AnyOf(vec![job.to(on, part)]),
        _ => Found::Unknown,
    }
}

/// What a closure gives, as in `map_err(|_| StatusCode::BAD_REQUEST)`. `None` for a function, and
/// if it can give a `Result`.
fn closure_answers<'a>(job: &Job<'a>, closure: Code<'a>) -> Option<Vec<Job<'a>>> {
    let Kind::Closure { .. } = closure.kind() else {
        return None;
    };
    match read_functions(&job.to(closure, Part::Answer), vec![closure], false) {
        Found::AnyOf(all) => Some(all),
        _ => None,
    }
}

/// Whether an answer, or what builds it, has the same status after a method.
fn keeps_the_status(method: &str) -> bool {
    #[rustfmt::skip]
    const METHODS: [&str; 30] = [
        "append_header", "body", "boxed", "clone", "content_type", "cookie", "extension",
        "finish", "force_close", "header", "headers", "insert_header", "into", "into_body",
        "into_response", "json", "keep_alive", "map_body", "map_into_boxed_body",
        "map_into_left_body", "map_into_right_body", "message_body", "no_chunking", "reason",
        "respond_to", "streaming", "typed_header", "version", "with_content_type", "with_header",
    ];
    METHODS.contains(&method)
}

/// Where the status of an answer comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Made {
    Status(u16),
    /// From the argument with this number.
    Arg(usize),
    /// From the first argument, as a number.
    Number,
}

/// How a function of a library makes an answer or a status.
fn made_by(call: Code) -> Option<Made> {
    let names = call.full_names();
    let is_own = names.iter().any(|name| call.project().is_own(name));
    names.iter().find_map(|name| made(name)).filter(|_| !is_own)
}

fn made(function: &str) -> Option<Made> {
    const LIBRARIES: [&str; 10] = [
        "actix_http",
        "actix_web",
        "axum",
        "axum_core",
        "http",
        "hyper",
        "poem",
        "rocket",
        "salvo",
        "warp",
    ];

    let library = function.split("::").next()?;
    let mut names = function.rsplit("::");
    let (name, owner) = (names.next()?, names.next()?);
    if !LIBRARIES.contains(&library) {
        return None;
    }
    let by_name = |name: &str| status_called(name).map(Made::Status);
    match (owner, name) {
        ("HttpResponse", "build" | "new" | "with_body") => Some(Made::Arg(0)),
        ("HttpResponseBuilder", "new") => Some(Made::Arg(0)),
        ("StatusCode", "from_u16") | ("Status", "from_code" | "new") => Some(Made::Number),
        // What is not said is a 200. In salvo it depends on the rest.
        ("Response", "builder" | "new") if library != "salvo" => Some(Made::Status(200)),
        ("status", "Custom") => Some(Made::Arg(0)),
        ("reply", "with_status") => Some(Made::Arg(1)),
        ("Error", "from_status") | ("IntoResponse", "into_response") => Some(Made::Arg(0)),
        ("Error", "from_string") => Some(Made::Arg(1)),
        ("HttpResponse" | "StatusError" | "status", _) => by_name(name),
        // `actix_web::error::ErrorNotFound`
        ("error", _) => by_name(name.strip_prefix("Error")?),
        _ => None,
    }
}

/// The status of a constant such as `StatusCode::NOT_FOUND`, or `Status::NotFound` in rocket.
fn named(code: Code) -> Option<u16> {
    if !matches!(code.kind(), Kind::Path { .. }) {
        return None;
    }
    let names = code.full_names();
    let is_own = names.iter().any(|name| code.project().is_own(name));
    let status = |name: &String| {
        let mut parts = name.rsplit("::");
        let (name, owner) = (parts.next()?, parts.next()?);
        let is_rocket = || parts.last() == Some("rocket");
        let is_it = owner == "StatusCode" || owner == "Status" && is_rocket();
        status_called(name).filter(|_| is_it)
    };
    names.iter().find_map(status).filter(|_| !is_own)
}

fn is_status(code: Code) -> bool {
    named(code).is_some() || code.has_type("StatusCode")
}

/// The status with a name such as `NOT_FOUND`, `NotFound` or `not_found`.
fn status_called(name: &str) -> Option<u16> {
    let letters = |name: &str| -> String {
        let letters = name.chars().filter(|&letter| letter != '_');
        letters.map(|letter| letter.to_ascii_lowercase()).collect()
    };
    let wanted = letters(name);
    let mut all = NAMES.iter();
    let found = all.find(|(_, name)| letters(name) == wanted);
    found.map(|&(status, _)| status)
}

/// The `404` in `StatusCode::from_u16(404)`.
fn number(code: Code) -> Option<u16> {
    let number = code.number().and_then(|number| u16::try_from(number).ok());
    number.filter(|number| (100..1000).contains(number))
}
