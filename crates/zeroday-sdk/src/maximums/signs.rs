//! Follows a number that can be `-1` to something like `count as usize`, where it is huge.

use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, HashSet};

use zeroday_ast::{Gives, Kind, gives};

use super::names::start;
use super::values::is_positive;
use crate::{Code, ProjectCx};

/// So that strange code does not take forever. A number that gets to more places is not safe.
const MAX_PLACES: usize = 1000;

/// The same for the places where a field is read.
const MAX_READS: usize = 100;

/// Methods that can give one of their inputs, with the same sign.
const GIVES_INPUT: &[&str] = &["clamp", "max", "min", "or"];

/// Methods where a number below zero does no harm. They compare it, show it, count its bits, or
/// fail for it.
const HARMLESS: &[&str] = &[
    "cmp",
    "count_ones",
    "count_zeros",
    "eq",
    "err",
    "fmt",
    "ge",
    "gt",
    "hash",
    "ilog",
    "ilog10",
    "ilog2",
    "isqrt",
    "le",
    "leading_zeros",
    "lt",
    "ne",
    "partial_cmp",
    "rem_euclid",
    "serialize",
    "to_be_bytes",
    "to_f32",
    "to_f64",
    "to_le_bytes",
    "to_ne_bytes",
    "to_string",
    "to_u128",
    "to_u16",
    "to_u32",
    "to_u64",
    "to_u8",
    "to_usize",
    "trailing_zeros",
    "try_into",
];

/// Methods that give the number to a closure, and what that gives comes out of the method.
const WITH_CLOSURE: &[&str] = &[
    "and_then",
    "is_none_or",
    "is_some_and",
    "map",
    "map_or",
    "map_or_else",
];

/// Where the project reads each field.
pub(super) struct Reads<'a> {
    cx: ProjectCx<'a>,
    fields: OnceCell<Fields<'a>>,
    /// What [`Reads::can_become_huge`] said before, since many checks can be about one number.
    known: RefCell<HashMap<(Code<'a>, bool), bool>>,
}

#[derive(Default)]
struct Fields<'a> {
    by_full_name: HashMap<String, Vec<Code<'a>>>,
    by_function: HashMap<(Option<Code<'a>>, &'a str), Vec<Code<'a>>>,
}

impl<'a> Reads<'a> {
    pub fn new(cx: ProjectCx<'a>) -> Self {
        Reads {
            cx,
            fields: OnceCell::new(),
            known: RefCell::default(),
        }
    }

    /// Where the project reads this field, such as `limit` in `Page { limit: 1 }`. Only the first
    /// ones, if there are many.
    fn of(&self, field: Code<'a>) -> Vec<Code<'a>> {
        let fields = self.fields.get_or_init(|| {
            let mut fields = Fields::default();
            for read in self.cx.find(is_read) {
                for name in read.full_names() {
                    fields.by_full_name.entry(name).or_default().push(read);
                }
                let own = (read.function(), read.name());
                fields.by_function.entry(own).or_default().push(read);
            }
            fields
        });
        let names = field.full_names();
        let same = names
            .iter()
            .filter_map(|name| fields.by_full_name.get(name));
        // Nobody knows the struct, but in the same function it is likely the same one.
        let own = fields.by_function.get(&(field.function(), field.name()));
        let own = own.into_iter().flatten().take(MAX_READS);
        let own = own.filter(|read| names.is_empty() || read.full_names().is_empty());
        let same = same.flatten().chain(own).take(MAX_READS);
        let same = same.flat_map(|&read| match *read.kind() {
            Kind::Named { value, .. } => read.at(value).variable_uses(),
            _ => vec![read],
        });
        same.collect()
    }

    /// Whether a number gets to something like `count as usize` while it is less than zero. If it
    /// is not yet, it can be after something like `count - 1`. It is followed through variables,
    /// fields and functions of the project, but not through libraries.
    pub fn can_become_huge(&self, number: Code<'a>, is_negative: bool) -> bool {
        let key = (number, is_negative);
        if let Some(&known) = self.known.borrow().get(&key) {
            return known;
        }
        let found = self.gets_to_cast(number, is_negative);
        self.known.borrow_mut().insert(key, found);
        found
    }

    fn gets_to_cast(&self, number: Code<'a>, is_negative: bool) -> bool {
        let mut seen = HashSet::new();
        let mut todo = vec![(number, is_negative)];
        while let Some((code, is_negative)) = todo.pop() {
            if !seen.insert((code, is_negative)) {
                continue;
            }
            let is_negative = is_negative || is_subtracted(code);
            match next(self, code) {
                Next::Goes(places) if seen.len() < MAX_PLACES => {
                    todo.extend(places.into_iter().map(|place| (place, is_negative)));
                }
                Next::Goes(_) => return true,
                Next::LosesSign if is_negative => return true,
                Next::LosesSign | Next::Ends => {}
            }
        }
        false
    }
}

/// Whether some code reads a field, also as in `let Page { limit, .. } = page;`.
fn is_read(code: Code) -> bool {
    match code.kind() {
        Kind::Field { .. } => true,
        Kind::Named { .. } => code
            .parent()
            .is_some_and(|parent| matches!(parent.kind(), Kind::Pattern { .. })),
        _ => false,
    }
}

/// Whether a number is in something like `count - 1`, `limit -= count` or `-count`.
fn is_subtracted(code: Code) -> bool {
    let Some(parent) = code.parent() else {
        return false;
    };
    match *parent.kind() {
        Kind::Assign { op: Some(op), .. } => parent.text_of(op) == "-=",
        Kind::Binary { op, .. } | Kind::Unary { op, .. } => parent.text_of(op) == "-",
        Kind::MethodCall { .. } => {
            let last = parent.name().rsplit('_').next();
            matches!(last, Some("neg" | "sub"))
        }
        _ => false,
    }
}

/// What happens to a number next.
enum Next<'a> {
    Goes(Vec<Code<'a>>),
    LosesSign,
    /// It is only compared or shown, it is an input of a library, or it is not below zero.
    Ends,
}

fn next<'a>(reads: &Reads<'a>, code: Code<'a>) -> Next<'a> {
    let Some(parent) = code.parent() else {
        return Next::Ends;
    };
    let is_it = |node| parent.at(node) == code;
    match *parent.kind() {
        Kind::Cast { ty, .. } => match parent.at(ty).name() {
            "u32" | "u64" | "u128" | "usize" | "size_t" => Next::LosesSign,
            "bool" | "f32" | "f64" | "u8" | "u16" => Next::Ends,
            _ => Next::Goes(vec![parent]),
        },
        Kind::Binary { op, .. } => match parent.text_of(op) {
            "+" | "-" | "*" | "/" | "%" | "|" | "^" | "<<" | ">>" => Next::Goes(vec![parent]),
            _ => Next::Ends,
        },
        Kind::If { condition, .. } if is_it(condition) => Next::Ends,
        Kind::Match { on, .. } if is_it(on) => Next::Goes(uses_of_parts(parent)),
        Kind::Arm { guard, .. } if guard.is_some_and(is_it) => Next::Ends,
        Kind::Block { value, .. } if !value.is_some_and(is_it) => Next::Ends,
        Kind::Unary { .. }
        | Kind::Borrow { .. }
        | Kind::OrReturn { .. }
        | Kind::Await { .. }
        | Kind::Block { .. }
        | Kind::If { .. }
        | Kind::Arm { .. }
        | Kind::Match { .. } => Next::Goes(vec![parent]),
        Kind::Let { .. } | Kind::LetCondition { .. } => Next::Goes(parent.variable_uses()),
        Kind::Assign { target, .. } => match parent.at(target).kind() {
            Kind::Field { .. } => Next::Goes(reads.of(parent.at(target))),
            _ => Next::Goes(start(parent.at(target)).variable_uses()),
        },
        Kind::Return { .. } => parent.function().map_or(Next::Ends, |function| {
            Next::Goes(reads.cx.possible_callers(function))
        }),
        Kind::Function { .. } => Next::Goes(reads.cx.possible_callers(parent)),
        Kind::Call { .. } | Kind::MethodCall { .. } => next_after_call(code, parent),
        // `limit.map(|limit| limit.min(100))`
        Kind::Closure { .. } => match parent.parent() {
            Some(call) if matches!(call.kind(), Kind::MethodCall { .. }) => Next::Goes(vec![call]),
            _ => Next::Ends,
        },
        Kind::Named { .. } => Next::Goes(reads.of(parent)),
        Kind::For { over, .. } if is_it(over) => Next::Goes(parent.variable_uses()),
        // What is in a list, or in `Page(count)`.
        Kind::Macro { .. } if parent.library_macro() == Some("vec") => Next::Goes(vec![parent]),
        Kind::Index { of, .. } if !is_it(of) => Next::Ends,
        Kind::Field { .. } | Kind::Index { .. } | Kind::List { .. } | Kind::Repeat { .. } => {
            Next::Goes(vec![parent])
        }
        _ => Next::Ends,
    }
}

fn next_after_call<'a>(code: Code<'a>, call: Code<'a>) -> Next<'a> {
    let functions = call.sure_targets();
    if !functions.is_empty() {
        let inputs = functions.into_iter().flat_map(|to| call.args_for(to));
        let inputs = inputs.filter(|(_, given)| *given == code);
        let uses = inputs.flat_map(|(input, _)| input.variable_uses());
        return Next::Goes(uses.collect());
    }
    if call.receiver() != Some(code) && !call.args().contains(&code) {
        return Next::Ends;
    }
    let name = call.name();
    if is_positive(call) {
        return Next::Ends;
    }
    if call.receiver() != Some(code) {
        return next_after_input(call);
    }
    match name {
        "abs" | "abs_diff" | "cast_unsigned" | "unsigned_abs" => Next::LosesSign,
        _ if WITH_CLOSURE.contains(&name) => next_in_closure(call),
        _ if HARMLESS.contains(&name) || name.starts_with("is_") => Next::Ends,
        // Nobody knows the others, but most of them give something with the same sign.
        _ => Next::Goes(vec![call]),
    }
}

/// What a function that we cannot read does with a number that it gets.
fn next_after_input(call: Code<'_>) -> Next<'_> {
    let name = call.name();
    let is_method = call.receiver().is_some();
    match name {
        "Ok" | "Some" if !is_method => Next::Goes(vec![call]),
        // `Page(count)`
        _ if !is_method && name.starts_with(char::is_uppercase) => Next::Goes(vec![call]),
        // `other.min(count)`, `cmp::min(count, 100)` and `limit.unwrap_or(count)`
        _ if GIVES_INPUT.contains(&name) => Next::Goes(vec![call]),
        _ if gives(name) == Some(Gives::InsideOr) => Next::Goes(vec![call]),
        // `i64::from(count)`, but `u64::try_from(count)` fails below zero.
        "from" | "try_from" if !is_method && has_sign(call.text()) => Next::Goes(vec![call]),
        _ => Next::Ends,
    }
}

/// Whether a call such as `i64::from(count)` starts with a type that can be below zero.
fn has_sign(call: &str) -> bool {
    let ty = call.split("::").next().unwrap_or_default();
    matches!(ty, "i8" | "i16" | "i32" | "i64" | "i128" | "isize")
}

/// The places where the closure in `count.map(|count| ..)` uses its input.
fn next_in_closure(call: Code<'_>) -> Next<'_> {
    let closure = call.args().into_iter().next_back();
    let closure = closure.filter(|code| matches!(code.kind(), Kind::Closure { .. }));
    closure.map_or(Next::Goes(vec![call]), |closure| {
        let inputs = closure.params().into_iter();
        Next::Goes(inputs.flat_map(Code::variable_uses).collect())
    })
}

/// Where the variables are used that the arms of a `match` create.
fn uses_of_parts(code: Code<'_>) -> Vec<Code<'_>> {
    let Kind::Match { arms, .. } = code.kind() else {
        return Vec::new();
    };
    let arms = arms.iter().map(|&arm| code.at(arm));
    arms.flat_map(Code::variable_uses).collect()
}
