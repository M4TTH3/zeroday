//! Every use of a variable that can change its value, as far as we know.
//!
//! [`super::changes`] has the ways to change something that we know. That is enough to find out
//! where data can get larger. But whoever says that a value is still the same has to be sure of it,
//! so this goes the other way around. It looks at each use of a variable, and it leaves out the
//! ones that surely do no harm.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use zeroday_ast::{
    Certainty, Kind, Targets, Type, can_change_by_name, gives, only_looks, only_looks_at,
};

use super::names::start;
use super::uses::is_used;
use crate::Code;
use crate::origin::keeps_items;

/// So that strange code does not take forever. After that, everything can happen.
const MAX_VALUES: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Can {
    No,
    Maybe,
    Yes,
}

/// Why we do not know if a value stays the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum By {
    /// A macro that nobody knows. It can do anything with it.
    Macro,
    /// A method that nobody knows. A plain number has none that changes it.
    Method,
    /// Somebody else gets the value. That is only a change if it is a `&mut`.
    Value,
}

/// A use that can change a value.
pub(super) struct Unsure<'a> {
    /// What can change, such as `page.size`.
    pub value: Code<'a>,
    /// Whether only the items in it can, as for `for row in rows`.
    pub is_items: bool,
    /// `None` if it is surely a change.
    pub by: Option<By>,
    /// The code that does it.
    pub at: Code<'a>,
}

/// What a use of a variable does.
enum Use<'a> {
    Looks,
    /// This is one of the ways that [`super::changes`] knows.
    Changes,
    Unsure(By, Code<'a>),
    /// A pattern makes new variables from it, or a loop does so for each item.
    Taken {
        patterns: Vec<Code<'a>>,
        is_items: bool,
    },
}

/// Which variables of a function can change something.
#[derive(Default)]
pub(super) struct Variables<'a> {
    /// Whether it is something like a `&mut Page`, by the name in the pattern that creates it.
    references: RefCell<HashMap<Code<'a>, Can>>,
}

impl<'a> Variables<'a> {
    /// Whether somebody can change something with the variable at the start of `header.names`,
    /// because it is `mut` or a `&mut`.
    pub fn can_change(&self, code: Code<'a>) -> Can {
        let first = start(code);
        match created(first).any(is_mut) {
            true => Can::Yes,
            false => self.is_reference(first),
        }
    }

    /// Whether some code gives a `&mut`, so that somebody who gets it can change what is behind it.
    /// That is so for a `page: &mut Page`, but not for `page.size` or `*page`.
    pub fn gives_reference(&self, code: Code<'a>) -> Can {
        match code.kind() {
            Kind::Path { .. } => self.is_reference(code),
            Kind::Field { .. } | Kind::Index { .. } => {
                if let Some(field) = field_definition(code) {
                    return if has_mut(field) { Can::Yes } else { Can::No };
                }
                match code.type_of().and_then(|ty| ty.is_borrowed()) {
                    Some(false) => Can::No,
                    _ => Can::Maybe,
                }
            }
            _ => Can::No,
        }
    }

    fn is_reference(&self, variable: Code<'a>) -> Can {
        let all = created(variable).map(|created| {
            if let Some(&known) = self.references.borrow().get(&created) {
                return known;
            }
            let found = match made_from_reference(created) {
                Can::Maybe if variable.type_of().is_some_and(|ty| !can_be_reference(&ty)) => {
                    Can::No
                }
                found => found,
            };
            self.references.borrow_mut().insert(created, found);
            found
        });
        all.max().unwrap_or(Can::No)
    }

    /// What this use of a variable can change, if [`super::changes`] does not know it.
    pub fn unsure(&self, variable: Code<'a>) -> Option<Unsure<'a>> {
        if self.can_change(variable) == Can::No {
            return None;
        }
        let value = place(variable);
        let unsure = |is_items, by, at| {
            Some(Unsure {
                value,
                is_items,
                by,
                at,
            })
        };
        match self.use_of(value) {
            Use::Looks | Use::Changes => None,
            Use::Unsure(by, at) => unsure(false, Some(by), at),
            Use::Taken { patterns, is_items } => {
                let reference = self.gives_reference(value);
                match self.harm(&patterns, reference != Can::No) {
                    Can::No => None,
                    Can::Yes if reference == Can::Yes || patterns.iter().any(has_ref_mut) => {
                        unsure(is_items, None, value)
                    }
                    _ => unsure(is_items, Some(By::Value), value),
                }
            }
        }
    }

    /// Whether the new variables in some patterns change something of the old one. If that was no
    /// `&mut`, only those with a `ref mut` can.
    fn harm(&self, patterns: &[Code<'a>], is_reference: bool) -> Can {
        let mut found = Can::No;
        let mut seen = HashSet::new();
        let mut todo = patterns.to_vec();
        while let Some(pattern) = todo.pop() {
            if has_ref_mut(&pattern) {
                return Can::Yes;
            }
            if !is_reference {
                continue;
            }
            for variable in pattern.variable_uses() {
                if !seen.insert(variable) {
                    continue;
                }
                match self.use_of(place(variable)) {
                    _ if seen.len() > MAX_VALUES => return Can::Maybe,
                    Use::Looks => {}
                    Use::Changes => return Can::Yes,
                    Use::Unsure(..) => found = Can::Maybe,
                    Use::Taken { patterns, .. } => todo.extend(patterns),
                }
            }
        }
        found
    }

    fn use_of(&self, value: Code<'a>) -> Use<'a> {
        let given_to = |by| match self.gives_reference(value) {
            Can::No => Use::Looks,
            _ => Use::Unsure(By::Value, by),
        };
        let mut code = value;
        while let Some(by) = code.parent() {
            let is_it = |node| by.at(node) == code;
            let taken = |patterns: &[_], is_items| Use::Taken {
                patterns: patterns.iter().map(|&pattern| by.at(pattern)).collect(),
                is_items,
            };
            match *by.kind() {
                Kind::Assign { target, .. } if is_it(target) => return Use::Changes,
                Kind::Borrow { mutable: true, .. } => return Use::Changes,
                Kind::MethodCall { receiver, .. } if is_it(receiver) => {
                    return self.by_method(by, value);
                }
                Kind::Call { .. } | Kind::MethodCall { .. } => {
                    return self.by_function(by, code, value);
                }
                Kind::Macro { .. } => return by_macro(by, code),
                Kind::Let {
                    pattern,
                    value: Some(value),
                    ..
                } if is_it(value) => {
                    let pattern_end = by.at(pattern).range().end;
                    let ty = &by.source().tree.source()[pattern_end..code.range().start];
                    // Without a type, the old variable is gone after this.
                    return match by.at(pattern).kind() {
                        Kind::Binding { inner: None, .. } if !ty.contains("mut ") => {
                            match has_ref_mut(&by.at(pattern)) {
                                true => taken(&[pattern], false),
                                false => Use::Looks,
                            }
                        }
                        _ => taken(&[pattern], false),
                    };
                }
                Kind::LetCondition { pattern, value } if is_it(value) => {
                    return taken(&[pattern], false);
                }
                Kind::For { pattern, over, .. } if is_it(over) => return taken(&[pattern], true),
                Kind::Match { on, ref arms } if is_it(on) => {
                    let patterns = arms.iter().map(|&arm| by.at(arm).pattern());
                    return Use::Taken {
                        patterns: patterns.collect(),
                        is_items: false,
                    };
                }
                Kind::Block { value, .. } if !value.is_some_and(is_it) => return Use::Looks,
                Kind::If { condition, .. } if is_it(condition) => return Use::Looks,
                Kind::Arm { body, .. } if !is_it(body) => return Use::Looks,
                Kind::Cast { ty, .. } if !by.at(ty).text().contains('*') => return Use::Looks,
                // It is still the same value.
                Kind::Arm { .. }
                | Kind::Block { .. }
                | Kind::If { .. }
                | Kind::List { .. }
                | Kind::Match { .. }
                | Kind::Named { .. }
                | Kind::Other { name: "unsafe", .. } => code = by,
                Kind::Assign { .. } | Kind::Cast { .. } | Kind::New { .. } => return given_to(by),
                Kind::Async { .. }
                | Kind::Await { .. }
                | Kind::Binary { .. }
                | Kind::Borrow { .. }
                | Kind::Break { .. }
                | Kind::Closure { .. }
                | Kind::Field { .. }
                | Kind::For { .. }
                | Kind::Function { .. }
                | Kind::Index { .. }
                | Kind::Loop { .. }
                | Kind::OrReturn { .. }
                | Kind::Other { name: "range", .. }
                | Kind::Repeat { .. }
                | Kind::Return { .. }
                | Kind::Unary { .. }
                | Kind::While { .. } => return Use::Looks,
                _ => return given_to(by),
            }
        }
        Use::Looks
    }

    /// What a method does with what it is called on.
    fn by_method(&self, call: Code<'a>, value: Code<'a>) -> Use<'a> {
        let name = call.name();
        let targets = targets_of(call);
        let has_own = !targets.functions.is_empty();
        if is_clear(&targets) {
            let mut inputs = targets.functions.iter().filter_map(|&place| {
                let function = Code { place, ..call };
                function.params().first().copied()
            });
            return match inputs.any(Code::is_mutable_input) {
                true => Use::Changes,
                false => Use::Looks,
            };
        }
        let ty = value.type_of();
        let ty = ty.as_ref().map(|ty| &*ty.name);
        // An iterator over a `&mut Vec` can change the items.
        if name.starts_with("into") && self.gives_reference(value) != Can::No {
            return Use::Unsure(By::Value, call);
        }
        let is_known = gives(name).is_some() && name != "by_ref" && !can_change_by_name(name);
        if is_known || only_looks_at(ty, name) {
            return Use::Looks;
        }
        let is_change = !has_own && self.can_change(value) == Can::Yes;
        match is_change && (can_change_by_name(name) || !is_used(call)) {
            true => Use::Changes,
            false => Use::Unsure(By::Method, call),
        }
    }

    /// What a function does with a value that it gets.
    fn by_function(&self, call: Code<'a>, arg: Code<'a>, value: Code<'a>) -> Use<'a> {
        let reference = self.gives_reference(value);
        // Nobody can use a `&mut` again after `Some(page)`.
        if reference == Can::No || call.is_for_good().is_some() || call.name() == "drop" {
            return Use::Looks;
        }
        let targets = targets_of(call);
        let mut is_sure = is_clear(&targets);
        for &place in &targets.functions {
            let inputs = call.args_for(Code { place, ..call }).into_iter();
            let mut inputs = inputs.filter(|(_, given)| *given == arg);
            match inputs.next() {
                Some((input, _)) if has_mut(input) => return Use::Changes,
                Some(_) => {}
                None => is_sure = false,
            }
        }
        match is_sure {
            true => Use::Looks,
            false => Use::Unsure(By::Value, call),
        }
    }
}

impl Code<'_> {
    /// Whether a method can change what it is called on, or give something that can. If nobody knows
    /// the method, it can, as long as the variable is `mut` or a `&mut`.
    pub(crate) fn can_change_receiver(self) -> bool {
        let variables = Variables::default();
        self.receiver().is_some_and(|receiver| {
            let does = variables.by_method(self, receiver);
            !matches!(does, Use::Looks) && variables.can_change(receiver) != Can::No
        })
    }
}

/// What a macro does with a value.
fn by_macro<'a>(call: Code<'a>, value: Code<'a>) -> Use<'a> {
    let Some(name) = call.library_macro() else {
        let does = call.project().macro_inputs(call.place);
        return match (does.are_changed, does.can_change) {
            (true, _) => Use::Changes,
            (false, true) => Use::Unsure(By::Macro, call),
            _ => Use::Looks,
        };
    };
    let is_first = call.arg(0) == Some(value);
    let looks = match name {
        "write" | "writeln" => !is_first,
        _ => only_looks(name) || name.starts_with("assert") || name.starts_with("debug"),
    };
    match looks {
        true => Use::Looks,
        false => Use::Unsure(By::Macro, call),
    }
}

/// Every function of the project that a call can go to. This does not note in the manifest that a
/// name is too common, as [`Code::possible_targets`] does, because no rule asked for it.
pub(super) fn targets_of(call: Code) -> Targets {
    let project = call.project();
    project.calls().targets_of_call(project, call.place)
}

/// Whether these are all functions that a call can go to, and it is clear that it goes there.
fn is_clear(targets: &Targets) -> bool {
    let has_some = !targets.functions.is_empty() && !targets.is_cut;
    has_some && targets.certainty != Certainty::SameName
}

/// All of `rows[0].size`, for the `rows` in it.
fn place(variable: Code<'_>) -> Code<'_> {
    let mut value = variable;
    while let Some(around) = value.parent() {
        let is_part = match *around.kind() {
            Kind::Field { .. } => true,
            Kind::Index { of, .. } => around.at(of) == value,
            Kind::Unary { op, .. } => around.text_of(op) == "*",
            _ => false,
        };
        if !is_part {
            break;
        }
        value = around;
    }
    value
}

/// The names in the patterns that create a variable, one for each build.
fn created(variable: Code<'_>) -> impl Iterator<Item = Code<'_>> {
    let names = &variable.source().names;
    let all = names.versions_of(variable.place.node);
    all.map(move |one| variable.at(names.created_at(one)))
}

fn is_mut(binding: Code) -> bool {
    matches!(binding.kind(), Kind::Binding { mutable: true, .. })
}

/// Whether there is something like `ref mut size` in a pattern.
fn has_ref_mut(pattern: &Code) -> bool {
    pattern.text().contains("ref mut ")
}

/// Whether the type of an input or a field has a `&mut` or a `*mut` in it.
pub(super) fn has_mut(definition: Code) -> bool {
    let name = match *definition.kind() {
        Kind::Param { mutable: true, .. } => return true,
        // The one in `mut page: Page` is about the variable.
        Kind::Param { pattern, .. } => definition.at(pattern).range().len(),
        _ => 0,
    };
    let text = definition.text();
    text.get(name..).unwrap_or(text).contains("mut ")
}

/// Whether a value with this type can have a `&mut` in it.
fn can_be_reference(ty: &Type) -> bool {
    let is_fine = |ty: &Type| ty.is_known() && ty.is_borrowed() == Some(false);
    !ty.with_parts().all(is_fine)
}

/// Where a struct of the project has the `size` of `page.size`.
fn field_definition(field: Code<'_>) -> Option<Code<'_>> {
    let Kind::Field { name, .. } = *field.kind() else {
        return None;
    };
    let name = field.text_of(name);
    let owners = field.full_names().into_iter();
    let mut parts = owners.flat_map(|full| {
        let owner = full.rsplit_once("::").map_or("", |(owner, _)| owner);
        let types = field.project().defined(owner).iter();
        types.flat_map(|&place| {
            let ty = Code { place, ..field };
            match ty.kind() {
                Kind::TypeDef { parts, .. } => parts.iter().map(|&part| ty.at(part)).collect(),
                _ => Vec::new(),
            }
        })
    });
    parts.find(|part| part.name() == name)
}

/// Where a value comes from.
struct Given<'a> {
    /// Whether that is a `&mut`, as far as we know without `from`.
    can: Can,
    /// Patterns and values that it is also one for if they are, but not surer than this.
    from: Vec<(Code<'a>, Can)>,
}

impl<'a> Given<'a> {
    fn is(is_reference: bool) -> Self {
        Given {
            can: if is_reference { Can::Yes } else { Can::No },
            from: Vec::new(),
        }
    }

    fn by(from: impl IntoIterator<Item = Code<'a>>) -> Self {
        Given {
            can: Can::No,
            from: from.into_iter().map(|from| (from, Can::Yes)).collect(),
        }
    }

    /// What a function that nobody knows makes of all that it gets. If something in there is a
    /// `&mut`, it can give a part of that.
    fn by_all(call: Code<'a>) -> Self {
        // A `mut pages` is a `&mut` for `pages.next_page()`.
        let owner = call.receiver().map(start);
        let is_mut = owner.is_some_and(|owner| created(owner).any(is_mut));
        let from = call.args().into_iter().chain(owner);
        Given {
            can: if is_mut { Can::Maybe } else { Can::No },
            from: from.map(|from| (from, Can::Maybe)).collect(),
        }
    }

    /// For a pattern or a value.
    fn of(code: Code<'a>) -> Self {
        match *code.kind() {
            Kind::Binding { .. } => code.creator().map_or(Given::is(false), Given::by_creator),
            Kind::Borrow { mutable, .. } => Given::is(mutable),
            Kind::Path { .. } => Given::by(created(code)),
            Kind::Field { .. } => Given::is(field_definition(code).is_some_and(has_mut)),
            Kind::OrReturn { value } | Kind::Await { value } => Given::by([code.at(value)]),
            Kind::Block { .. } | Kind::If { .. } | Kind::Match { .. } => {
                let values = code.source().tree.last_values(code.place.node).into_iter();
                let values = values.filter(|&value| value != code.place.node);
                Given::by(values.map(|value| code.at(value)))
            }
            Kind::List {
                items: ref parts, ..
            }
            | Kind::Other {
                children: ref parts,
                ..
            } => Given::by(parts.iter().map(|&part| code.at(part))),
            Kind::Call { .. } | Kind::MethodCall { .. } => Given::by_call(code),
            _ => Given::is(false),
        }
    }

    /// For a `let`, an input, a loop or an arm.
    fn by_creator(by: Code<'a>) -> Self {
        match *by.kind() {
            Kind::Param { ty: Some(_), .. } => Given::is(has_mut(by)),
            Kind::Param { .. } if has_mut(by) => Given::is(true),
            Kind::Param { .. } => Given::by_closure(by),
            Kind::Let { ty: Some(_), .. } => {
                let end = by
                    .value()
                    .map_or(by.range().end, |value| value.range().start);
                let ty = &by.source().tree.source()[by.pattern().range().end..end];
                Given::is(ty.contains("mut "))
            }
            Kind::For { over, .. } => Given::by([by.at(over)]),
            Kind::Arm { .. } => match by.parent().map(|parent| (parent, parent.kind())) {
                Some((parent, Kind::Match { on, .. })) => Given::by([parent.at(*on)]),
                _ => Given::is(false),
            },
            _ => Given::by(by.value()),
        }
    }

    /// For the input of a closure.
    fn by_closure(input: Code<'a>) -> Self {
        let call = input.parent().and_then(Code::parent);
        let Some(call) = call.filter(|call| call.is_call()) else {
            return Given::is(false);
        };
        // `rows.iter_mut().for_each(|row| ..)`
        let gets_each = matches!(
            call.name(),
            "all"
                | "and_then"
                | "any"
                | "filter"
                | "filter_map"
                | "find"
                | "find_map"
                | "flat_map"
                | "for_each"
                | "inspect"
                | "is_none_or"
                | "is_ok_and"
                | "is_some_and"
                | "map"
                | "map_or"
                | "map_or_else"
                | "map_while"
                | "position"
                | "skip_while"
                | "take_while"
                | "try_for_each"
        );
        match call.receiver().filter(|_| gets_each) {
            Some(receiver) => Given::by([receiver]),
            None => Given::by_all(call),
        }
    }

    fn by_call(call: Code<'a>) -> Self {
        let name = call.name();
        let targets = targets_of(call);
        if is_clear(&targets) {
            let mut functions = targets.functions.iter();
            return Given::is(functions.any(|&place| Code { place, ..call }.returns_mutable()));
        }
        let args = call.args();
        let Some(receiver) = call.receiver() else {
            // `Some(page)`, `Box::new(page)` and `Pin::new(&mut page)`
            let is_around = call.is_for_good().is_some() || name == "new";
            return match is_around && args.len() == 1 {
                true => Given::by(args),
                false => Given::by_all(call),
            };
        };
        let has_mut = name.split('_').any(|word| word == "mut");
        let is_item = ["get_or_insert", "or_default", "or_insert"];
        if has_mut || is_item.iter().any(|start| name.starts_with(start)) {
            return Given::is(true);
        }
        if name.starts_with("as_") {
            return Given::is(false);
        }
        if keeps_items(name) || name == "into_iter" {
            return Given::by([receiver]);
        }
        // `list.pop()` gives an item and no reference, and `list.first()` gives a `&`.
        match can_change_by_name(name) || only_looks_at(None, name) {
            true => Given::is(false),
            false => Given::by_all(call),
        }
    }
}

/// Whether the variable from this pattern can be a `&mut`, by what somebody made it from.
fn made_from_reference(binding: Code<'_>) -> Can {
    let mut found = Can::No;
    let mut seen = HashSet::new();
    let mut todo = vec![(binding, Can::Yes)];
    while let Some((code, most)) = todo.pop() {
        if found >= most || !seen.insert((code, most)) {
            continue;
        }
        if seen.len() > MAX_VALUES {
            return Can::Maybe;
        }
        let given = Given::of(code);
        found = found.max(given.can.min(most));
        let from = given.from.into_iter();
        todo.extend(from.map(|(from, can)| (from, can.min(most))));
    }
    found
}
