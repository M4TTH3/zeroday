//! Whether a value can be another one between two places of a function.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use zeroday_ast::{Kind, NodeId, Order, Values};

use super::Sign;
use super::value::{Name, Part, Value, has_sign};
use crate::Code;
use crate::maximums::{By, Changes, Effect, Length, list_of_length};

/// The name of a variable, and the code that creates it.
pub(crate) type Variable = (String, Option<NodeId>);

/// A place where a variable or a part of it can get another value.
#[derive(Clone, Debug)]
pub(crate) struct Change {
    /// What comes after the variable, such as `count`.
    field: Vec<String>,
    pub at: NodeId,
    effect: Effect,
    /// How many items a list has after that.
    length: Length,
}

/// Whether a function changes a variable, or something in it or behind it.
#[derive(Clone, Copy, Default)]
pub(crate) struct IsChanged {
    pub surely: bool,
    /// Something gets it that nobody knows.
    pub maybe: bool,
}

impl IsChanged {
    /// For a variable without a `mut`.
    pub(super) fn of(changes: &[Change], function: Code) -> Self {
        // `let ok; ok = check();`
        let is_first = |change: &&Change| match *function.at(change.at).kind() {
            Kind::Assign { target, .. } => {
                matches!(function.at(target).kind(), Kind::Path { .. })
            }
            _ => false,
        };
        let changes: Vec<&Change> = changes.iter().filter(|change| !is_first(change)).collect();
        let is_unsure = |change: &&Change| matches!(change.effect, Effect::Unsure(_));
        IsChanged {
            surely: !changes.iter().all(is_unsure),
            maybe: changes.iter().any(is_unsure),
        }
    }
}

impl Change {
    /// Whether it makes a number smaller, or at least looks like that.
    pub fn is_smaller(&self) -> bool {
        self.effect == Effect::Smaller
    }
}

/// A change that does no harm to what is known about a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Harmless {
    Nothing,
    /// A number that is written in the code, as after `count = 3`. That is not below zero.
    Written,
    /// It gets smaller. If not `surely`, it can also start again at the largest number, as after
    /// `count -= 1`.
    Smaller {
        surely: bool,
    },
    /// It gets larger. If not `surely`, it can also start again at zero.
    Larger {
        surely: bool,
    },
}

/// What a value is after a change of it, or of something around it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum After {
    Same,
    Other,
    /// Something that is harmless for some. With `surely`, it is never the other way around.
    Known(Harmless),
}

/// Everything that a function changes.
#[derive(Debug, Default)]
pub(crate) struct ChangedIn {
    changes: HashMap<Variable, Vec<Change>>,
    /// The variables that somebody compares without a `*`. So they are no `&mut`.
    plain: HashSet<Variable>,
    /// The changes that surely make a number smaller. Somebody has to find them before
    /// [`Harmless::Smaller`] can be sure.
    pub smaller: OnceLock<HashSet<NodeId>>,
    /// What harms each value.
    harmful: Mutex<HashMap<(Name, Harmless), Arc<Harmful>>>,
}

/// The name of a variable, and what creates it.
pub(super) fn variable(code: Code) -> Variable {
    let created_by = code.created_by().map(|code| code.place.node);
    (code.text().to_owned(), created_by)
}

impl ChangedIn {
    pub fn of<'a>(function: Code<'a>, changes: &Changes<'a>) -> Self {
        let mut found = ChangedIn::default();
        for (owner, places) in changes.in_function(function) {
            let part = Part::of(&owner);
            let changes = places.into_iter().map(|(code, effect)| Change {
                field: part.field.clone(),
                at: code.place.node,
                effect,
                length: Length::after(code, effect),
            });
            let all = found.changes.entry(part.variable).or_default();
            all.extend(changes);
        }
        if !found.changes.is_empty() {
            found.plain = compared_as_they_are(function);
        }
        found
    }

    pub fn all(&self) -> impl Iterator<Item = &Change> {
        self.changes.values().flatten()
    }

    /// Every change at a `wanted` place that is not only a guess, from top to bottom.
    pub fn sure<'a>(
        &self,
        function: Code<'a>,
        wanted: impl Fn(Code<'a>) -> bool,
    ) -> Vec<ChangeOf<'a>> {
        let mut found = Vec::new();
        for ((name, created_by), all) in &self.changes {
            // For a `static`, nobody knows what else changes it.
            if created_by.is_none() {
                continue;
            }
            let sure = all
                .iter()
                .filter(|change| !matches!(change.effect, Effect::Unsure(_)));
            let places = sure.map(|change| (function.at(change.at), &change.field));
            let places = places.filter(|&(at, _)| wanted(at));
            found.extend(places.filter_map(|(at, field)| ChangeOf::new(at, name, field)));
        }
        found.sort_by_key(|change| (change.at.end_in_text(), change.target.end_in_text()));
        found
    }

    pub fn of_variable(&self, variable: &Variable) -> &[Change] {
        self.changes.get(variable).map_or(&[], Vec::as_slice)
    }

    /// The changes of a value that can do harm. `function` is where these are the changes of.
    pub fn harmful(&self, function: Code, name: &Name, harmless: Harmless) -> Arc<Harmful> {
        let lock = || self.harmful.lock().unwrap_or_else(PoisonError::into_inner);
        // `rows[0]` and `rows[1]` have the same changes, and some code has thousands of these.
        let key = (name.with_any_index(), harmless);
        if let Some(known) = lock().get(&key) {
            return Arc::clone(known);
        }
        let own = name.own.iter().map(|part| (part, true));
        let owners = own.chain(name.others.iter().map(|part| (part, false)));
        let harmful = owners.flat_map(|(part, is_own)| {
            let all = self.of_variable(&part.variable).iter();
            all.filter(move |change| match self.after(change, part) {
                After::Same => false,
                After::Known(known) if is_own => !does_no_harm(known, harmless),
                After::Other | After::Known(_) => true,
            })
        });
        let at = harmful.map(|change| change.at).collect();
        let found = Arc::new(Harmful::new(function, at));
        lock().insert(key, Arc::clone(&found));
        found
    }

    /// What a value is after a change of a part of the same variable.
    fn after(&self, change: &Change, value: &Part) -> After {
        // `0` and `i` can be the same.
        let is_index = |part: &str| part.starts_with('[');
        let is_same = |(changed, value): &(&String, &String)| {
            changed == value || is_index(changed) && is_index(value)
        };
        let both = change.field.iter().zip(&value.field);
        let same = both.take_while(is_same).count();
        let is_list = list_of_length(&value.field) == Some(same);
        match (change.field.get(same), value.field.get(same)) {
            // `list[0] = 1` does not change `list.len()`.
            (Some(changed), Some(_)) if is_list && is_index(changed) => After::Same,
            // A method can look at any field.
            (Some(_), Some(value)) if !value.ends_with(')') => After::Same,
            (None, Some(_)) if is_list => match change.length {
                Length::Same => After::Same,
                Length::Smaller => After::Known(Harmless::Smaller { surely: true }),
                Length::Larger => After::Known(Harmless::Larger { surely: true }),
                Length::Other => After::Other,
            },
            (None, None) => match change.effect {
                Effect::Unsure(By::Value)
                    if value.field.is_empty() && self.plain.contains(&value.variable) =>
                {
                    After::Same
                }
                Effect::Written => After::Known(Harmless::Written),
                Effect::Smaller => {
                    let smaller = self.smaller.get();
                    let surely = smaller.is_some_and(|smaller| smaller.contains(&change.at));
                    After::Known(Harmless::Smaller { surely })
                }
                Effect::Larger => After::Known(Harmless::Larger { surely: false }),
                Effect::Inside | Effect::Other | Effect::Unsure(_) => After::Other,
            },
            _ => After::Other,
        }
    }
}

/// Whether a change does no harm if we only have to know about `harmless` ones.
fn does_no_harm(change: Harmless, harmless: Harmless) -> bool {
    match (change, harmless) {
        (Harmless::Smaller { surely }, Harmless::Smaller { surely: needed })
        | (Harmless::Larger { surely }, Harmless::Larger { surely: needed }) => surely || !needed,
        _ => change == harmless,
    }
}

/// The variables in something like `count < 3`. Rust does not compare a `&mut` like that.
fn compared_as_they_are(function: Code) -> HashSet<Variable> {
    let mut found = HashSet::new();
    for code in function.inside() {
        if let Kind::Binary { op, left, right } = *code.kind()
            && Sign::of(code.text_of(op)).is_some()
        {
            let sides = [left, right].map(|side| code.at(side)).into_iter();
            let sides = sides.filter(|side| matches!(side.kind(), Kind::Path { .. }));
            found.extend(sides.map(variable));
        }
    }
    found
}

/// A place that changes a variable.
pub(crate) struct ChangeOf<'a> {
    pub at: Code<'a>,
    /// The variable or field in there, such as the `self.ok` in `self.ok = true`.
    pub target: Code<'a>,
}

impl<'a> ChangeOf<'a> {
    fn new(at: Code<'a>, name: &str, field: &[String]) -> Option<Self> {
        let is_name = |code: &Code| matches!(code.kind(), Kind::Path { .. }) && code.text() == name;
        let mut target = at.inside().find(is_name)?;
        for part in field {
            let around = target.parent();
            let is_it =
                |code: &Code| matches!(code.kind(), Kind::Field { .. }) && code.name() == part;
            match around.filter(is_it) {
                Some(field) => target = field,
                None => break,
            }
        }
        Some(ChangeOf { at, target })
    }
}

/// All places that can change one value.
#[derive(Debug, Default)]
pub(crate) struct Harmful {
    at: Vec<NodeId>,
    /// Where they start and end, sorted.
    spans: Vec<(u32, u32)>,
    /// The closures around them. A closure can run again after a change in it.
    closures: HashSet<NodeId>,
    /// Where it can be another value than before, in each function and closure.
    values: Mutex<HashMap<NodeId, Arc<Values>>>,
}

/// Two places in the same function or closure have the same value if this is the same for both.
pub(crate) type Version = (NodeId, usize);

impl Harmful {
    fn new(function: Code, at: Vec<NodeId>) -> Self {
        let tree = &function.source().tree;
        let is_root = |&node: &NodeId| Order::is_root(tree.kind(node));
        let around = at.iter().flat_map(|&change| tree.around(change));
        let spans = at.iter().map(|&at| tree.node(at).span);
        let mut spans: Vec<(u32, u32)> = spans.map(|span| (span.start, span.end)).collect();
        spans.sort_unstable();
        Harmful {
            closures: around.filter(is_root).collect(),
            spans,
            at,
            values: Mutex::default(),
        }
    }

    /// Whether nothing in the function changes the value.
    pub fn never(&self) -> bool {
        self.at.is_empty()
    }

    /// Which value it is in some code. `None` if nobody knows, or if the code is in a closure that
    /// changes the value. That can run again.
    pub fn version(&self, function: Code, step: &Step) -> Option<Version> {
        if step.closure.is_some_and(|one| self.closures.contains(&one)) {
            return None;
        }
        let tree = &function.source().tree;
        let mut all = self.values.lock().unwrap_or_else(PoisonError::into_inner);
        let find = || Arc::new(step.order.values(tree, self.at.iter().copied()));
        let values = Arc::clone(all.entry(step.root).or_insert_with(find));
        drop(all);
        let version = values.version(&step.order, tree, step.node)?;
        Some((step.root, version))
    }

    /// Whether the value is surely the same in some code as it was in `since`. Every way to that
    /// code has to go through `since`.
    pub fn is_same(&self, function: Code, since: &Step, steps: &[Step]) -> bool {
        if self.never() {
            return true;
        }
        let step = steps.iter().find(|step| step.root == since.root);
        let version = step.and_then(|step| self.version(function, step));
        version.is_some() && version == self.version(function, since)
    }

    /// Whether one of the changes is in some code.
    pub fn is_inside(&self, code: Code) -> bool {
        let span = code.span();
        let first = self.spans.partition_point(|&(start, _)| start < span.start);
        let next = self.spans.get(first);
        next.is_some_and(|&(start, end)| start < span.end && end <= span.end)
    }
}

/// The function or closure around some code, and where the code is in it.
#[derive(Clone, Debug)]
pub(crate) struct Step {
    pub order: Arc<Order>,
    pub root: NodeId,
    pub node: NodeId,
    /// The closure that the code is in, if that is not `root` itself.
    closure: Option<NodeId>,
}

/// Every function and closure around some code. It starts with the inner one. For a function, this
/// is where it starts.
pub(crate) fn steps_to(code: Code<'_>) -> Vec<Step> {
    if matches!(code.kind(), Kind::Function { .. }) {
        let node = code.place.node;
        return vec![Step {
            order: code.order_of(node),
            root: node,
            node,
            closure: None,
        }];
    }
    let mut closure = None;
    let steps = code.orders_around().map(|(order, root, node)| Step {
        order,
        root,
        node,
        closure: closure.replace(root),
    });
    steps.collect()
}

/// Something that is known since some code ran, and what must not change after that.
pub(super) struct Since<'v> {
    pub node: NodeId,
    /// The comparison. If it changes the value itself, nobody knows which one it saw. `None` if that
    /// does no harm, as for the `list.pop()` in `count < list.pop()`.
    pub code: Option<NodeId>,
    pub value: &'v Value,
    /// `count < MAX` is still so after something made `count` smaller.
    pub sign: Sign,
}

/// What is needed to say if something changed.
#[derive(Clone, Copy)]
pub(super) struct ChangedBy<'c, 'a> {
    pub function: Code<'a>,
    pub changed: &'c ChangedIn,
    /// Whether each change counts, also one that makes a number smaller.
    pub counts_all: bool,
}

impl ChangedBy<'_, '_> {
    /// Whether nothing in the function changes a value.
    pub fn never(&self, value: &Value) -> bool {
        let mut names = value.names.iter();
        names.all(|name| self.harmful(name, Harmless::Nothing).never())
    }

    /// Whether a value is surely still the same, or still on the same side of the other one.
    pub fn is_same(&self, since: &Since, steps: &[Step]) -> bool {
        let harmless = match since.sign {
            // In `MAX - count` it is the other way around.
            _ if self.counts_all || !since.value.is_name() => Harmless::Nothing,
            Sign::Less | Sign::AtMost => Harmless::Smaller { surely: true },
            Sign::AtLeast | Sign::More => Harmless::Larger { surely: true },
            Sign::Equal | Sign::NotEqual => Harmless::Nothing,
        };
        let mut names = since.value.names.iter();
        let mut first = None;
        names.all(|name| {
            let harmful = self.harmful(name, harmless);
            if harmful.never() {
                return true;
            }
            let first = first.get_or_insert_with(|| steps_to(self.function.at(since.node)));
            let is_inside = |code| harmful.is_inside(self.function.at(code));
            let first = first.first();
            first.is_some_and(|first| harmful.is_same(self.function, first, steps))
                && !since.code.is_some_and(is_inside)
        })
    }

    fn harmful(&self, name: &Name, harmless: Harmless) -> Arc<Harmful> {
        self.changed.harmful(self.function, name, harmless)
    }
}

/// How something makes a number smaller, if it is sure.
pub(crate) enum Smaller<'a> {
    Always,
    /// Only if the first one is not less than the second one. Below zero, a release build starts
    /// again at the largest number.
    IfNotLess(Code<'a>, Code<'a>),
    Never,
}

impl<'a> Smaller<'a> {
    /// For an assignment such as `count -= 1` or `count = count.min(left)`.
    pub fn of(assign: Code<'a>) -> Self {
        let Some((op, target, value)) = change_of(assign) else {
            return Smaller::Never;
        };
        let sign = has_sign(target);
        let (is_signed, is_unsigned) = (sign == Some(true), sign == Some(false));
        match op {
            "min" => Smaller::Always,
            "-" | "saturating_sub" if value.number() == Some(0) => Smaller::Always,
            "-" | "saturating_sub" if is_signed && value.number().is_some() => Smaller::Always,
            // `other` can be less than zero.
            "-" if is_signed => Smaller::Never,
            "-" if is_unsigned || value.number().is_some() => Smaller::IfNotLess(target, value),
            // `-5 / 10` is more than `-5`.
            "/" | "%" | ">>" | "&" | "saturating_sub" if is_unsigned => Smaller::Always,
            _ => Smaller::Never,
        }
    }
}

/// What an assignment does with the old value, as `/`, `count` and `2` for `count /= 2` and
/// `count = count / 2`. With `count = count.saturating_sub(1)`, that is `saturating_sub`.
fn change_of<'a>(assign: Code<'a>) -> Option<(&'a str, Code<'a>, Code<'a>)> {
    let Kind::Assign { target, op, value } = *assign.kind() else {
        return None;
    };
    let [target, value] = [target, value].map(|side| assign.at(side));
    if let Some(op) = op {
        return Some((assign.text_of(op).strip_suffix('=')?, target, value));
    }
    let (op, old, by) = match *value.kind() {
        // `0 - 1` starts again at the largest number, so `count = count - 1` does not surely get
        // smaller. For `count -= 1`, see `Harmless::Smaller`.
        Kind::Binary { op, .. } if value.text_of(op) == "-" => return None,
        Kind::Binary { op, left, right } => (value.text_of(op), value.at(left), value.at(right)),
        Kind::MethodCall { .. } if matches!(value.name(), "min" | "saturating_sub") => {
            (value.name(), value.receiver()?, value.arg(0)?)
        }
        _ => return None,
    };
    // One of the project can do anything.
    let is_known = || value.sure_targets().is_empty();
    (Value::of(old) == Value::of(target) && is_known()).then_some((op, target, by))
}
