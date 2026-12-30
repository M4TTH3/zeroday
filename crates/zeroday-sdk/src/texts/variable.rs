//! Which texts a variable can have at one place.

use std::collections::HashMap;

use zeroday_ast::{Kind, NodeId, Order};

use super::{Job, MAX_PIECES, MAX_TEXTS, is_text, read_format, unknown};
use crate::Code;

/// What some code does with the text of a variable.
enum Change<'a> {
    /// It is this from now on. `None` for a `let a;`, which gives it nothing yet.
    New(Option<Vec<Job<'a>>>),
    /// This is at its end from now on.
    Longer(Vec<Job<'a>>),
}

/// Every text that a variable can have here. `created` is where it comes from.
pub(super) fn read<'a>(used: Code<'a>, created: Code<'a>) -> Vec<Job<'a>> {
    read_known(used, created).unwrap_or_else(unknown)
}

fn read_known<'a>(used: Code<'a>, created: Code<'a>) -> Option<Vec<Job<'a>>> {
    let tree = &created.source().tree;
    let root = Order::root_of(tree, created.place.node)?;
    let mut changes = HashMap::new();
    let mut can_change = false;
    let mut is_lent = false;
    for start in all_created(used, created)? {
        can_change |= is_changeable(start)?;
        is_lent |= start.value().is_some_and(is_mutable_borrow);
        let value = start.value().map(|value| vec![Job::Read(value)]);
        changes.insert(start.place.node, Change::New(value));
    }
    let starts: Vec<Code> = changes.keys().map(|&node| created.at(node)).collect();
    for other in starts.into_iter().flat_map(Code::variable_uses) {
        let Some((by, change)) = change_by(other, can_change, is_lent) else {
            continue;
        };
        // Nobody knows when a closure runs, or whether a macro runs the code in it.
        let mut around = by.around().take_while(|code| code.place.node != root);
        if Order::root_of(tree, by.place.node) != Some(root)
            || around.any(|code| matches!(code.kind(), Kind::Macro { .. }))
        {
            return None;
        }
        changes.insert(by.place.node, change);
    }
    // What a closure uses, it mostly gets where somebody makes it.
    let mut at = used.place.node;
    while let around = Order::root_of(tree, at)?
        && around != root
    {
        at = around;
    }
    let ways = ways_to(at, created, root, &changes)?;
    let count = ways.len();
    let mut jobs: Vec<Job> = ways.into_iter().flatten().collect();
    jobs.push(Job::AnyOf(count));
    (count > 0).then_some(jobs)
}

/// What to do for the text on each way to some code. In a loop, a way has each change only once.
/// `None` if there are too many ways.
fn ways_to<'a>(
    at: NodeId,
    created: Code<'a>,
    root: NodeId,
    changes: &HashMap<NodeId, Change<'a>>,
) -> Option<Vec<Vec<Job<'a>>>> {
    let tree = &created.source().tree;
    let order = created.order_of(root);
    let last = order.last_changes(&changes.keys().copied().collect())?;
    let mut done = Vec::new();
    // The changes on each way, from the last one back to the first one.
    let mut open: Vec<Vec<NodeId>> = vec![Vec::new()];
    let mut steps = 0;
    while let Some(way) = open.pop() {
        steps += 1;
        if steps > MAX_PIECES || done.len() > MAX_TEXTS {
            return None;
        }
        let first = way.last().copied();
        // `a = format!("{a}b")` in a loop, where it is about the `a` of the round before.
        if tree.around(at).any(|around| Some(around) == first) {
            done.push(unknown());
            continue;
        }
        match first.and_then(|first| changes.get(&first)) {
            Some(Change::New(None)) => {}
            Some(Change::New(Some(start))) => {
                let mut jobs = start.clone();
                for change in way.iter().rev().filter_map(|change| changes.get(change)) {
                    if let Change::Longer(more) = change {
                        jobs.extend(more.iter().cloned());
                        jobs.push(Job::Join(2, String::new()));
                    }
                }
                done.push(jobs);
            }
            Some(Change::Longer(_)) | None => {
                let before = last.before(tree, first.unwrap_or(at))?;
                let new = before.iter().filter(|change| !way.contains(change));
                open.extend(new.map(|&change| [&way[..], &[change]].concat()));
            }
        }
    }
    Some(done)
}

/// Every `let` that the variable can be from. After `#[cfg(unix)] let a = 1;` and
/// `#[cfg(windows)] let a = 2;`, both can be it. `None` if it can be from something else.
fn all_created<'a>(used: Code<'a>, created: Code<'a>) -> Option<Vec<Code<'a>>> {
    let names = &used.source().names;
    let first = names.variable(used.place.node)?;
    let all = std::iter::successors(Some(first), |&one| names.otherwise(one));
    let mut found = vec![created];
    for other in all.skip(1) {
        let pattern = used.at(names.created_at(other));
        found.push(pattern.parent()?);
    }
    let is_simple = |code: &Code| match *code.kind() {
        Kind::Let { pattern, .. } => {
            matches!(code.at(pattern).kind(), Kind::Binding { inner: None, .. })
        }
        _ => false,
    };
    found.iter().all(is_simple).then_some(found)
}

/// Whether a method can change the text in this variable. `None` if this is no `let`.
fn is_changeable(created: Code) -> Option<bool> {
    let Kind::Let { pattern, value, .. } = *created.kind() else {
        return None;
    };
    let is_mutable = matches!(
        created.at(pattern).kind(),
        Kind::Binding { mutable: true, .. }
    );
    // It can also be a `&mut String`, unless the value says what it is.
    let is_lent = value.is_some_and(|value| match created.at(value).kind() {
        Kind::Literal(_) | Kind::Borrow { mutable: false, .. } | Kind::Macro { .. } => false,
        Kind::Path { .. } => created.at(value).created_by().is_some(),
        _ => true,
    });
    Some(is_mutable || is_lent)
}

/// Whether this is `&mut a`, or an input that is a `&mut String`.
fn is_mutable_borrow(value: Code) -> bool {
    match value.kind() {
        Kind::Borrow { mutable, .. } => *mutable,
        Kind::Path { .. } => value.created_by().is_some_and(is_mutable_input),
        _ => false,
    }
}

/// Whether an input is something like `a: &mut String` or `&mut self`.
fn is_mutable_input(input: Code) -> bool {
    let text = input.text();
    let ty = text.split_once(':').map_or(text, |(_, ty)| ty);
    matches!(input.kind(), Kind::Param { .. }) && ty.contains('&') && ty.contains("mut ")
}

/// What a use of a variable does with its text, and the code that does it. `None` if it only
/// reads it. `is_lent` is for a variable that is a `&mut String`.
fn change_by(used: Code<'_>, can_change: bool, is_lent: bool) -> Option<(Code<'_>, Change<'_>)> {
    let nobody_knows = || Change::New(Some(unknown()));
    let mut used = used;
    let mut by = used.parent()?;
    // `*a = b` with `let a = &mut c;`
    if let Kind::Unary { op, .. } = by.kind()
        && used.text_of(*op) == "*"
    {
        (used, by) = (by, by.parent()?);
    }
    let change = match *by.kind() {
        Kind::Assign { target, op, value } if target == used.place.node => {
            let value = used.at(value);
            match op.map(|op| used.text_of(op)) {
                None => Change::New(Some(vec![Job::Read(value)])),
                Some("+=") if is_text(used, value) => Change::Longer(vec![Job::Read(value)]),
                Some(_) => nobody_knows(),
            }
        }
        Kind::MethodCall { receiver, .. } if receiver == used.place.node => {
            match (by.name(), &by.args()[..]) {
                ("push_str" | "push" | "write_str" | "write_char" | "write_fmt", &[text]) => {
                    Change::Longer(vec![Job::Read(text)])
                }
                ("clear", []) => Change::New(Some(vec![Job::Know(String::new())])),
                _ if can_change && !only_reads(by) => nobody_knows(),
                _ => return None,
            }
        }
        // `write!(a, "{b}")` only changes `a`.
        Kind::Macro { .. } => match by.library_macro() {
            Some(name @ ("write" | "writeln")) if by.args().first() == Some(&used) => {
                write_macro(by, name)
            }
            Some(_) => return None,
            None if can_change => nobody_knows(),
            None => return None,
        },
        // `add_filter(a)`
        Kind::Call { .. } | Kind::MethodCall { .. } if is_lent => nobody_knows(),
        // `(a, b) = c`
        Kind::List { .. } if is_assigned(by) => nobody_knows(),
        // Somebody else can do anything with it.
        Kind::Borrow { mutable: true, .. } => {
            match by.parent().map(|around| (around, around.kind())) {
                Some((around, Kind::Macro { .. }))
                    if around.args().first() == Some(&by)
                        && let Some(name @ ("write" | "writeln")) = around.library_macro() =>
                {
                    return Some((around, write_macro(around, name)));
                }
                _ => nobody_knows(),
            }
        }
        _ => return None,
    };
    Some((by, change))
}

/// Whether this is on the left side of a `=`.
fn is_assigned(list: Code) -> bool {
    let mut inside = list;
    for around in list.around() {
        match *around.kind() {
            Kind::List { .. } => inside = around,
            Kind::Assign { target, .. } => return target == inside.place.node,
            _ => return false,
        }
    }
    false
}

/// What `write!(a, "b")` adds to `a`.
fn write_macro<'a>(by: Code<'a>, name: &str) -> Change<'a> {
    let mut jobs = read_format(&by.args(), 1);
    if name == "writeln" {
        jobs.extend([Job::Know("\n".to_owned()), Job::Join(2, String::new())]);
    }
    Change::Longer(jobs)
}

/// Whether a method leaves the text as it is.
fn only_reads(call: Code) -> bool {
    let own = call.possible_bodies();
    if let Some(own) = own.filter(|own| !own.is_empty()) {
        let mut inputs = own.iter().map(|function| function.params());
        return inputs.all(|inputs| !inputs.first().is_some_and(|&input| is_mutable_input(input)));
    }
    let name = call.name();
    let starts = [
        "as_", "char", "escape_", "into", "is_", "rfind", "rsplit", "split_", "strip_", "to_",
        "trim",
    ];
    let is_read = starts.iter().any(|start| name.starts_with(start)) || READS.contains(&name);
    is_read && !name.contains("mut") && name != "split_off"
}

/// Methods of `String` and `str` that change nothing. Those that start like [`only_reads`] says
/// are left out.
const READS: &[&str] = &[
    "borrow",
    "bytes",
    "capacity",
    "clone",
    "cmp",
    "contains",
    "ends_with",
    "eq",
    "eq_ignore_ascii_case",
    "find",
    "fmt",
    "get",
    "hash",
    "len",
    "lines",
    "matches",
    "ne",
    "parse",
    "partial_cmp",
    "repeat",
    "replace",
    "replacen",
    "reserve",
    "rmatches",
    "shrink_to_fit",
    "split",
    "splitn",
    "starts_with",
];
