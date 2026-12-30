//! Finds everything that the value of some code can be.
//!
//! The flow says that data can get somewhere. For `form.owner.unwrap_or(user.id)` that is so for
//! the `user`, but the visitor can choose another value. So this goes back from a value to all
//! that it can come from. If it does not understand a step, the answer is no, which only gives
//! one report more.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use zeroday_ast::{ExitKind, Gives, NodeId, VariableId, can_change_by_name, gives, only_looks};

use crate::{Code, Kind};

/// How many steps to look at for one value. Real code has less than fifty.
const MAX_STEPS: usize = 500;

/// Methods that only look at a value. Others can change a variable that is `mut`. Something like
/// `cell.set(3)` can change every variable, and nobody looks for that.
const ONLY_LOOK: [&str; 9] = [
    "cmp", "contains", "eq", "get", "is_empty", "iter", "len", "ne", "trim",
];

/// What we know about the variables, so that nobody has to look for it again each time.
#[derive(Default)]
pub(super) struct Known<'a> {
    changes: RefCell<HashMap<Code<'a>, Rc<Vec<Change<'a>>>>>,
    /// For each function, the names that are in a macro in a way that we cannot read.
    unread: RefCell<HashMap<Code<'a>, Rc<HashSet<&'a str>>>>,
}

/// What code writes into a variable.
struct Change<'a> {
    /// Where the variable is in that code. `None` for a macro that we cannot read.
    at: Option<Code<'a>>,
    /// The `["user", "id"]` of `cx.user.id = 3`.
    written: Vec<&'a str>,
    /// `None` if we do not know what it is.
    value: Option<Code<'a>>,
}

/// One of the values that something can be.
#[derive(Clone)]
struct Step<'a> {
    code: Code<'a>,
    /// The fields that are read from it, with the first one at the end. That is `["id", "user"]`
    /// for the `cx` in `cx.user.id`.
    parts: Vec<&'a str>,
    /// The call that we went into, if the code is in another function.
    call: Option<Rc<Inside<'a>>>,
}

struct Inside<'a> {
    call: Code<'a>,
    function: Code<'a>,
    around: Option<Rc<Inside<'a>>>,
    /// This call and all around it. One function can get something else each time.
    calls: Vec<Code<'a>>,
}

impl<'a> Step<'a> {
    /// The same parts of another value.
    fn to(&self, code: Code<'a>) -> Self {
        Step {
            code,
            ..self.clone()
        }
    }

    /// All of another value, if we do not know which part of it this is.
    fn to_all_of(&self, code: Code<'a>) -> Self {
        Step {
            code,
            parts: Vec::new(),
            ..self.clone()
        }
    }

    /// The values that code is made from, such as the two in `a + b`. A fixed one in it does not
    /// matter. `None` if there are no others.
    fn made_of(&self, all: impl IntoIterator<Item = Code<'a>>) -> Option<Vec<Self>> {
        let all = all.into_iter();
        let all = all.filter(|code| !matches!(code.unwrapped().kind(), Kind::Literal(_)));
        let all: Vec<_> = all.map(|code| self.to_all_of(code)).collect();
        (!all.is_empty()).then_some(all)
    }

    fn at(&self, node: NodeId) -> Self {
        self.to(self.code.at(node))
    }

    /// The calls that lead to this code, if it is in another function.
    fn calls(&self) -> Vec<Code<'a>> {
        let calls = self.call.as_ref().map(|call| call.calls.clone());
        calls.unwrap_or_default()
    }
}

/// The inputs that a value comes from, if all that it can be is either data or from an input.
/// `None` if it can also be something else.
pub(super) fn inputs_of<'a>(
    code: Code<'a>,
    is_data: &dyn Fn(Code<'a>) -> bool,
    known: &Known<'a>,
) -> Option<Vec<Code<'a>>> {
    let mut inputs = Vec::new();
    let mut seen = HashSet::new();
    let mut todo = vec![Step {
        code,
        parts: Vec::new(),
        call: None,
    }];
    while let Some(step) = todo.pop() {
        // Those do not get here, or only as the error that a `?` gives back.
        let is_gone = step.code.always_leaves() || step.code.name() == "Err";
        let key = (step.code, step.parts.clone(), step.calls());
        if is_gone || is_data(step.code) || !seen.insert(key) {
            continue;
        }
        if seen.len() > MAX_STEPS {
            return None;
        }
        if let Kind::Param { .. } = step.code.kind() {
            match (&step.call, given_to_closure(step.code)) {
                (_, Some(given)) => todo.push(step.to_all_of(given)),
                (Some(inside), None) => {
                    let mut pairs = inside.call.args_for(inside.function).into_iter();
                    let (_, given) = pairs.find(|(param, _)| *param == step.code)?;
                    todo.push(Step {
                        code: given,
                        parts: step.parts,
                        call: inside.around.clone(),
                    });
                }
                (None, None) => inputs.push(step.code),
            }
            continue;
        }
        todo.extend(before(&step, known)?);
    }
    Some(inputs)
}

/// The values that a value can be, one step before. `None` if we do not know.
fn before<'a>(step: &Step<'a>, known: &Known<'a>) -> Option<Vec<Step<'a>>> {
    let code = step.code;
    let each = |nodes: &[NodeId]| Some(nodes.iter().map(|&node| step.at(node)).collect());
    match *code.kind() {
        Kind::Borrow { value, .. }
        | Kind::Cast { value, .. }
        | Kind::OrReturn { value }
        | Kind::Await { value }
        | Kind::Unary { value, .. }
        | Kind::Repeat { item: value, .. }
        | Kind::Block {
            label: None,
            value: Some(value),
            ..
        } if !code.source().tree.is_conditional(value) => each(&[value]),
        Kind::Async { .. } => exits_of(step, code),
        Kind::Field { of, name } => {
            let mut step = step.at(of);
            step.parts.push(code.text_of(name));
            Some(vec![step])
        }
        Kind::Index { of, .. } => Some(vec![step.to_all_of(code.at(of))]),
        Kind::If {
            then,
            otherwise: Some(otherwise),
            ..
        } => each(&[then, otherwise]),
        Kind::Match { ref arms, .. } => {
            let bodies = arms.iter().map(|&arm| match *code.at(arm).kind() {
                Kind::Arm { body, .. } => body,
                _ => arm,
            });
            each(&bodies.collect::<Vec<_>>())
        }
        Kind::List { ref items } => {
            let number = step.parts.last().and_then(|part| part.parse().ok());
            match number.and_then(|number: usize| items.get(number)) {
                Some(&item) => {
                    let mut step = step.at(item);
                    step.parts.pop();
                    Some(vec![step])
                }
                None => each(items),
            }
        }
        Kind::New {
            ref fields, base, ..
        } => field_of(step, fields, base),
        Kind::Binary { op, left, right } => {
            let is_number = matches!(
                code.text_of(op),
                "+" | "-" | "*" | "/" | "%" | "&" | "|" | "^" | "<<" | ">>"
            );
            let both = [left, right].map(|side| code.at(side));
            is_number.then(|| step.made_of(both))?
        }
        Kind::Macro { ref args, .. } => match code.library_macro() {
            Some("format") => step.made_of(code.args()),
            Some("vec") => each(args),
            _ => None,
        },
        Kind::Call { .. } | Kind::MethodCall { .. } => given_by(step),
        Kind::Path { .. } => in_variable(step, known),
        _ => None,
    }
}

/// What is in one field of `Page { owner, id }`, or in all of them.
fn field_of<'a>(step: &Step<'a>, fields: &[NodeId], base: Option<NodeId>) -> Option<Vec<Step<'a>>> {
    let code = step.code;
    let fields = fields.iter().map(|&field| match *code.at(field).kind() {
        Kind::Named { name, value } => (code.text_of(name), value),
        _ => (code.at(field).text(), field),
    });
    let mut fields: Vec<(&str, NodeId)> = fields.collect();
    let Some(&wanted) = step.parts.last() else {
        let all = fields.iter().map(|(_, value)| *value).chain(base);
        return Some(all.map(|value| step.at(value)).collect());
    };
    fields.retain(|(name, _)| *name == wanted);
    match (&fields[..], base) {
        ([(_, value)], _) => {
            let mut step = step.at(*value);
            step.parts.pop();
            Some(vec![step])
        }
        ([], Some(base)) => Some(vec![step.at(base)]),
        _ => None,
    }
}

/// What a call can give.
fn given_by<'a>(step: &Step<'a>) -> Option<Vec<Step<'a>>> {
    let call = step.code;
    let bodies = call.possible_bodies().unwrap_or_default();
    if !bodies.is_empty() {
        let mut all = Vec::new();
        for function in bodies {
            let inside = Inside {
                call,
                function,
                around: step.call.clone(),
                calls: [step.calls(), vec![call]].concat(),
            };
            let inside = Step {
                call: Some(Rc::new(inside)),
                ..step.clone()
            };
            all.extend(exits_of(&inside, function)?);
        }
        return Some(all);
    }
    if let Some(inside) = call.unwrapped_once() {
        return Some(vec![step.to(inside)]);
    }
    let is_variable = |callee: NodeId| {
        let names = &call.source().names;
        names.variable(callee).is_some()
    };
    let args = call.args();
    // What a closure gives, or the value if there is none.
    let given = |number: usize| {
        let arg = *args.get(number)?;
        match arg.kind() {
            Kind::Closure { .. } => exits_of(step, arg),
            _ => Some(vec![step.to(arg)]),
        }
    };
    let or = |first: Option<Vec<Step<'a>>>, second: Option<Vec<Step<'a>>>| {
        Some([first?, second?].concat())
    };
    let on = call.receiver();
    let same = || Some(vec![step.to(on?)]);
    match (call.name(), args.len()) {
        _ if matches!(*call.kind(), Kind::Call { callee, .. } if is_variable(callee)) => None,
        ("or" | "or_else" | "unwrap_or" | "unwrap_or_else", 1) if on.is_some() => {
            or(same(), given(0))
        }
        ("map_or" | "map_or_else", 2) if on.is_some() => or(given(0), given(1)),
        ("and_then" | "filter_map" | "flat_map" | "map" | "then", 1) if on.is_some() => given(0),
        ("filter" | "find", 1) if on.is_some() => same(),
        (name, _) if gives(name) == Some(Gives::Around) => same(),
        ("err" | "expect_err" | "into_err" | "unwrap_err" | "unwrap_err_unchecked", _) => None,
        // The default is something else, and who knows what other closures do.
        (name, _) if gives(name) == Some(Gives::InsideOr) => None,
        _ if args
            .iter()
            .any(|arg| matches!(arg.kind(), Kind::Closure { .. })) =>
        {
            None
        }
        _ => step.made_of(on.into_iter().chain(args.iter().copied())),
    }
}

/// What a function or closure can give.
fn exits_of<'a>(step: &Step<'a>, function: Code<'a>) -> Option<Vec<Step<'a>>> {
    let mut all = Vec::new();
    for exit in function.exits_without(|_| false) {
        let value = match (exit.kind, exit.code.kind()) {
            (ExitKind::Panic | ExitKind::Error, _) => continue,
            (ExitKind::Return, Kind::Return { value }) => exit.code.at((*value)?),
            (ExitKind::End | ExitKind::Return, _) => exit.code,
            _ => return None,
        };
        all.push(step.to(value));
    }
    Some(all)
}

/// For the `x` in `user.groups.iter().any(|x| ..)`, the call it is from. `None` for an error, as
/// in `load().unwrap_or_else(|x| ..)`.
fn given_to_closure(param: Code<'_>) -> Option<Code<'_>> {
    let closure = param.parent()?;
    let call = closure.parent()?;
    let gets_the_error = match call.name() {
        "inspect_err" | "is_err_and" | "map_err" | "or_else" | "unwrap_or_else" => true,
        "map_or_else" => call.args().first() == Some(&closure),
        _ => false,
    };
    if gets_the_error {
        return None;
    }
    let is_one = matches!(closure.kind(), Kind::Closure { params, .. } if params.len() == 1);
    let is_own = !call.possible_bodies().unwrap_or_default().is_empty();
    call.receiver().filter(|_| is_one && !is_own)
}

/// What can be in a variable. There can be one for each system.
fn in_variable<'a>(step: &Step<'a>, known: &Known<'a>) -> Option<Vec<Step<'a>>> {
    let names = &step.code.source().names;
    let last = names.variable(step.code.place.node)?;
    let mut all = Vec::new();
    for variable in names.each_version(last) {
        let binding = step.code.at(names.created_at(variable));
        let changes = changed_to(step, &known.changes_of(variable, binding))?;
        let mut is_empty = changes.is_empty();
        all.extend(changes);
        for binding in in_each_option(binding) {
            let first = created_from(step, binding)?;
            is_empty &= first.is_none();
            all.extend(first);
        }
        if is_empty {
            return None;
        }
    }
    Some(all)
}

/// In `Ok(id) | Other(id)`, both of them are the same variable.
fn in_each_option(binding: Code<'_>) -> Vec<Code<'_>> {
    let is_pattern = |code: &Code| {
        matches!(
            code.kind(),
            Kind::AnyOf { .. } | Kind::Binding { .. } | Kind::Named { .. } | Kind::Pattern { .. }
        )
    };
    let around = binding.around().take_while(is_pattern);
    let options = around.filter(|code| matches!(code.kind(), Kind::AnyOf { .. }));
    let Some(all) = options.last() else {
        return vec![binding];
    };
    let is_same =
        |code: &Code| matches!(code.kind(), Kind::Binding { .. }) && code.name() == binding.name();
    all.inside().filter(is_same).collect()
}

/// The value that a pattern takes a variable from, or the input that it is in. `Some(None)` for
/// `let owner;`.
fn created_from<'a>(step: &Step<'a>, binding: Code<'a>) -> Option<Option<Step<'a>>> {
    let mut step = step.to(binding);
    let mut last = binding;
    for around in binding.around() {
        let code = |node| around.at(node);
        match *around.kind() {
            Kind::Named { name, .. } => step.parts.push(around.text_of(name)),
            Kind::Pattern { .. } if around.is_for_good() == Some(true) => {}
            // We do not look for what is in an error.
            Kind::Pattern { .. } if around.is_for_good() == Some(false) => return None,
            Kind::Pattern { path, ref parts } => {
                let has_names = path.is_some() && around.text().ends_with('}');
                let place = parts.iter().position(|&part| code(part) == last)?;
                let is_after_rest = parts[..place].iter().any(|&part| code(part).text() == "..");
                match (has_names, last.kind()) {
                    (true, Kind::Named { .. }) => {}
                    (true, Kind::Binding { name, .. }) => step.parts.push(last.text_of(*name)),
                    (false, _) if !is_after_rest => step.parts.push(NUMBERS.get(place)?),
                    _ => return None,
                }
            }
            Kind::AnyOf { .. } | Kind::Binding { .. } => {}
            Kind::Let { value, .. } => return Some(value.map(|value| step.to(code(value)))),
            Kind::LetCondition { value, .. } => return Some(Some(step.to(code(value)))),
            Kind::For { over, .. } => return Some(Some(step.to_all_of(code(over)))),
            Kind::Arm { .. } => match *around.parent()?.kind() {
                Kind::Match { on, .. } => return Some(Some(step.to(code(on)))),
                _ => return None,
            },
            Kind::Param { .. } => return Some(Some(step.to(around))),
            _ => return None,
        }
        last = around;
    }
    None
}

/// The names of the fields of a tuple.
const NUMBERS: [&str; 8] = ["0", "1", "2", "3", "4", "5", "6", "7"];

/// What code writes into the part of a variable that we read. `None` if something else can
/// change it.
fn changed_to<'a>(step: &Step<'a>, changes: &[Change<'a>]) -> Option<Vec<Step<'a>>> {
    if changes.len() > MAX_STEPS {
        return None;
    }
    let mut found = Vec::new();
    for change in changes {
        // For the `user` in `rename(&mut user).id` and `let same = &mut user;`, we look at what
        // `rename` writes, and at what somebody does with `same`, when we go through them.
        let is_itself = change.at == Some(step.code);
        let mut both = change.written.iter().zip(step.parts.iter().rev());
        if is_itself || both.any(|(written, read)| written != read) {
            continue;
        }
        let mut step = step.to(change.value?);
        let left = step.parts.len().saturating_sub(change.written.len());
        step.parts.truncate(left);
        found.push(step);
    }
    Some(found)
}

impl<'a> Known<'a> {
    /// Everything that can change a variable.
    fn changes_of(&self, variable: VariableId, binding: Code<'a>) -> Rc<Vec<Change<'a>>> {
        if let Some(known) = self.changes.borrow().get(&binding) {
            return known.clone();
        }
        let uses = binding.source().names.uses_of(variable).iter();
        let uses = uses.map(|&one| binding.at(one));
        let uses = uses.filter(|one| matches!(one.kind(), Kind::Path { .. }));
        let uses: Vec<Code> = uses.collect();
        // It is the same variable each time, so one use is enough.
        let is_borrowed = uses.first().is_some_and(|one| one.is_mutable_reference());
        let is_fixed = is_fixed_input(binding);
        let is_mutable =
            is_borrowed || matches!(binding.kind(), Kind::Binding { mutable: true, .. });
        let is_late = matches!(
            binding.parent().map(Code::kind),
            Some(Kind::Let { value: None, .. })
        );
        let mut found: Vec<Change> = uses
            .into_iter()
            .filter_map(|one| change_by(one, is_borrowed, is_mutable || is_late, is_fixed))
            .collect();
        let is_unread = (is_mutable || is_late)
            && binding
                .function()
                .is_some_and(|function| self.unread_in(function).contains(binding.name()));
        if is_unread {
            found.push(Change {
                at: None,
                written: Vec::new(),
                value: None,
            });
        }
        let found = Rc::new(found);
        self.changes.borrow_mut().insert(binding, found.clone());
        found
    }

    /// See [`Known::unread`].
    fn unread_in(&self, function: Code<'a>) -> Rc<HashSet<&'a str>> {
        if let Some(known) = self.unread.borrow().get(&function) {
            return known.clone();
        }
        let mut found = HashSet::new();
        for code in function.inside().filter(|&code| can_write(code)) {
            let paths = code.inside();
            let paths = paths.filter(|path| matches!(path.kind(), Kind::Path { .. }));
            let read: HashSet<usize> = paths.map(|path| path.range().start).collect();
            let words = code.source().tree.tokens(code.span()).iter();
            let words = words.filter(|word| !read.contains(&(word.start as usize)));
            found.extend(words.map(|&word| code.text_of(word)));
        }
        let found = Rc::new(found);
        self.unread.borrow_mut().insert(function, found.clone());
        found
    }
}

/// Whether some code is a macro that can write into a variable, as `set!(name, 3)` and
/// `write!(name, "3")` do.
fn can_write(code: Code) -> bool {
    let is_macro = matches!(code.kind(), Kind::Macro { .. });
    is_macro && !code.library_macro().is_some_and(only_looks)
}

/// Whether this is an input such as `user: User`, which nobody can change. The type of a variable
/// or of the input of a closure can still be a `&mut User`.
fn is_fixed_input(binding: Code) -> bool {
    let mut around = binding.around();
    let input = around.find(|code| matches!(code.kind(), Kind::Param { .. }));
    let is_function = |code: Code| matches!(code.kind(), Kind::Function { .. });
    input.is_some_and(|input| {
        input.parent().is_some_and(is_function) && !input.text().contains("mut ")
    })
}

/// What the code around a use of a variable writes into it. `is_borrowed` is for a
/// `user: &mut User`, and `is_fixed` for one that nobody can change.
fn change_by(
    used: Code<'_>,
    is_borrowed: bool,
    is_mutable: bool,
    is_fixed: bool,
) -> Option<Change<'_>> {
    let mut at = used;
    let mut written = Vec::new();
    while let Some(around) = at.parent() {
        match *around.kind() {
            Kind::Field { name, .. } => written.push(around.text_of(name)),
            Kind::Index { of, .. } if around.at(of) == at => {}
            Kind::Unary { op, .. } if around.text_of(op) == "*" => {}
            _ => break,
        }
        at = around;
    }
    let by = at.parent()?;
    let is_target = |code: Code, value: Code| matches!(code.kind(), Kind::Assign { target, .. } if code.at(*target) == value);
    let mut value = None;
    let is_change = match *by.kind() {
        Kind::Assign { value: new, .. } if is_target(by, at) => {
            value = Some(by.at(new));
            true
        }
        // `(owner, count) = load()`
        Kind::List { .. } => by.parent().is_some_and(|around| is_target(around, by)),
        Kind::Borrow { mutable, .. } => mutable,
        Kind::Macro { .. } => is_mutable && can_write(by),
        Kind::Call { ref args, .. } | Kind::MethodCall { ref args, .. }
            if args.contains(&at.place.node) =>
        {
            let functions = by.possible_bodies().unwrap_or_default();
            // Somebody who gets a `user: &mut User` can change it, but not if they only want a
            // `&User`. They can also get it as a `T`.
            let is_given = is_borrowed && at == used;
            let takes_it = |&function: &Code| {
                let mut pairs = by.args_for(function).into_iter();
                pairs.any(|(input, given)| {
                    let only_looks = input.text().contains('&');
                    given == at && (input.is_mutable_input() || is_given && !only_looks)
                })
            };
            functions.iter().any(takes_it) || functions.is_empty() && is_given
        }
        Kind::MethodCall { receiver, .. } if by.at(receiver) == at => {
            let bodies = by.possible_bodies().unwrap_or_default();
            let changes = |function: &Code| {
                let first = function.params().first().map(|first| first.text());
                first.is_some_and(|first| first.contains('&') && first.contains("mut "))
            };
            let name = by.name();
            let is_harmless = gives(name).is_some() || ONLY_LOOK.contains(&name);
            match bodies.is_empty() {
                true if name.ends_with("_mut") => true,
                true => !is_harmless && (is_mutable || !is_fixed && can_change_by_name(name)),
                false => bodies.iter().any(changes),
            }
        }
        _ => false,
    };
    is_change.then_some(Change {
        at: Some(used),
        written,
        value,
    })
}
