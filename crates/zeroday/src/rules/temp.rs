use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use zeroday_sdk::{
    Code, Example, Findings, FormatPart, Kind, Limits, Literal, Plugin, ProjectCx, Route, Taint,
    any_of, value_of,
};

/// Reports a file, folder or socket that gets a name which others can guess, in a folder
/// where every user of the computer can write, such as `/tmp/app.pid`. Somebody else can
/// make it first. For a file that can be a link, and then your program writes to where it
/// leads. If it is a folder, it belongs to them, so they can change what you put in there.
///
/// Linux often stops such links, but not a folder that somebody else made. The number of the
/// process is easy to guess, so it does not help.
///
/// To fix it, use the `tempfile` crate, which picks a random name. For a file that others
/// have to find, use a folder of the user, such as `$XDG_RUNTIME_DIR`, or `/run/app` for a
/// service. `create_new(true)` and a folder with the mode `0o700` are fine too.
///
/// It does not see a path that goes to another program or to a library that it does not
/// know, such as a database, and none that only a config file, `$TMPDIR` or a
/// `default_value` of clap has. If a program makes the folder of a file with
/// `path.parent()`, it only looks at the file. To know what is random, it goes by words in
/// the code such as `uuid`, `token` or `now`.
///
/// It also leaves out tests, what is only used if there is no home folder, code for
/// Windows, and a file that is opened with neither `append` nor `truncate`, such as one to
/// lock. On macOS, `temp_dir` is a folder of the user, so there only `/tmp` counts.
pub struct FixedTempFile;

const IS_OWN: &str = "Is one of these true for the file or folder in `matched`: its name has a \
                      random part, it is in a folder that `create_dir` or `mkdir` made just \
                      before, or the code stops if it belongs to another user? The number of the \
                      process, the name of a user, `create_dir_all`, calling `exists`, or removing \
                      an old file first does not count.";

/// Every user can write there.
const SHARED: &[&str] = &["/dev/shm", "/tmp", "/var/tmp"];

/// Functions that make a file, folder or socket, or write to one that is there already. The
/// path comes first.
const MAKES: &[&str] = &[
    "File::create",
    "File::create_buffered",
    "UnixDatagram::bind",
    "UnixListener::bind",
    "async_fs::create_dir_all",
    "async_fs::write",
    "async_std::fs::create_dir_all",
    "async_std::fs::write",
    "fern::log_file",
    "fs_err::create_dir_all",
    "fs_err::tokio::create_dir_all",
    "fs_err::tokio::write",
    "fs_err::write",
    "smol::fs::create_dir_all",
    "smol::fs::write",
    "std::fs::create_dir_all",
    "std::fs::write",
    "tokio::fs::create_dir_all",
    "tokio::fs::write",
    "tracing_appender::rolling::daily",
    "tracing_appender::rolling::hourly",
    "tracing_appender::rolling::minutely",
    "tracing_appender::rolling::never",
    "tracing_appender::rolling::weekly",
];

/// The path that they write to comes second.
const COPIES: &[&str] = &[
    "async_fs::copy",
    "async_std::fs::copy",
    "fs_err::copy",
    "fs_err::tokio::copy",
    "smol::fs::copy",
    "std::fs::copy",
    "tokio::fs::copy",
    "tracing_appender::rolling::RollingFileAppender::new",
];

/// Functions and methods that give the same path or text back, in another type.
const WRAPS: &[&str] = &[
    "Arc",
    "Box",
    "Cow",
    "OsString",
    "Path",
    "PathBuf",
    "String",
    "Utf8Path",
    "Utf8PathBuf",
];
/// These get a closure that makes it.
const LAZY: &[&str] = &["Lazy", "LazyCell", "LazyLock"];
const SAME: &[&str] = &["Ok", "Some", "canonicalize", "display"];

/// Words for something that others cannot guess, or only with a lot of luck.
const RANDOM: &[&str] = &[
    "alphanumeric",
    "cuid",
    "elapsed",
    "epoch",
    "fastrand",
    "instant",
    "ksuid",
    "micros",
    "millis",
    "nanoid",
    "nanos",
    "nonce",
    "now",
    "osrng",
    "rand",
    "random",
    "rng",
    "salt",
    "secs",
    "seed",
    "systemtime",
    "time",
    "timestamp",
    "token",
    "ulid",
    "unique",
    "uuid",
    "xid",
];

/// Words for code that nobody runs for real.
const TESTS: &[&str] = &[
    "bench",
    "benches",
    "benchmark",
    "benchmarks",
    "dummy",
    "e2e",
    "fixture",
    "fuzz",
    "mock",
    "stub",
    "test",
    "testing",
    "tests",
];

/// Words of a condition about the folder of the user.
const HOME: &[&str] = &["basedirs", "dirs", "home", "homedir", "projectdirs", "xdg"];

/// The same for functions. A setting can have such a name too, but it is no call.
const HOME_CALLS: &[&str] = &[
    "cache_dir()",
    "config_dir()",
    "data_dir()",
    "data_local_dir()",
    "runtime_dir()",
    "state_dir()",
];

/// How many steps to go from a path to its folder, and how many parts a name can have.
const MAX_STEPS: usize = 50;

/// How much code to look through for a word such as `uuid`.
const MAX_CODE: usize = 1000;

/// How many calls to look at that can set the mode of a folder.
const MAX_CALLS: usize = 200;

/// Linux allows no longer path.
const MAX_LENGTH: usize = 4096;

/// What comes after the shared folder in a path.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Name {
    /// Nothing, so it is the folder itself.
    Missing,
    /// Others can guess it, or it does not look random.
    Guessable,
    /// Others can guess the folder that it is in, as for `/tmp/app/{uuid}`.
    InGuessable,
    Random,
}

/// A path in a shared folder.
#[derive(Clone, Copy)]
struct Shared<'a> {
    /// The code with the name of the folder, such as `temp_dir()`.
    folder: Code<'a>,
    /// What gives the first part after the folder, such as `temp_dir().join("app")`.
    named_by: Code<'a>,
    name: Name,
    /// Whether there are more parts, as in `/tmp/app/a.json`.
    has_more: bool,
}

impl Plugin for FixedTempFile {
    fn id(&self) -> &'static str {
        "fixed-temp-file"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let paths = Paths::new(cx);
        let names = cx.find(|code| paths.is_guessable_for_real(code));
        let sinks = cx.find(|code| paths.written_to(code).is_some());
        if names.is_empty() || sinks.is_empty() {
            return;
        }
        let mut taint = Taint::new().source(value_of(names)).unknown_is_clean();
        for number in 0..=1 {
            let calls = sinks.iter().copied();
            let calls: Vec<_> = calls
                .filter(|&code| paths.written_to(code) == Some(number))
                .collect();
            // An empty one would be listed as a mistake.
            if !calls.is_empty() {
                taint = taint.sink(any_of(calls).arg(number));
            }
        }

        // Whoever owns the folder can also change what is in it, so that comes first.
        let mut routes = cx.taint(taint);
        routes.sort_by_key(|route| (!is_folder(route.sink()), route.steps().len()));
        let mut seen = HashSet::new();
        for route in routes {
            let sink = route.sink();
            if let Some(folder) = paths.is_a_problem(&route)
                && seen.insert(folder)
            {
                out.report_route(&route, message(sink))
                    .dismiss_if_yes("is_own", IS_OWN);
            }
        }
    }

    /// On a longer way, it is mostly another path that ends up there.
    fn limits(&self) -> Limits {
        Limits::new().max_steps(20)
    }

    fn examples(&self) -> Vec<Example> {
        [bugs(), safe_ones()].into_iter().flatten().collect()
    }
}

fn bugs() -> Vec<Example> {
    let bug = |code| Example::bug("is_own", code);
    vec![
        bug(r#"
fn save_pid() -> io::Result<()> {
    std::fs::write("/tmp/backupd.pid", std::process::id().to_string())
}"#),
        // Somebody can make it again right after it is removed.
        bug(r#"
fn save_report(report: &Report) -> Result<(), Error> {
    let path = std::env::temp_dir().join("backup-report.json");
    let _ = std::fs::remove_file(&path);
    let file = std::fs::File::create(&path)?;
    serde_json::to_writer(file, report)?;
    Ok(())
}"#),
        bug(r#"
fn work_folder() -> io::Result<PathBuf> {
    let folder = std::env::temp_dir().join(format!("backup-{}", std::process::id()));
    std::fs::create_dir_all(&folder)?;
    Ok(folder)
}"#),
        bug(r#"
fn cache_folder(user: &str) -> io::Result<PathBuf> {
    let folder = PathBuf::from(format!("/tmp/backup-{user}"));
    if !folder.exists() { std::fs::create_dir_all(&folder)?; }
    Ok(folder)
}"#),
        // Runs whatever is there already.
        bug(r#"
fn stop_all(process: u32) -> io::Result<()> {
    let script = std::env::temp_dir().join("backup-stop.sh");
    if !script.exists() { std::fs::write(&script, STOP_SCRIPT)?; }
    Command::new("sh").arg(&script).arg(process.to_string()).status()?;
    Ok(())
}"#),
        bug(r#"
async fn listen() -> io::Result<UnixListener> {
    let _ = std::fs::remove_file("/tmp/backupd.sock");
    tokio::net::UnixListener::bind("/tmp/backupd.sock")
}"#),
        // Only the file has a random name, and not the folder around it.
        bug(r#"
fn save_upload(data: &[u8]) -> io::Result<PathBuf> {
    let folder = std::env::temp_dir().join("backup-uploads");
    std::fs::create_dir_all(&folder)?;
    let path = folder.join(Uuid::new_v4().to_string());
    std::fs::write(&path, data)?;
    Ok(path)
}"#),
        // Too late, the file can be somebody else's by then.
        bug(r#"
fn save_token(token: &str) -> io::Result<()> {
    let path = Path::new("/tmp/backup-token");
    std::fs::write(path, token)?;
    std::fs::set_permissions(path, Permissions::from_mode(0o600))
}"#),
    ]
}

fn safe_ones() -> Vec<Example> {
    let safe = |code| Example::safe("is_own", code);
    vec![
        safe(
            r#"
fn work_folder() -> Result<PathBuf, Error> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes)?;
    let folder = std::env::temp_dir().join(format!("backup-{}", hex::encode(bytes)));
    std::fs::create_dir_all(&folder)?;
    Ok(folder)
}"#,
        ),
        safe(
            r#"
fn cache_folder() -> Result<PathBuf, Error> {
    let folder = std::env::temp_dir().join("backup-cache");
    std::fs::create_dir_all(&folder)?;
    let info = std::fs::symlink_metadata(&folder)?;
    if !info.is_dir() || info.uid() != nix::unistd::geteuid().as_raw() {
        return Err(Error::FolderOfSomebodyElse);
    }
    Ok(folder)
}"#,
        ),
        safe(
            r#"
fn cache_folder() -> Result<PathBuf, Error> {
    let folder = PathBuf::from("/tmp/backup-cache");
    std::fs::create_dir_all(&folder)?;
    must_be_mine(&folder)?;
    Ok(folder)
}
fn must_be_mine(folder: &Path) -> Result<(), Error> {
    let info = std::fs::symlink_metadata(folder)?;
    let is_mine = info.is_dir() && info.uid() == rustix::process::geteuid().as_raw();
    if is_mine { Ok(()) } else { Err(Error::FolderOfSomebodyElse) }
}"#,
        ),
        // `create_dir` stops if there is something with that name.
        safe(
            r#"
fn save_parts(parts: &[Part]) -> io::Result<PathBuf> {
    let folder = std::env::temp_dir().join("backup-parts");
    std::fs::create_dir(&folder)?;
    for (number, part) in parts.iter().enumerate() {
        std::fs::write(folder.join(number.to_string()), &part.data)?;
    }
    Ok(folder)
}"#,
        ),
        safe(
            r#"
fn new_folder() -> io::Result<PathBuf> {
    for number in 0..1000 {
        let folder = std::env::temp_dir().join(format!("backup-{number}"));
        if std::fs::create_dir(&folder).is_ok() {
            std::fs::write(folder.join("lock"), "")?;
            return Ok(folder);
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}"#,
        ),
        safe(
            r#"
fn socket() -> Result<UnixListener, Error> {
    let folder = Path::new("/tmp/backupd");
    nix::unistd::mkdir(folder, Mode::from_bits_truncate(ONLY_OWNER))?;
    Ok(UnixListener::bind(folder.join("socket"))?)
}"#,
        ),
    ]
}

fn is_folder(sink: Code) -> bool {
    sink.name() == "create_dir_all" || sink.name() == "create" && sink.receiver().is_some()
}

fn message(sink: Code) -> &'static str {
    if is_folder(sink) {
        "others can guess the name of this folder and make it first, because every user can write \
         to the folder around it. It is then theirs, and they can change what is in it"
    } else if sink.name() == "bind" {
        "others can guess the name of this socket and make it first, because every user can write \
         to the folder around it. Whoever looks for this program then talks to theirs"
    } else {
        "others can guess the name of this file and put a link there first, because every user can \
         write to the folder around it. This then writes to where it leads, or does not work"
    }
}

/// What a path is made of, from left to right.
#[derive(Clone, Copy)]
enum Piece<'a> {
    Text(&'a str),
    Code(Code<'a>),
}

/// The place where a variable is created, and its name.
type Variable<'a> = (Code<'a>, &'a str);

/// Finds paths in a shared folder, and what is written there.
struct Paths<'a> {
    /// The constants with a shared folder in them, by their full names.
    globals: HashMap<String, Code<'a>>,
    /// The first thing that is added to a variable, as in `path.push("a")`.
    added: HashMap<Variable<'a>, Code<'a>>,
    /// The options that are set in a variable, as in `options.create(true)`.
    options: HashMap<Variable<'a>, HashSet<&'a str>>,
    /// Whether some code gives a random name.
    random: RefCell<HashMap<Code<'a>, bool>>,
}

impl<'a> Paths<'a> {
    fn new(cx: &ProjectCx<'a>) -> Self {
        let mut paths = Paths {
            globals: HashMap::new(),
            added: HashMap::new(),
            options: HashMap::new(),
            random: RefCell::default(),
        };
        let is_shared = |text: &str| {
            let mut all = SHARED.iter().chain(&["temp_dir"]);
            all.any(|folder| text.contains(folder))
        };
        for code in cx.find(|code| matches!(code.kind(), Kind::Global { .. })) {
            if is_shared(code.text()) {
                let names = code.full_names().into_iter();
                paths.globals.extend(names.map(|name| (name, code)));
            }
        }
        for call in cx.find(|code| matches!(code.kind(), Kind::MethodCall { .. })) {
            let Some(variable) = variable(start(call)) else {
                continue;
            };
            if ADDS.contains(&call.name()) {
                paths.added.entry(variable).or_insert(call);
            }
            if let Some(option) = option(call) {
                paths.options.entry(variable).or_default().insert(option);
            }
        }
        paths
    }

    /// Whether this is all of a path in a shared folder, with a name that others can guess.
    fn is_guessable(&self, code: Code<'a>) -> bool {
        let is_it = |shared: Shared| matches!(shared.name, Name::Guessable | Name::InGuessable);
        let is_part = || code.parent().is_some_and(|it| self.shared(it).is_some());
        self.shared(code).is_some_and(is_it) && !is_part()
    }

    /// The same, but only for a path that a real user can get. A route has one of several paths
    /// that end up in the same call, so the others must not get that far.
    fn is_guessable_for_real(&self, code: Code<'a>) -> bool {
        let is_real = |shared: Shared| {
            let is_fine = |code| is_elsewhere(code, shared.folder) || is_for_tests(code);
            ![shared.folder, code].into_iter().any(is_fine)
                && ![shared.folder, code]
                    .iter()
                    .any(|code| has_word(code.text(), TESTS))
                && !is_without_home(code)
        };
        self.is_guessable(code) && self.shared(code).is_some_and(is_real)
    }

    /// Goes from a path to the folder at its start.
    fn shared(&self, mut code: Code<'a>) -> Option<Shared<'a>> {
        // What comes after `code`, from right to left.
        let mut rest = Vec::new();
        let mut named_by = code;
        for _ in 0..MAX_STEPS {
            if let Some(inside) = same(code) {
                code = inside;
                continue;
            }
            // What adds to the path in this step.
            let mut step = code;
            let count = rest.len();
            code = match code.kind() {
                Kind::Literal(Literal::Text) => {
                    let text = after_folder(content(code)?)?;
                    if !text.trim_matches('/').is_empty() {
                        named_by = code;
                    }
                    rest.push(Piece::Text(text));
                    return Some(self.with_name(code, named_by, rest));
                }
                Kind::Call { .. } if code.is_named("std::env::temp_dir") => {
                    return Some(self.with_name(code, named_by, rest));
                }
                Kind::Path { .. } => {
                    let added = variable(code).and_then(|it| self.added.get(&it));
                    if let Some(call) = added.filter(|call| call.is_written_before(code)) {
                        rest.extend(joined(*call)?);
                        step = *call;
                    }
                    self.value(code)?
                }
                Kind::MethodCall { receiver, .. } if JOINS.contains(&code.name()) => {
                    rest.extend(joined(code)?);
                    code.at(*receiver)
                }
                // `"/tmp/".to_owned() + name`
                Kind::Binary { op, left, right } if code.text_of(*op) == "+" => {
                    rest.push(Piece::Code(code.at(*right)));
                    code.at(*left)
                }
                Kind::Macro { .. } => {
                    let mut pieces = pieces(code)?.into_iter();
                    let first = pieces.find(|piece| !matches!(piece, Piece::Text("")))?;
                    rest.extend(pieces.rev());
                    match first {
                        Piece::Text(text) => {
                            rest.push(Piece::Text(after_folder(text)?));
                            return Some(self.with_name(code, code, rest));
                        }
                        // `format!("{}/app.pid", temp_dir().display())`
                        Piece::Code(folder) => folder,
                    }
                }
                _ => return None,
            };
            if rest.len() > count {
                named_by = step;
            }
        }
        None
    }

    /// `rest` is what comes after the folder, from right to left. Only the first part after
    /// the folder matters, because whoever has `/tmp/app` can change all that is in it.
    fn with_name(&self, folder: Code<'a>, named_by: Code<'a>, rest: Vec<Piece<'a>>) -> Shared<'a> {
        // Whether the first part is random.
        let mut first = None;
        let mut is_first = true;
        let mut has_random = false;
        for piece in rest.into_iter().rev() {
            let text = match piece {
                Piece::Text(text) => text,
                Piece::Code(code) => match content(code) {
                    Some(text) => text,
                    None => {
                        let is_random = self.is_random(code);
                        has_random |= is_random;
                        if is_first {
                            first = Some(first == Some(true) || is_random);
                        }
                        continue;
                    }
                },
            };
            let text = match first {
                None => text.trim_start_matches('/'),
                Some(_) => text,
            };
            is_first &= !text.contains('/');
            if !text.is_empty() {
                first = first.or(Some(false));
            }
        }
        let name = match first {
            None => Name::Missing,
            Some(true) => Name::Random,
            Some(false) if has_random => Name::InGuessable,
            Some(false) => Name::Guessable,
        };
        Shared {
            folder,
            named_by,
            name,
            has_more: !is_first,
        }
    }

    /// Whether some code gives a name that others cannot guess, going by the words in it, in
    /// what its variables are set to, and in the functions that it calls.
    fn is_random(&self, code: Code<'a>) -> bool {
        if let Some(&known) = self.random.borrow().get(&code) {
            return known;
        }
        let mut seen = HashSet::new();
        // Whether it is in this function, and not in one that it calls.
        let mut all = vec![(code, true)];
        let (mut next, mut left) = (0, MAX_CODE);
        let mut is_random = false;
        while let Some(&(code, is_here)) = all.get(next) {
            next += 1;
            for part in code.inside() {
                if is_random || left == 0 {
                    break;
                }
                left -= 1;
                if seen.insert(part) {
                    is_random = says_random(part);
                    all.extend(comes_from(part).into_iter().map(|from| (from, is_here)));
                    // Those further away have less to do with the name.
                    if is_here {
                        all.extend(
                            part.sure_targets()
                                .into_iter()
                                .map(|target| (target, false)),
                        );
                    }
                }
            }
        }
        self.random.borrow_mut().insert(code, is_random);
        is_random
    }

    /// What a variable or constant is set to.
    fn value(&self, code: Code<'a>) -> Option<Code<'a>> {
        let by = match code.created_by() {
            Some(by) => by,
            None => {
                let names = code.full_names().into_iter();
                *names.filter_map(|name| self.globals.get(&name)).next()?
            }
        };
        match by.kind() {
            Kind::Let { value, pattern, .. } => {
                let is_all = matches!(by.at(*pattern).kind(), Kind::Binding { .. });
                value.filter(|_| is_all).map(|value| by.at(value))
            }
            Kind::Global { value, .. } => value.map(|value| by.at(value)),
            _ => None,
        }
    }

    /// If this makes a file, folder or socket, or writes to one that is there already, the
    /// number of the argument with its path.
    fn written_to(&self, code: Code<'a>) -> Option<usize> {
        let is_any = |list: &[&str]| list.iter().any(|name| code.is_named(name));
        match code.kind() {
            Kind::Call { .. } if code.is_from("crate") => None,
            Kind::Call { .. } if is_any(MAKES) => Some(0),
            Kind::Call { .. } if is_any(COPIES) => Some(1),
            // daemonize
            Kind::MethodCall { .. } if code.name() == "pid_file" => Some(0),
            Kind::MethodCall { .. } if ["create", "open"].contains(&code.name()) => {
                self.opens_old_one(code).then_some(0)
            }
            _ => None,
        }
    }

    /// Whether an `open` of `OpenOptions` or a `create` of `DirBuilder` is fine with what is
    /// there already. A file that is opened without `append` and `truncate` is often only
    /// there to lock it.
    fn opens_old_one(&self, code: Code<'a>) -> bool {
        let mut on = start(code);
        let mut set: HashSet<_> = chain(code).filter_map(option).collect();
        if let Some(variable) = variable(on) {
            set.extend(self.options.get(&variable).into_iter().flatten());
            let Some(value) = self.value(on) else {
                return false;
            };
            set.extend(chain(value).filter_map(option));
            on = start(value);
        }
        let is_on = |names: &[&str]| names.iter().any(|name| on.is_named(name));
        let has = |option| set.contains(option);
        match code.name() {
            _ if has("create_new") => false,
            "open" => {
                is_on(&["OpenOptions::new", "File::options"])
                    && has("create")
                    && (has("append") || has("truncate"))
            }
            _ => is_on(&["DirBuilder::new"]) && has("recursive"),
        }
    }

    /// What gives the name in a route, if others can do harm there.
    fn is_a_problem(&self, route: &Route<'a>) -> Option<Code<'a>> {
        let (first, sink) = (route.first(), route.sink());
        let path = *sink.args().get(self.written_to(sink)?)?;
        // For `File::create("/tmp/a")`, the first step is the whole call.
        let from = if first == sink { path } else { first };
        let from = (from.inside()).find(|&code| self.is_guessable_for_real(code))?;
        let shared = self.shared(from)?;
        let is_wrong = match is_folder(sink) {
            // The folder that something is in can be `/tmp` itself.
            true => !(route.steps().iter()).any(|code| code.text().contains(".parent()")),
            false => shared.name == Name::Guessable,
        };
        // Only a folder with the right mode helps. The one of the file itself comes too late.
        let folder = if is_folder(sink) { Some(path) } else { None };
        let can_help = folder.is_some() || self.is_in_folder(route, path, shared);
        let is_private = |code| self.is_private(code, shared.named_by, folder);
        let is_fine = is_elsewhere(sink, shared.folder)
            || is_for_tests(sink)
            || can_help && [shared.folder, from, sink].into_iter().any(is_private);
        (is_wrong && !is_fine).then_some(shared.named_by)
    }

    /// Whether a file is in a folder in `/tmp`, and not directly there.
    fn is_in_folder(&self, route: &Route<'a>, path: Code<'a>, from: Shared<'a>) -> bool {
        if let Some(shared) = self.shared(path) {
            return shared.has_more;
        }
        // In a function that gets the folder, as in `write(folder.join("a"))`.
        let steps = route.steps();
        let between = steps.get(1..steps.len() - 1).unwrap_or_default();
        let mut later = between.iter().chain([&path]);
        from.has_more || later.any(|step| step.inside().any(|code| code.name() == "join"))
    }

    /// Whether the function of `code` makes sure that only its user can open the folder. For
    /// somebody else's folder that is an error, so it does not count if nobody looks at that.
    fn is_private(&self, code: Code<'a>, named_by: Code<'a>, folder: Option<Code<'a>>) -> bool {
        let Some(function) = code.function() else {
            return false;
        };
        let is_it = |code| {
            let shared = self.shared(code);
            shared.is_some_and(|it| it.named_by == named_by && !it.has_more)
                || folder.is_some_and(|folder| same_text(folder) == same_text(code))
        };
        let is_about_it = |call: Code<'a>| call.args().first().is_some_and(|&path| is_it(path));
        let modes = function.inside().filter(|&code| is_only_for_owner(code));
        let modes: Vec<_> = modes.take(MAX_CALLS).collect();
        if modes.is_empty() {
            return false;
        }
        // Your own function can get the mode, as in `make(path, 0o700)`.
        let around = modes.into_iter().flat_map(Code::around);
        let sets = function.inside();
        let sets = sets
            .filter(|call| SETS_MODE.contains(&call.name()))
            .take(MAX_CALLS);
        around
            .chain(sets)
            .any(|call| is_about_it(call) && !is_ignored(call))
    }
}

/// Methods that add something to a path, and give a new one or change it.
const JOINS: &[&str] = &["join", "with_extension", "with_file_name"];
const ADDS: &[&str] = &["push", "push_str", "set_extension", "set_file_name"];

/// Functions and methods that set the mode of a folder. The path comes first.
const SETS_MODE: &[&str] = &["create", "mkdir", "set_permissions"];

/// What a call such as `path.join("a")` adds, from right to left.
fn joined(call: Code) -> Option<[Piece; 2]> {
    let is_inside = ["join", "push"].contains(&call.name());
    let between = if is_inside { "/" } else { "" };
    Some([Piece::Code(*call.args().first()?), Piece::Text(between)])
}

/// The pieces of `format!("/tmp/{}-{name}", id)` or `concat!("/tmp/", "a")`.
fn pieces(code: Code) -> Option<Vec<Piece>> {
    let args = code.args();
    // Nobody writes a path like that.
    if args.len() > MAX_STEPS {
        return None;
    }
    match code.name() {
        "concat" => Some(args.into_iter().map(as_text).collect()),
        "format" => {
            let parts = args.first()?.format_parts().into_iter();
            let pieces = parts.filter_map(|part| match part {
                FormatPart::Text(text) => Some(Piece::Text(text)),
                FormatPart::Value { arg, .. } => arg.map(|arg| as_text(args[arg])),
            });
            Some(pieces.take(MAX_STEPS).collect())
        }
        _ => None,
    }
}

fn as_text(code: Code) -> Piece {
    content(code).map_or(Piece::Code(code), Piece::Text)
}

/// What is between the quotes of a text, if a path can be that long.
fn content(code: Code<'_>) -> Option<&str> {
    code.quoted().filter(|text| text.len() <= MAX_LENGTH)
}

/// What comes after `/tmp`. `/tmp/a; ls` is a command, and no path.
fn after_folder(text: &str) -> Option<&str> {
    let mut all = SHARED.iter();
    let rest = all.find_map(|folder| text.strip_prefix(folder))?;
    let is_path = rest.is_empty() || rest.starts_with('/');
    (is_path && !rest.contains(char::is_whitespace)).then_some(rest)
}

/// The path in `&path`, `path.clone()` or `PathBuf::from(path)`.
fn same(code: Code) -> Option<Code> {
    let inside = code.unwrapped();
    if inside != code {
        return Some(inside);
    }
    match code.kind() {
        Kind::Unary { value, .. } | Kind::Named { value, .. } | Kind::Cast { value, .. } => {
            Some(code.at(*value))
        }
        Kind::MethodCall { receiver, .. } if SAME.contains(&code.name()) => {
            Some(code.at(*receiver))
        }
        Kind::Call { callee, args } if args.len() == 1 => {
            let name = code.at(*callee).text();
            let ty = name.rsplit("::").nth(1).unwrap_or_default();
            let arg = code.at(args[0]);
            match arg.kind() {
                Kind::Closure { body, .. } if LAZY.contains(&ty) => Some(code.at(*body)),
                _ => (SAME.contains(&name) || WRAPS.contains(&ty)).then_some(arg),
            }
        }
        _ => None,
    }
}

/// The text of a path without the `&` in front of it.
fn same_text(code: Code<'_>) -> &str {
    code.text().trim_start_matches('&')
}

/// Whether the name of some code, or its type, has a word such as `uuid`.
fn says_random(code: Code) -> bool {
    let text = match code.kind() {
        Kind::Path { .. } | Kind::NamedType { .. } => code.text(),
        _ => code.name(),
    };
    let ty = || code.type_of().map(|ty| ty.name).unwrap_or_default();
    has_word(text, RANDOM) || has_word(&ty(), RANDOM)
}

/// What a variable is made of, and its type.
fn comes_from(code: Code) -> Vec<Code> {
    let Some(by) = code.created_by() else {
        return Vec::new();
    };
    let parts = match by.kind() {
        Kind::Let { ty, value, .. } => [*ty, *value],
        Kind::Param { ty, .. } => [*ty, None],
        Kind::LetCondition { value, .. } => [Some(*value), None],
        Kind::For { over, .. } => [Some(*over), None],
        _ => [None, None],
    };
    parts
        .into_iter()
        .flatten()
        .map(|part| by.at(part))
        .collect()
}

fn variable(code: Code) -> Option<Variable> {
    Some((code.created_by()?, code.name()))
}

/// `a.b().c()`, then `a.b()`, then `a`.
fn chain(code: Code) -> impl Iterator<Item = Code> {
    std::iter::successors(Some(code), |code| code.receiver())
}

/// The `a` in `a.b().c()`.
fn start(code: Code) -> Code {
    chain(code).last().unwrap_or(code)
}

/// The option that a call such as `create(true)` sets.
fn option(call: Code<'_>) -> Option<&str> {
    let &[arg] = &call.args()[..] else {
        return None;
    };
    match call.name() {
        // With these, the system does not follow a link or stops if there is a file.
        "custom_flags" => {
            let is_new = has_word(arg.text(), &["EXCL", "NOFOLLOW"]);
            is_new.then_some("create_new")
        }
        name => (arg.text() == "true").then_some(name),
    }
}

/// Whether this is code for a system where others cannot write to the folder.
fn is_elsewhere(code: Code, folder: Code) -> bool {
    let systems: &[&str] = match folder.kind() {
        Kind::Literal(_) => &["windows"],
        _ => &["android", "ios", "macos", "windows"],
    };
    let is_for = |text: &str| {
        // `any(target_os = "linux", target_os = "macos")` is also for others.
        !has_word(text, &["linux", "not", "unix"]) && has_word(text, systems)
    };
    let mut around = std::iter::once(code).chain(code.around());
    has_word(code.file(), systems)
        || around.any(|around| {
            let mut attributes = around.attributes().into_iter();
            attributes.any(|a| a.is_named("cfg") && is_for(a.text()))
                || matches!(around.kind(), Kind::If { condition, .. }
                    if around.at(*condition).text().starts_with("cfg!")
                        && is_for(around.at(*condition).text()))
        })
}

/// Whether the name of the file or function says that it is for tests.
fn is_for_tests(code: Code) -> bool {
    let mut around = code.around();
    let is_test = |code: Code| match code.kind() {
        Kind::Function { .. } => has_word(code.name(), TESTS),
        Kind::If { condition, .. } => code.at(*condition).text().contains("cfg!(test)"),
        _ => false,
    };
    has_word(code.file(), TESTS) || code.is_test() || around.any(is_test)
}

/// Whether this is a mode such as `0o700`.
fn is_only_for_owner(code: Code) -> bool {
    match code.kind() {
        Kind::Literal(Literal::Number) => ["0o700", "0o0700"].contains(&code.text()),
        Kind::Path { .. } => code.name() == "S_IRWXU",
        _ => false,
    }
}

/// Whether nobody looks at the error of a call.
fn is_ignored(call: Code) -> bool {
    call.around().any(|code| match code.kind() {
        Kind::MethodCall { .. } => code.name() == "ok",
        Kind::Let { pattern, .. } => code.at(*pattern).text() == "_",
        _ => false,
    })
}

/// Whether it is only used if there is no home folder.
fn is_without_home(code: Code) -> bool {
    let is_home = |code: Code| {
        let text = code.text();
        has_word(text, HOME) || HOME_CALLS.iter().any(|call| text.contains(call))
    };
    let mut last = code;
    code.around().any(|around| {
        let before = std::mem::replace(&mut last, around);
        let is_last = |id| around.at(id) == before;
        match around.kind() {
            Kind::MethodCall { receiver, .. } => {
                let name = around.name();
                let has_other = name.starts_with("or") || name.contains("_or");
                has_other && !is_last(*receiver) && is_home(around.at(*receiver))
            }
            Kind::If {
                condition,
                otherwise,
                ..
            } => {
                let text = around.at(*condition).text();
                let says_none = text.starts_with('!') || has_word(text, &["none", "err"]);
                let is_other = otherwise.is_some_and(is_last);
                (is_other || says_none && !is_last(*condition)) && is_home(around.at(*condition))
            }
            Kind::Match { on, .. } => {
                let has_home = matches!(before.kind(), Kind::Arm { pattern, .. }
                    if has_word(before.at(*pattern).text(), &["ok", "some"]));
                !is_last(*on) && !has_home && is_home(around.at(*on))
            }
            Kind::Let {
                value: Some(value),
                otherwise: Some(other),
                ..
            } => is_last(*other) && is_home(around.at(*value)),
            _ => false,
        }
    })
}

/// Whether a text has one of these words, such as `uuid` in `Uuid::new_v4()`.
fn has_word(text: &str, words: &[&str]) -> bool {
    text.split(|letter: char| !letter.is_alphanumeric())
        .any(|part| words.iter().any(|word| part.eq_ignore_ascii_case(word)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check;

    #[test]
    fn examples_fit() {
        check(FixedTempFile).examples_fit();
    }

    /// The rest of a small program around this code.
    fn finds(code: &str, count: usize) {
        let code = format!("use std::{{env, fs, path::{{Path, PathBuf}}}}; {code}");
        check(FixedTempFile).file("src/lib.rs", &code).finds(count);
    }

    #[test]
    fn a_name_that_others_can_guess() {
        for path in [
            r#""/tmp/app.pid""#,
            r#""/var/tmp/app.pid""#,
            r#""/dev/shm/app.pid""#,
            r#"Path::new("/tmp/app").join("a.pid")"#,
            r#"format!("/tmp/app-{}.pid", std::process::id())"#,
            r#"format!("/tmp/app-{name}.pid")"#,
            r#"env::temp_dir().join("app.pid")"#,
            r#"env::temp_dir().join(format!("app-{}.pid", env!("CARGO_PKG_VERSION")))"#,
            r#"format!("{}/app.pid", env::temp_dir().display())"#,
            r#"format!("{dir}/{}.pid", 1, dir = "/tmp")"#,
            r#"concat!("/tmp/", env!("CARGO_PKG_NAME"), ".pid")"#,
            r#"String::from("/tmp/") + name"#,
            r#"format!("/tmp/{{app}}-{:.*}.pid", 3, name)"#,
            r#"r"/tmp/app.pid""#,
        ] {
            finds(&format!("fn f(name: &str) {{ fs::write({path}, a); }}"), 1);
            let code =
                format!("fn f(name: &str) {{ let path = {path}; fs::write(&path, a)?; Ok(()) }}");
            finds(&code, 1);
        }
    }

    #[test]
    fn it_can_be_somewhere_else() {
        for code in [
            r#"const PID: &str = "/tmp/app.pid"; fn f() { fs::write(PID, a); }"#,
            r#"fn path() -> PathBuf { env::temp_dir().join("app.pid") } fn f() { fs::write(path(), a); }"#,
            r#"fn save(path: &Path) { fs::write(path, a); } fn f() { save(&env::temp_dir().join("app.pid")); }"#,
            r#"struct Lock { path: PathBuf } impl Lock { fn lock(&self) { fs::write(&self.path, a); } }
               fn f() { let lock = Lock { path: env::temp_dir().join("app.pid") }; lock.lock(); }"#,
            r#"fn f() { let mut path = env::temp_dir(); path.push("app.pid"); fs::write(&path, a); }"#,
            r#"fn f() { let folder = env::temp_dir(); let path = folder.join("app.pid"); fs::write(path, a); }"#,
        ] {
            finds(code, 1);
        }
    }

    #[test]
    fn everything_that_makes_a_file() {
        for code in [
            r#"fs::File::create("/tmp/a")"#,
            r#"tokio::fs::File::create("/tmp/a").await"#,
            r#"tokio::fs::write("/tmp/a", b).await"#,
            r#"fs_err::write("/tmp/a", b)"#,
            r#"fs::copy(from, "/tmp/a")"#,
            r#"smol::fs::copy(from, "/tmp/a").await"#,
            r#"async_fs::write("/tmp/a", b).await"#,
            r#"fs::create_dir_all("/tmp/a")"#,
            r#"fs::DirBuilder::new().recursive(true).create("/tmp/a")"#,
            r#"fs::OpenOptions::new().append(true).create(true).open("/tmp/a")"#,
            r#"fs::File::options().write(true).create(true).truncate(true).open("/tmp/a")"#,
            r#"let mut o = fs::OpenOptions::new(); o.write(true).create(true); o.truncate(true); o.open("/tmp/a")"#,
            r#"std::os::unix::net::UnixListener::bind("/tmp/a.sock")"#,
            r#"tokio::net::UnixListener::bind("/tmp/a.sock")"#,
            r#"daemonize::Daemonize::new().pid_file("/tmp/a.pid").start()"#,
            r#"tracing_appender::rolling::daily("/tmp/a", "log")"#,
        ] {
            finds(&format!("async fn f() {{ {code}; }}"), 1);
        }
    }

    #[test]
    fn a_new_file_is_fine() {
        for code in [
            r#"fs::File::create_new("/tmp/a")"#,
            r#"fs::create_dir("/tmp/a")"#,
            r#"fs::OpenOptions::new().write(true).create_new(true).open("/tmp/a")"#,
            r#"let mut o = fs::OpenOptions::new(); o.append(true).create(true).create_new(true); o.open("/tmp/a")"#,
            r#"fs::OpenOptions::new().append(true).create(true).custom_flags(libc::O_NOFOLLOW).open("/tmp/a")"#,
            r#"fs::DirBuilder::new().recursive(true).mode(0o700).create("/tmp/a")"#,
            r#"fs::create_dir_all("/tmp/a")?; fs::set_permissions("/tmp/a", Permissions::from_mode(0o700))?"#,
            // Somebody else may lock it too.
            r#"fs::OpenOptions::new().write(true).create(true).open("/tmp/a.lock")?.lock()"#,
            r#"tempfile::NamedTempFile::new_in("/tmp")"#,
            r#"tempfile::Builder::new().prefix("app").tempdir_in(env::temp_dir())"#,
        ] {
            finds(&format!("fn f() {{ {code}; }}"), 0);
        }
    }

    #[test]
    fn a_folder_of_somebody_else_has_to_be_an_error() {
        for set in [
            "set_permissions(p, m(0o700)).ok()",
            "let _ = set_permissions(p, m(0o700))",
        ] {
            let code = format!("fn f() {{ let p = \"/tmp/a\"; fs::create_dir_all(p)?; {set}; }}");
            finds(&code, 1);
        }
    }

    #[test]
    fn a_random_name_is_fine() {
        for name in [
            "Uuid::new_v4()",
            "rand::random::<u64>()",
            "nanos",
            "fastrand::u64(..)",
            "Ulid::new().to_string()",
            "id",
            "new_id()",
        ] {
            let code = format!(
                "fn new_id() -> String {{ Alphanumeric.sample_string(&mut rand::rng(), 9) }}
                fn f(nanos: u64) {{
                    let id = Uuid::new_v4();
                    let folder = env::temp_dir().join(format!(\"app-{{}}\", {name}));
                    fs::create_dir_all(&folder);
                    fs::write(folder.join(\"a.json\"), a);
                }}"
            );
            finds(&code, 0);
        }
    }

    #[test]
    fn reading_or_removing_is_fine() {
        for code in [
            r#"fs::read_to_string("/tmp/a")"#,
            r#"fs::File::open("/tmp/a")"#,
            r#"fs::remove_file("/tmp/a")"#,
            r#"fs::remove_dir_all("/tmp/a")"#,
            r#"fs::copy("/tmp/a", to)"#,
            r#"fs::OpenOptions::new().read(true).open("/tmp/a")"#,
            r#"fs::OpenOptions::new().read(true).write(true).open("/tmp/a")"#,
            r#"std::os::unix::net::UnixStream::connect("/tmp/a.sock")"#,
            // The folder itself is there already.
            r#"fs::create_dir_all("/tmp")"#,
            r#"fs::create_dir_all(env::temp_dir().join("a").parent().unwrap())"#,
            r#"let a = env::temp_dir().join("a"); if let Some(up) = a.parent() { fs::create_dir_all(up); }"#,
            // It is somewhere else.
            r#"fs::write("/tmpfiles/a", b)"#,
            r#"fs::write("tmp/a", b)"#,
            r#"fs::write(home.join("/tmp"), b)"#,
            // What is written there does not matter.
            r#"fs::write(to, "/tmp/a")"#,
        ] {
            finds(&format!("fn f() {{ {code}; }}"), 0);
        }
    }

    #[test]
    fn other_systems_have_a_folder_for_each_user() {
        let write = |path: &str| format!("fn f() {{ fs::write({path}, a); }}");
        let (text, call) = (write("\"/tmp/a\""), write("env::temp_dir().join(\"a\")"));
        for (system, in_text, in_call) in [
            ("windows", 0, 0),
            ("target_os = \"macos\"", 1, 0),
            ("target_os = \"linux\"", 1, 1),
            ("not(windows)", 1, 1),
        ] {
            finds(&format!("#[cfg({system})] {text}"), in_text);
            finds(&format!("#[cfg({system})] {call}"), in_call);
        }
        finds(
            "fn f() { if cfg!(windows) { fs::write(\"/tmp/a\", b); } }",
            0,
        );
        let code = format!("use std::{{env, fs}}; {call}");
        let check = check(FixedTempFile).file("src/os/windows.rs", &code);
        check.finds(0);
    }

    #[test]
    fn a_path_for_windows_does_not_hide_another_one() {
        let base = |first: &str, second: &str| {
            format!(
                "fn base() -> PathBuf {{ #[cfg(windows)] {{ {first} }} #[cfg(not(windows))] {{ {second} }} }}
                fn f() {{ fs::create_dir_all(base()); }}"
            )
        };
        let (app, other) = ("env::temp_dir().join(\"app\")", "PathBuf::from(\"app\")");
        for (first, second, count) in [(app, app, 1), (other, app, 1), (app, other, 0)] {
            finds(&base(first, second), count);
        }
    }

    #[test]
    fn a_way_out_without_a_home_folder_is_fine() {
        for (path, count) in [
            (
                r#"dirs::home_dir().unwrap_or_else(|| PathBuf::from("/tmp/app"))"#,
                0,
            ),
            (
                r#"env::var("XDG_RUNTIME_DIR").map_or("/tmp/app".into(), PathBuf::from)"#,
                0,
            ),
            (
                r#"if let Ok(home) = env::var("HOME") { home.into() } else { PathBuf::from("/tmp/app") }"#,
                0,
            ),
            (
                r#"match dirs::cache_dir() { Some(dir) => dir, None => PathBuf::from("/tmp/app") }"#,
                0,
            ),
            // Most people never set it.
            (
                r#"env::var("APP_FOLDER").map_or(PathBuf::from("/tmp/app"), PathBuf::from)"#,
                1,
            ),
            (
                r#"config.folder.unwrap_or_else(|| PathBuf::from("/tmp/app"))"#,
                1,
            ),
        ] {
            finds(&format!("fn f() {{ fs::create_dir_all({path}); }}"), count);
        }
    }

    #[test]
    fn tests_are_left_alone() {
        finds("fn new_for_test() { fs::write(\"/tmp/a\", b); }", 0);
        finds("fn f() { fs::write(\"/tmp/app-test\", b); }", 0);
        finds("fn f() { if cfg!(test) { fs::write(\"/tmp/a\", b); } }", 0);
        finds("#[test] fn f() { fs::write(\"/tmp/a\", b); }", 0);
        finds(
            "fn save(path: &str) { fs::write(path, b); } #[test] fn f() { save(\"/tmp/a\"); }",
            0,
        );
        finds("fn f() { fs::write(\"/tmp/latest\", b); }", 1);
        let code = "fn f() { std::fs::write(\"/tmp/a\", b); }";
        check(FixedTempFile)
            .file("e2e-tests/src/lib.rs", code)
            .finds(0);
    }

    #[test]
    fn one_report_for_each_folder() {
        let code = r#"fn f() {
            let folder = env::temp_dir().join("app");
            fs::create_dir_all(&folder);
            fs::write(folder.join("a"), a);
            fs::write(folder.join("b"), b);
        }"#;
        finds(code, 1);
        let code = format!("use std::{{env, fs}}; {code}");
        let found = check(FixedTempFile).file("src/lib.rs", &code).run();
        assert!(found[0].message().contains("this folder"));
    }

    #[test]
    fn your_own_function_can_have_the_same_name() {
        let code = "mod fs { pub fn write(name: &str, text: &str) {} }
            fn f() { fs::write(\"/tmp/a\", b); }";
        check(FixedTempFile).file("src/lib.rs", code).finds(0);
    }

    #[test]
    fn constants_can_have_the_same_name() {
        let code = r#"mod a { #[cfg(unix)] pub const DIR: &str = "/tmp/app";
                                #[cfg(windows)] pub const DIR: &str = "app"; }
            mod b { pub const DIR: &str = "app"; }"#;
        for (folder, count) in [("a::DIR", 1), ("b::DIR", 0)] {
            let call = format!("fs::create_dir_all(format!(\"{{}}/x\", {folder}))");
            finds(&format!("{code} fn f() {{ {call}; }}"), count);
        }
        let lazy = r#"static DIR: LazyLock<PathBuf> = LazyLock::new(|| env::temp_dir().join("app"));
            fn f() { fs::create_dir_all(&*DIR); }"#;
        finds(lazy, 1);
    }

    #[test]
    fn only_words_that_are_about_the_name_make_it_random() {
        for code in [
            "for name in names { let now = Instant::now(); fs::write(format!(\"/tmp/{name}\"), a); }",
            "match k { K::A(name) => { let token = b(); fs::write(format!(\"/tmp/{name}\"), a); } }",
            "let suffix = \".pid\"; fs::write(format!(\"/tmp/app{suffix}\"), a);",
            "fs::write(env::temp_dir().join(name()), a);",
        ] {
            let name = "fn name() -> String { /* takes some time */ whoami() }";
            finds(&format!("{name} fn f() {{ {code} }}"), 1);
        }
        for code in [
            "fn f(id: Uuid) { fs::write(format!(\"/tmp/{id}\"), a); }",
            "struct Job { id: uuid::Uuid } fn f(job: &Job) { fs::write(format!(\"/tmp/{}\", job.id), a); }",
        ] {
            finds(code, 0);
        }
    }

    #[test]
    fn a_random_name_does_not_help_in_a_fixed_folder() {
        for (path, count) in [
            (r#"env::temp_dir().join("app").join(uuid())"#, 1),
            (r#"format!("/tmp/app/{}", uuid())"#, 1),
            (r#"format!("/tmp/{}/{}", user, uuid())"#, 1),
            (r#"env::temp_dir().join(uuid()).join("app")"#, 0),
            (r#"format!("/tmp/{}/app", uuid())"#, 0),
        ] {
            finds(&format!("fn f() {{ fs::create_dir_all({path}); }}"), count);
            // Nobody can make the file itself first.
            finds(&format!("fn f() {{ fs::write({path}, a); }}"), 0);
            let code = format!("let p = {path}; fs::write(format!(\"{{p}}/a\"), a);");
            finds(&format!("fn f() {{ {code} }}"), 0);
        }
        let push = "p.push(\"app\"); p.push(uuid()); fs::create_dir_all(&p);";
        finds(
            &format!("fn f() {{ let mut p = env::temp_dir(); {push} }}"),
            1,
        );
    }

    #[test]
    fn the_mode_has_to_be_the_one_of_the_folder() {
        let folder = "let dir = env::temp_dir().join(\"app\"); fs::create_dir_all(&dir)?;";
        let private = "fs::set_permissions(&dir, m(0o700))?;";
        for (code, count) in [
            // The file can be somebody else's by then.
            (
                "let p = \"/tmp/a.sh\"; fs::write(p, a)?; fs::set_permissions(p, m(0o700))?;"
                    .to_owned(),
                1,
            ),
            (
                "fs::File::options().create(true).append(true).mode(0o700).open(\"/tmp/a\")?;"
                    .to_owned(),
                1,
            ),
            // It is about the script, or about another folder.
            (
                format!(
                    "{folder} let p = dir.join(\"a\"); fs::write(&p, a)?; fs::set_permissions(&p, m(0o700))?;"
                ),
                1,
            ),
            (
                "fs::DirBuilder::new().mode(0o700).create(\"/srv/a\")?; fs::write(\"/tmp/a\", a)?;"
                    .to_owned(),
                1,
            ),
            (
                format!("{folder} {private} fs::write(dir.join(\"a\"), a)?;"),
                0,
            ),
            ("make(Path::new(\"/tmp/a\"), 0o700)?;".to_owned(), 0),
            ("write(Path::new(\"/tmp/a\"), 0o700)?;".to_owned(), 1),
            (
                "let p = \"/tmp/a\"; write(p, 1)?; fs::set_permissions(p, m(0o700))?;".to_owned(),
                1,
            ),
            (
                format!(
                    "{folder} let mut p = p(&dir)?; p.set_mode(0o700); fs::set_permissions(&dir, p)?;"
                ),
                0,
            ),
        ] {
            let make = "fn make(dir: &Path, mode: u32) -> io::Result<()> {
                fs::DirBuilder::new().recursive(true).mode(mode).create(dir) }
                fn write(path: &Path, mode: u32) -> io::Result<()> { fs::write(path, a) }";
            finds(&format!("{make} fn f() {{ {code} }}"), count);
        }
    }

    #[test]
    fn what_is_written_does_not_matter() {
        for code in [
            "fs::write(\"/tmp/a\", \"the speed test is done\")",
            "fs::write(\"/tmp/a\", exe.parent().unwrap().display().to_string())",
            "fs::copy(\"/tmp/test\", \"/tmp/a\")",
        ] {
            finds(&format!("fn f() {{ {code}; }}"), 1);
        }
    }

    #[test]
    fn code_for_more_than_one_system_counts() {
        for system in [
            "any(target_os = \"linux\", target_os = \"macos\")",
            "any(unix, windows)",
        ] {
            let code = "fn f() { fs::write(env::temp_dir().join(\"a\"), a); }";
            finds(&format!("#[cfg({system})] {code}"), 1);
        }
    }

    #[test]
    fn a_home_folder_has_to_be_missing() {
        for code in [
            "if let Some(home) = home_dir() { g(home); fs::write(\"/tmp/a\", a); }",
            "match home_dir() { Some(home) => { fs::write(\"/tmp/a\", a); } None => {} }",
            "if is_homebrew { g(); } else { fs::write(\"/tmp/a\", a); }",
            // Most people never set it.
            "fs::write(args.cache_dir.unwrap_or_else(|| \"/tmp/a\".into()), a);",
        ] {
            finds(&format!("fn f() {{ {code} }}"), 1);
        }
        let code = "if home.is_none() { fs::write(\"/tmp/a\", a); }";
        finds(&format!("fn f() {{ {code} }}"), 0);
    }

    #[test]
    fn two_files_in_one_folder_are_two_issues() {
        let files = "fs::write(tmp.join(\"a\"), a); fs::write(tmp.join(\"b\"), b);";
        finds(
            &format!("fn f() {{ let tmp = env::temp_dir(); {files} }}"),
            2,
        );
        let code = "const TMP: &str = \"/tmp\"; fn f() { fs::write(format!(\"{TMP}/a\"), a); }
            fn g() { fs::write(format!(\"{TMP}/b\"), b); }";
        finds(code, 2);
    }

    /// The time for these grew much faster than the file, up to minutes and hours.
    #[test]
    fn a_strange_file_is_not_slow() {
        let many = |line: &str| line.repeat(5_000);
        finds(
            &format!(
                "fn f() {{ let mut p = env::temp_dir(); {} fs::write(&p, a); }}",
                many("p.push(\"a\"); g(&p); ")
            ),
            1,
        );
        let mut code = "let a0 = b;".to_owned();
        for number in 1..20 {
            let last = format!("a{}, ", number - 1).repeat(8);
            code += &format!("let a{number} = g({last});");
        }
        let write = "fs::write(env::temp_dir().join(a19), a);";
        finds(&format!("fn f() {{ {code} {write} }}"), 1);
    }
}
