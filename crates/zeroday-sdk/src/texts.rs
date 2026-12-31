//! Which texts some code can give, as far as that can be read from the code.

mod variable;

use zeroday_ast::{ExitKind, Gives, Kind, Literal, gives};

use crate::{Code, FormatPart};

/// Stands for a part that nobody knows in a text from [`Code::possible_texts`] or in an address
/// from [`Endpoint::path`](crate::Endpoint::path). It is `{?}`, which hardly any real text has.
///
/// ```
/// use zeroday_sdk::{Code, UNKNOWN};
///
/// /// Whether something else becomes part of a query.
/// fn is_put_together(sql: Code) -> bool {
///     sql.possible_texts().iter().any(|text| text.contains(UNKNOWN))
/// }
/// ```
pub const UNKNOWN: &str = zeroday_flow::UNKNOWN;

/// How many different texts are read. If there are more, a part of them counts as unknown.
const MAX_TEXTS: usize = 64;

/// How many pieces of code are read for one answer.
const MAX_PIECES: usize = 1_000;

/// One thing to do while we work out a text. Most of them take what the jobs before them gave.
#[derive(Clone)]
enum Job<'a> {
    Know(String),
    Read(Code<'a>),
    /// Reads one part of a tuple.
    Part(Code<'a>, usize),
    /// Takes any of the last texts. Has how many.
    AnyOf(usize),
    /// Puts the last texts one after the other. Has how many, and what is between them.
    Join(usize, String),
}

impl<'a> Code<'a> {
    /// Every text that this code can give, with [`UNKNOWN`] for each part that nobody knows. It
    /// reads variables, constants, `format!`, `concat!`, `+`, `push_str` and what your own
    /// functions give, and all branches of an `if` or `match`.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx};
    ///
    /// /// Finds a `DELETE` that is for all customers at once. This also works for
    /// /// `format!("DELETE FROM {TABLE}")`.
    /// fn deletes_too_much<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let mut queries = cx.calls("sqlx::query");
    ///     queries.retain(|query| {
    ///         // A function that is only passed on, as in `map(sqlx::query)`, has no input here.
    ///         let texts = query.arg(0).map_or(Vec::new(), Code::possible_texts);
    ///         let mut texts = texts.iter().map(|text| text.to_uppercase());
    ///         texts.any(|sql| sql.starts_with("DELETE") && !sql.contains("TENANT_ID"))
    ///     });
    ///     queries
    /// }
    /// ```
    ///
    /// Code that nobody can read gives just [`UNKNOWN`]. What a loop adds is there once or not at
    /// all.
    pub fn possible_texts(self) -> Vec<String> {
        let mut jobs = vec![Job::Read(self)];
        let mut done: Vec<Vec<String>> = Vec::new();
        let mut left = MAX_PIECES;
        while let Some(job) = jobs.pop() {
            match job {
                Job::Read(_) | Job::Part(..) if left == 0 => jobs.extend(unknown()),
                Job::Read(code) => {
                    left -= 1;
                    jobs.extend(read(code).into_iter().rev());
                }
                Job::Part(code, number) => {
                    left -= 1;
                    jobs.extend(read_part(code, number).into_iter().rev());
                }
                Job::Know(text) => done.push(vec![text]),
                Job::AnyOf(count) => {
                    let all = done.split_off(done.len() - count);
                    done.push(any_of(all.concat()));
                }
                Job::Join(count, between) => {
                    let parts = done.split_off(done.len() - count);
                    done.push(joined(&parts, &between));
                }
            }
        }
        done.pop().unwrap_or_default()
    }

    /// The same as [`Code::quoted`], but with a real new line for each `\n`.
    fn unescaped(self) -> Option<String> {
        let text = self.quoted()?;
        Some(match self.is_raw() {
            true => text.to_owned(),
            false => unescape(text),
        })
    }

    /// Whether this is something like `r"C:\new"`.
    fn is_raw(self) -> bool {
        let before = self.text().split(['"', '\'']).next();
        before.is_some_and(|before| before.contains('r'))
    }
}

fn any_of(mut all: Vec<String>) -> Vec<String> {
    all.sort();
    all.dedup();
    match all.len() > MAX_TEXTS {
        true => vec![UNKNOWN.to_owned()],
        false => all,
    }
}

/// Every way to put one text of each part after the other.
fn joined(parts: &[Vec<String>], between: &str) -> Vec<String> {
    let mut all = vec![String::new()];
    for (number, part) in parts.iter().enumerate() {
        let is_too_much = all.len() * part.len() > MAX_TEXTS;
        let unknown = [UNKNOWN.to_owned()];
        let part = if is_too_much { &unknown } else { &part[..] };
        let between = if number == 0 { "" } else { between };
        let longer = all
            .iter()
            .flat_map(|start| part.iter().map(move |end| format!("{start}{between}{end}")));
        all = longer.collect();
    }
    any_of(all)
}

fn unknown<'a>() -> Vec<Job<'a>> {
    vec![Job::Know(UNKNOWN.to_owned())]
}

/// What to do for the text of some code. The last job gives it.
fn read(code: Code<'_>) -> Vec<Job<'_>> {
    if let Some(values) = values_of(code) {
        return read_any(values);
    }
    let at = |node| Job::Read(code.at(node));
    match code.kind() {
        // `b'a'` is a number.
        Kind::Literal(Literal::Text | Literal::Char) if !code.text().starts_with('b') => {
            vec![Job::Know(code.unescaped().unwrap_or_default())]
        }
        Kind::Literal(Literal::Bool) => vec![Job::Know(code.text().to_owned())],
        Kind::Borrow { value, .. }
        | Kind::OrReturn { value }
        | Kind::Await { value }
        | Kind::Named { value, .. } => vec![at(*value)],
        Kind::Unary { op, value } if code.text_of(*op) == "*" => vec![at(*value)],
        Kind::Binary { op, left, right }
            if code.text_of(*op) == "+" && is_text(code.at(*left), code.at(*right)) =>
        {
            vec![at(*left), at(*right), Job::Join(2, String::new())]
        }
        Kind::Literal(_) | Kind::Binary { .. } | Kind::Cast { .. } => match code.number() {
            Some(number) => vec![Job::Know(number.to_string())],
            None => unknown(),
        },
        Kind::Macro { .. } => read_macro(code),
        Kind::Path { .. } => read_name(code),
        Kind::Call { .. } | Kind::MethodCall { .. } => read_call(code),
        _ => unknown(),
    }
}

/// Everything that a block, an `if`, a `match` or a call of an own function can give. `None` for
/// other code, and if a function calls itself, since that has no end.
fn values_of(code: Code<'_>) -> Option<Vec<Code<'_>>> {
    match code.kind() {
        Kind::Block { .. } | Kind::If { .. } | Kind::Match { .. } => {
            let last = code.source().tree.last_values(code.place.node);
            let last = last.into_iter().filter(|&node| node != code.place.node);
            Some(last.map(|node| code.at(node)).collect())
        }
        Kind::Call { .. } | Kind::MethodCall { .. } => {
            let bodies = code.possible_bodies()?;
            let is_endless = code.function().is_some_and(|own| bodies.contains(&own));
            if bodies.is_empty() || is_endless {
                return None;
            }
            let ends: Option<Vec<Vec<Code>>> = bodies.into_iter().map(ends_of).collect();
            ends.map(|ends| ends.concat())
        }
        _ => None,
    }
}

/// What to do for one part of a tuple.
fn read_part(code: Code<'_>, number: usize) -> Vec<Job<'_>> {
    if let Some(values) = values_of(code) {
        return part_of_any(values, number);
    }
    let value = match *code.kind() {
        Kind::List { ref items } if code.text().starts_with('(') => {
            let part = items.get(number).map(|&item| Job::Read(code.at(item)));
            return part.map_or_else(unknown, |part| vec![part]);
        }
        Kind::OrReturn { value } | Kind::Await { value } => Some(code.at(value)),
        Kind::Call { .. } if code.is_for_good() == Some(true) => code.arg(0),
        // It can be another one in each build.
        Kind::Path { .. } => {
            let all = code.each_created_by().into_iter().map(variable::only_value);
            return match all.collect::<Option<Vec<_>>>() {
                Some(all) if !all.is_empty() => part_of_any(all, number),
                _ => unknown(),
            };
        }
        _ => None,
    };
    value.map_or_else(unknown, |value| vec![Job::Part(value, number)])
}

fn part_of_any(values: Vec<Code<'_>>, number: usize) -> Vec<Job<'_>> {
    let count = values.len();
    let parts = values.into_iter().map(|value| Job::Part(value, number));
    parts.chain([Job::AnyOf(count)]).collect()
}

/// Whether `left + right` is a text, and not a number.
fn is_text(left: Code, right: Code) -> bool {
    let is_literal = |code: Code| matches!(code.kind(), Kind::Literal(Literal::Text));
    is_literal(right) || left.type_of().is_some_and(|ty| ty.name == "String")
}

/// Any of some code. Without any, nobody knows.
fn read_any<'a>(all: Vec<Code<'a>>) -> Vec<Job<'a>> {
    let count = all.len();
    if count == 0 {
        return unknown();
    }
    let all = all.into_iter().map(Job::Read);
    all.chain([Job::AnyOf(count)]).collect()
}

/// All of some code, one after the other.
fn read_all<'a>(all: Vec<Code<'a>>, between: &str) -> Vec<Job<'a>> {
    let count = all.len();
    let all = all.into_iter().map(Job::Read);
    let join = Job::Join(count, between.to_owned());
    all.chain([join]).collect()
}

fn read_macro(code: Code<'_>) -> Vec<Job<'_>> {
    let args = code.args();
    match code.library_macro() {
        Some("format" | "format_args") => read_format(&args, 0),
        Some("concat") => read_all(args, ""),
        _ => unknown(),
    }
}

/// The text with the `{}` in it has this `number` in `args`.
fn read_format<'a>(args: &[Code<'a>], number: usize) -> Vec<Job<'a>> {
    let Some(text) = args.get(number) else {
        return unknown();
    };
    let is_raw = text.is_raw();
    let parts = text.format_parts();
    let count = parts.len();
    let parts = parts.into_iter().map(|part| match part {
        FormatPart::Text(text) if is_raw => Job::Know(text.to_owned()),
        FormatPart::Text(text) => Job::Know(unescape(text)),
        FormatPart::Value {
            arg: Some(arg),
            style: "",
        } => Job::Read(args[arg]),
        FormatPart::Value { .. } => Job::Know(UNKNOWN.to_owned()),
    });
    parts.chain([Job::Join(count, String::new())]).collect()
}

/// The value of a variable at this place, or of a constant.
fn read_name(code: Code<'_>) -> Vec<Job<'_>> {
    if let Some(created) = code.created_by() {
        return variable::read(code, created);
    }
    let project = code.project();
    let Some(constants) = project.calls().constants(project, code.place) else {
        return unknown();
    };
    let constants = constants.into_iter().map(|place| Code { place, ..code });
    let values: Option<Vec<Code>> = constants.map(constant).collect();
    values.map_or_else(unknown, read_any)
}

/// The value of a constant that nothing changes.
pub(crate) fn constant(defined: Code<'_>) -> Option<Code<'_>> {
    match defined.kind() {
        Kind::Global { mutable: false, .. } => defined.value(),
        _ => None,
    }
}

/// Whether this makes a new text with nothing in it, as `String::with_capacity(64)` does.
fn is_new(call: Code) -> bool {
    let Kind::Call { args, .. } = call.kind() else {
        return false;
    };
    call.full_names().iter().any(|name| {
        let mut names = name.rsplit("::");
        match (names.next(), names.next(), args.len()) {
            (Some("new" | "default"), Some("String"), 0) => true,
            (Some("with_capacity"), Some("String"), 1) => true,
            (Some("default"), Some("Default"), 0) => is_for_a_string(call),
            _ => false,
        }
    })
}

/// Whether this is the value in `let a: String = Default::default();`.
fn is_for_a_string(value: Code) -> bool {
    let by = value.parent().map(|by| (by, by.kind()));
    let ty = match by {
        Some((by, Kind::Let { pattern, .. })) => by.at(*pattern).type_of(),
        _ => value.type_of(),
    };
    ty.is_some_and(|ty| ty.name == "String")
}

/// The text that a function gives.
fn read_call(code: Code<'_>) -> Vec<Job<'_>> {
    // This is first, since your own types can have a `Default` too.
    if is_new(code) {
        return vec![Job::Know(String::new())];
    }
    // The ones that somebody can read are in `values_of`.
    if code
        .possible_bodies()
        .is_none_or(|bodies| !bodies.is_empty())
    {
        return unknown();
    }
    let args = code.args();
    if let Kind::Call { .. } = code.kind() {
        let is_same = |name: String| {
            let mut names = name.rsplit("::");
            match (names.next(), names.next()) {
                (Some("Ok" | "Some" | "Borrowed" | "Owned"), _) => true,
                (Some("from" | "new"), Some(ty)) => {
                    matches!(ty, "String" | "Cow" | "Box" | "Arc" | "Rc")
                }
                // `Arc::clone(&a)` and `str::to_owned(a)`, but not `git::clone(url)`.
                (Some(method), Some(ty)) if gives(method) == Some(Gives::Same) => {
                    ty == "str" || ty.starts_with(char::is_uppercase)
                }
                _ => false,
            }
        };
        return match args.first() {
            Some(&text) if code.full_names().into_iter().any(is_same) => vec![Job::Read(text)],
            _ => unknown(),
        };
    }
    let Some(receiver) = code.receiver() else {
        return unknown();
    };
    match (code.name(), &args[..]) {
        ("unwrap_or", &[other]) => read_any(vec![receiver, other]),
        ("unwrap_or_default" | "unwrap_or_else", _) => unknown(),
        ("concat", []) => read_items(receiver, ""),
        ("join", [between]) => match between.unescaped() {
            Some(between) => read_items(receiver, &between),
            None => unknown(),
        },
        (name, _) if gives(name).is_some() => vec![Job::Read(receiver)],
        _ => unknown(),
    }
}

/// The items of a list that is written right there.
fn read_items<'a>(list: Code<'a>, between: &str) -> Vec<Job<'a>> {
    match list.kind() {
        Kind::List { items } => {
            let items = items.iter().map(|&item| list.at(item));
            read_all(items.collect(), between)
        }
        Kind::Macro { .. } if list.library_macro() == Some("vec") => {
            let items = list.args();
            // `vec!["a"; 3]` has the `"a"` three times.
            match items[..] {
                [item] if matches!(item.kind(), Kind::Repeat { .. }) => unknown(),
                _ => read_all(items, between),
            }
        }
        _ => unknown(),
    }
}

/// What a function gives, for each way out of it. `None` if one of them has no value.
fn ends_of<'a>(function: Code<'a>) -> Option<Vec<Code<'a>>> {
    let ends = function.exits_without(|_| false).into_iter();
    let ends = ends.filter(|end| matches!(end.kind, ExitKind::End | ExitKind::Return));
    let value = |end: Code<'a>| match end.kind() {
        Kind::Return { value } => value.map(|value| end.at(value)),
        _ => Some(end),
    };
    ends.map(|end| value(end.code)).collect()
}

/// Reads `\n`, `\u{e9}` and so on.
pub(crate) fn unescape(text: &str) -> String {
    let mut all = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('\\') {
        all.push_str(before);
        let mut letters = after.chars();
        let number = |digits: &str| {
            u32::from_str_radix(digits, 16)
                .ok()
                .and_then(char::from_u32)
        };
        let letter = letters.next();
        rest = letters.as_str();
        match letter {
            Some('n') => all.push('\n'),
            Some('r') => all.push('\r'),
            Some('t') => all.push('\t'),
            Some('0') => all.push('\0'),
            Some('x') if rest.is_char_boundary(2) => {
                let (digits, after) = rest.split_at(2);
                all.extend(number(digits));
                rest = after;
            }
            Some('u') => {
                let (digits, after) = rest.split_once('}').unwrap_or((rest, ""));
                all.extend(number(&digits.trim_start_matches('{').replace('_', "")));
                rest = after;
            }
            // The text goes on in the next line.
            Some('\n') => rest = rest.trim_start(),
            Some(letter) => all.push(letter),
            None => {}
        }
    }
    all + rest
}
