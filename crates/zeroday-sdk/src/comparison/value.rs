//! Which code has the same value.

use zeroday_ast::Kind;

use super::changed::{all_changes, is_about};
use crate::Code;
use crate::maximums::{Name, start};

/// So that strange code does not take forever.
const MAX_PARTS: usize = 50;
const MAX_COPIES: usize = 10;

/// The types of numbers, with how many bits they have for sure and at most.
const TYPES: &[(&str, u32, u32)] = &[
    ("u8", 8, 8),
    ("u16", 16, 16),
    ("u32", 32, 32),
    ("u64", 64, 64),
    ("u128", 128, 128),
    // Nobody runs this on something smaller.
    ("usize", 32, 64),
    ("i8", 8, 8),
    ("i16", 16, 16),
    ("i32", 32, 32),
    ("i64", 64, 64),
    ("i128", 128, 128),
    ("isize", 32, 64),
];

/// What some code stands for, so that two pieces of code with the same one have the same value if
/// nothing changes in between.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Value<'a> {
    /// The code without its names, such as `+ # 4` for `start + 4`.
    shape: String,
    pub names: Vec<Name<'a>>,
    code: Same<Code<'a>>,
}

/// Something that does not count when we compare.
#[derive(Clone, Copy, Debug)]
struct Same<T>(T);

impl<T> PartialEq for Same<T> {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl<'a> Value<'a> {
    pub fn of(code: Code<'a>) -> Self {
        let only_here = || Value {
            shape: format!("{:?}", code.place),
            names: Vec::new(),
            code: Same(code),
        };
        let mut shape = String::new();
        let mut names = Vec::new();
        let mut todo = vec![code];
        for count in 0.. {
            let Some(part) = todo.pop() else { break };
            if count == MAX_PARTS || is_another_each_time(part) {
                return only_here();
            }
            let part = without_wrappers(part);
            match *part.kind() {
                Kind::Binary { op, left, right } => {
                    shape += part.text_of(op);
                    todo.extend([part.at(right), part.at(left)]);
                }
                Kind::Unary { op, value } => {
                    shape += part.text_of(op);
                    todo.push(part.at(value));
                }
                Kind::Cast { value, ty } => {
                    shape += "as ";
                    shape += part.at(ty).text();
                    todo.push(part.at(value));
                }
                Kind::Literal(_) => shape += part.text(),
                _ => {
                    shape.push('#');
                    names.push(Name::of(part));
                }
            }
            shape.push(' ');
        }
        Value {
            shape,
            names,
            code: Same(code),
        }
    }

    /// Whether it is only a variable or a part of one, and not something like `start + 4`.
    pub fn is_name(&self) -> bool {
        self.shape == "# "
    }

    /// What `.len()` of this gives.
    pub fn length(mut self) -> Self {
        self.names = match &self.names[..] {
            [name] if self.is_name() => vec![name.clone().with_field(&[".len()"])],
            _ => Vec::new(),
        };
        if self.names.is_empty() {
            self.shape += "len";
        }
        self
    }

    /// The code that has this value.
    pub fn code(&self) -> Code<'a> {
        self.code.0
    }

    /// Whether nothing in the function changes it.
    pub fn never_changes(&self) -> bool {
        let changes = self.code().function().map(all_changes);
        changes.is_some_and(|changes| !self.names.iter().any(|name| is_about(name, &changes)))
    }
}

/// A value, and what its variable was made from if that is all of it. For the `i` after
/// `let i = n;`, that is `i` and `n`.
pub(super) fn same_values(code: Code<'_>) -> Vec<Value<'_>> {
    let mut found = vec![Value::of(code)];
    let mut at = code;
    while found.len() < MAX_COPIES
        && !is_another_each_time(at)
        && let Some(from) = copied_from(without_wrappers(at))
    {
        found.push(Value::of(from));
        at = from;
    }
    found
}

/// The `b` in `let a = b` and `match b { a => .. }`, if this is that `a`.
fn copied_from(variable: Code<'_>) -> Option<Code<'_>> {
    let by = only_creator(variable)?;
    let is_all = matches!(by.pattern().kind(), Kind::Binding { mutable: false, .. });
    match *by.kind() {
        Kind::Let { value, .. } if is_all => value.map(|value| by.at(value)),
        Kind::Arm { .. } if is_all => match *by.parent()?.kind() {
            Kind::Match { on, .. } => Some(by.at(on)),
            _ => None,
        },
        _ => None,
    }
}

/// What creates a variable, if it is the same for each system.
pub(super) fn only_creator(variable: Code<'_>) -> Option<Code<'_>> {
    match variable.each_created_by()[..] {
        [only] if matches!(variable.kind(), Kind::Path { .. }) => Some(only),
        _ => None,
    }
}

/// The `n` in `&n`, `n.clone()`, `u64::from(n)`, and in `n as u64` if that is the same number.
pub(super) fn without_wrappers(code: Code<'_>) -> Code<'_> {
    let is_number = |ty: &str| TYPES.iter().any(|(name, ..)| *name == ty);
    let mut at = code;
    loop {
        let args = at.args();
        let inside = match *at.kind() {
            Kind::Cast { value, ty } if keeps_number(at.at(value), at.at(ty)) => Some(at.at(value)),
            // Somebody has to look at the error of a `try_from` to get here.
            Kind::Call { callee, .. } if matches!(at.name(), "from" | "try_from") => {
                let ty = at.at(callee).text().rsplit("::").nth(1);
                let is_number = ty.is_some_and(is_number) && args.len() == 1;
                is_number.then(|| args[0])
            }
            _ => at.unwrapped_once(),
        };
        match inside {
            Some(inside) => at = inside,
            None => return at,
        }
    }
}

/// Whether `value as ty` is the same number for each value.
fn keeps_number(value: Code, ty: Code) -> bool {
    let find = |name: &str| TYPES.iter().find(|(ty, ..)| *ty == name);
    let Some(from) = value.type_of() else {
        return false;
    };
    let (Some((from, _, most)), Some((to, least, _))) = (find(&from.name), find(ty.text())) else {
        return false;
    };
    let is_signed = |ty: &str| ty.starts_with('i');
    match (is_signed(from), is_signed(to)) {
        (false, true) => most < least,
        (true, false) => false,
        _ => most <= least || from == to,
    }
}

/// Whether this can be something else each time without a change that we see, as `flag.load(..)`
/// and `cell.get()`. Another thread can change it, or something behind a `&`.
fn is_another_each_time(code: Code) -> bool {
    let mut parts = std::iter::successors(Some(code), |code| code.towards_start());
    parts.any(|part| match part.kind() {
        Kind::MethodCall { args, .. } => match part.name() {
            "get" => args.is_empty(),
            name => matches!(name, "borrow" | "elapsed" | "load" | "lock" | "write"),
        },
        _ => false,
    })
}

/// See [`Code::is_same_variable`].
pub(super) fn is_same_variable<'a>(one: Code<'a>, other: Code<'a>) -> bool {
    let [one, other] = [one, other].map(|code| match code.pattern().unwrapped() {
        // Its uses have the same name.
        code if matches!(code.kind(), Kind::Binding { .. }) => {
            let mut uses = code.variable_uses().into_iter();
            uses.find(|used| only_creator(*used).is_some())
                .unwrap_or(code)
        }
        code => code,
    });
    if one == other && matches!(one.kind(), Kind::Binding { .. }) {
        return true;
    }
    let names = [one, other].map(Name::of);
    let starts = [one, other].map(start);
    let is_variable = |code: Code| code.created_by().is_some();
    let has_name = names[0].owners().next().is_some();
    has_name
        && match starts.map(is_variable) {
            [true, true] => names[0] == names[1],
            [false, false] => {
                let [one_name, other_name] = starts.map(Code::full_names);
                let has_same_start = !one_name.is_empty() && one_name == other_name;
                has_same_start && has_same_parts(one, other)
            }
            _ => false,
        }
}

/// Whether two parts of the same `static` are the same, such as `CONFIG.size` in two files.
fn has_same_parts(one: Code, other: Code) -> bool {
    let after = |code: Code| {
        let end = start(code).range().end - code.range().start;
        code.text()[end..].to_owned()
    };
    after(one) == after(other)
}
