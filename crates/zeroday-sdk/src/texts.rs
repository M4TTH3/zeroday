//! Which texts some code can give, as far as that can be read from the code.

use zeroday_ast::{ExitKind, Kind, Literal, keeps_it};

use crate::{Code, FormatPart};

/// What nobody knows in a text.
const UNKNOWN: &str = "{}";

/// How many different texts are read. If there are more, a part of them counts as unknown.
const MAX_TEXTS: usize = 64;

/// How many pieces of code are read for one answer.
const MAX_PIECES: usize = 1_000;

/// One thing to do while we work out a text. Most of them take what the jobs before them gave.
enum Job<'a> {
    Know(String),
    Read(Code<'a>),
    /// Takes any of the last texts. Has how many.
    AnyOf(usize),
    /// Puts the last texts one after the other. Has how many, and what is between them.
    Join(usize, String),
    /// The last text goes to the end of the one before, or replaces it.
    Change {
        is_added: bool,
        /// Whether that always happens.
        is_sure: bool,
    },
}

impl<'a> Code<'a> {
    /// Every text that this code can give, with `{}` for each part that nobody knows. It reads
    /// variables, constants, `format!`, `concat!`, `+`, `push_str` and what your own functions
    /// give, and all branches of an `if` or `match`.
    ///
    /// ```
    /// use zeroday_sdk::{Finding, ProjectCx};
    ///
    /// /// Finds a `DELETE` that is for all customers at once. This also works for
    /// /// `format!("DELETE FROM {TABLE}")`.
    /// fn deletes_too_much(cx: &ProjectCx) -> Vec<Finding> {
    ///     let queries = cx.find(|code| code.is_call_to("sqlx::query"));
    ///     let bad = queries.into_iter().filter(|query| {
    ///         let texts = query.args()[0].possible_texts();
    ///         let mut texts = texts.iter().map(|text| text.to_uppercase());
    ///         texts.any(|sql| sql.starts_with("DELETE") && !sql.contains("TENANT_ID"))
    ///     });
    ///     bad.map(|query| Finding::new(query, "deletes for every customer")).collect()
    /// }
    /// ```
    ///
    /// Code that nobody can read gives just `{}`. What is added in an `if` or a loop is there
    /// once or not at all.
    pub fn possible_texts(self) -> Vec<String> {
        let mut jobs = vec![Job::Read(self)];
        let mut done: Vec<Vec<String>> = Vec::new();
        let mut left = MAX_PIECES;
        while let Some(job) = jobs.pop() {
            match job {
                Job::Read(code) => {
                    let next = match left.checked_sub(1) {
                        Some(rest) => {
                            left = rest;
                            read(code)
                        }
                        None => unknown(),
                    };
                    jobs.extend(next.into_iter().rev());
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
                Job::Change { is_added, is_sure } => {
                    let new = done.pop().unwrap_or_default();
                    let old = done.pop().unwrap_or_default();
                    let mut all = match is_added {
                        true => joined(&[old.clone(), new], ""),
                        false => new,
                    };
                    if !is_sure {
                        all.extend(old);
                    }
                    done.push(any_of(all));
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
    let at = |node| Job::Read(code.at(node));
    match code.kind() {
        Kind::Literal(Literal::Text | Literal::Char) => {
            vec![Job::Know(code.unescaped().unwrap_or_default())]
        }
        Kind::Literal(_) => vec![Job::Know(code.text().to_owned())],
        Kind::Borrow { value, .. }
        | Kind::OrReturn { value }
        | Kind::Unary { value, .. }
        | Kind::Named { value, .. } => vec![at(*value)],
        Kind::Binary { op, left, right } if code.text_of(*op) == "+" => {
            vec![at(*left), at(*right), Job::Join(2, String::new())]
        }
        Kind::Macro { .. } => read_macro(code),
        Kind::Path { .. } => read_name(code),
        Kind::Block { .. } | Kind::If { .. } | Kind::Match { .. } => {
            let last = code.source().tree.last_values(code.place.node);
            let last: Vec<_> = last
                .into_iter()
                .filter(|&node| node != code.place.node)
                .collect();
            match last.len() {
                0 => unknown(),
                count => {
                    let mut jobs: Vec<Job> = last.into_iter().map(at).collect();
                    jobs.push(Job::AnyOf(count));
                    jobs
                }
            }
        }
        Kind::Call { .. } | Kind::MethodCall { .. } => read_call(code),
        _ => unknown(),
    }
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
    let Some(created) = code.created_by() else {
        let defined = code.definitions();
        let values: Option<Vec<Code>> = defined.into_iter().map(constant).collect();
        return values.map_or_else(unknown, read_any);
    };
    let Kind::Let { pattern, .. } = created.kind() else {
        return unknown();
    };
    if !matches!(code.at(*pattern).kind(), Kind::Binding { inner: None, .. }) {
        return unknown();
    }
    let mut jobs = match created.value() {
        Some(value) => vec![Job::Read(value)],
        None => vec![Job::AnyOf(0)],
    };
    for used in created.variable_uses() {
        if used.is_written_before(code) {
            jobs.extend(read_change(used, code));
        }
    }
    jobs
}

/// The value of a constant that nothing changes.
fn constant(defined: Code<'_>) -> Option<Code<'_>> {
    match defined.kind() {
        Kind::Global { mutable: false, .. } => defined.value(),
        _ => None,
    }
}

/// How a use of a variable changes the text in it. `after` is the place where we read it.
fn read_change<'a>(used: Code<'a>, after: Code<'a>) -> Vec<Job<'a>> {
    let Some(mut parent) = used.parent() else {
        return Vec::new();
    };
    let is_borrowed = matches!(parent.kind(), Kind::Borrow { mutable: true, .. });
    if is_borrowed {
        parent = parent.parent().unwrap_or(parent);
    }
    let (is_added, mut jobs) = match *parent.kind() {
        Kind::Assign { target, op, value } if target == used.place.node => {
            (op.is_some(), vec![Job::Read(used.at(value))])
        }
        Kind::MethodCall { receiver, .. } if receiver == used.place.node => {
            match (parent.name(), &parent.args()[..]) {
                ("push_str" | "push" | "write_str", &[text]) => (true, vec![Job::Read(text)]),
                ("clear", _) => (false, vec![Job::Know(String::new())]),
                (
                    "drain" | "insert" | "insert_str" | "pop" | "remove" | "replace_range"
                    | "retain" | "truncate" | "extend",
                    _,
                ) => (false, unknown()),
                _ => return Vec::new(),
            }
        }
        Kind::Macro { .. } => match parent.library_macro() {
            Some(name @ ("write" | "writeln")) => {
                let mut jobs = read_format(&parent.args(), 1);
                if name == "writeln" {
                    jobs.extend([Job::Know("\n".to_owned()), Job::Join(2, String::new())]);
                }
                (true, jobs)
            }
            _ => return Vec::new(),
        },
        // Somebody else can do anything with it.
        _ if is_borrowed => (false, unknown()),
        _ => return Vec::new(),
    };
    let is_sure = after.is_always_after(|code| code == parent);
    jobs.push(Job::Change { is_added, is_sure });
    jobs
}

/// The text that a function gives.
fn read_call(code: Code<'_>) -> Vec<Job<'_>> {
    let Some(targets) = code.possible_targets() else {
        return unknown();
    };
    // One that calls itself has no end.
    if code
        .function()
        .is_some_and(|function| targets.contains(&function))
    {
        return unknown();
    }
    if !targets.is_empty() {
        // The one in a trait has no body, if each type has its own.
        let targets = targets.into_iter().filter(|target| target.body().is_some());
        let ends = targets.map(ends_of);
        let ends: Option<Vec<Vec<Code>>> = ends.collect();
        return ends.map_or_else(unknown, |ends| read_any(ends.concat()));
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
                _ => false,
            }
        };
        return match (args.first(), code.full_names().into_iter().any(is_same)) {
            (Some(&text), true) => vec![Job::Read(text)],
            (None, true) => vec![Job::Know(String::new())],
            _ => unknown(),
        };
    }
    let Some(receiver) = code.receiver() else {
        return unknown();
    };
    match (code.name(), &args[..]) {
        ("unwrap_or", &[other]) => read_any(vec![receiver, other]),
        ("unwrap_or_default" | "unwrap_or_else", _) => unknown(),
        (
            "as_ref" | "as_str" | "borrow" | "clone" | "into" | "into_boxed_str" | "into_owned"
            | "into_string" | "to_owned" | "to_string",
            [],
        ) => vec![Job::Read(receiver)],
        ("concat", []) => read_items(receiver, ""),
        ("join", [between]) => match between.unescaped() {
            Some(between) => read_items(receiver, &between),
            None => unknown(),
        },
        (name, _) if keeps_it(name) => vec![Job::Read(receiver)],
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
        Kind::Macro { .. } if list.library_macro() == Some("vec") => read_all(list.args(), between),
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
fn unescape(text: &str) -> String {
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
