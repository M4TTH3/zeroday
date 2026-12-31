//! Whether a value can be another one between a comparison and its use.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use zeroday_ast::{Kind, NodeId, Order, Values};

use super::Sign;
use super::value::{Name, Part, Value, has_sign};
use crate::Code;
use crate::maximums::{By, Changes, Effect};

/// What changes in a function, by the variable.
pub(crate) type ChangesIn = HashMap<Variable, Vec<Change>>;

/// The name of a variable, and the code that creates it.
pub(crate) type Variable = (String, Option<NodeId>);

/// A place where a variable or a part of it can get another value.
#[derive(Clone, Debug)]
pub(crate) struct Change {
    /// What comes after the variable, such as `count`.
    field: Vec<String>,
    pub at: NodeId,
    effect: Effect,
    /// Whether a list still has as many items as before.
    keeps_length: bool,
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

/// The name of a variable, and what creates it.
pub(super) fn variable(code: Code) -> Variable {
    let created_by = code.created_by().map(|code| code.place.node);
    (code.text().to_owned(), created_by)
}

/// Everything that a function changes.
pub(super) fn find(function: Code<'_>) -> ChangesIn {
    let mut found = ChangesIn::new();
    for (owner, places) in Changes::default().in_function(function).0 {
        let part = Part::of(&owner);
        let changes = places.into_iter().map(|(code, effect)| Change {
            field: part.field.clone(),
            at: code.place.node,
            effect,
            keeps_length: effect == Effect::Inside && keeps_length(code),
        });
        found.entry(part.variable).or_default().extend(changes);
    }
    found
}

/// A place that changes a variable.
pub(crate) struct ChangeOf<'a> {
    pub at: Code<'a>,
    /// The name of the variable, and the code that creates it.
    name: String,
    created_by: Code<'a>,
    /// The `ok` in `self.ok = true`.
    field: Option<String>,
}

impl<'a> ChangeOf<'a> {
    /// Where the function uses the variable, or the field of it that changes.
    pub fn uses(&self) -> Vec<Code<'a>> {
        let mut uses = self.created_by.variable_uses();
        uses.retain(|code| code.text() == self.name);
        let Some(name) = &self.field else {
            return uses;
        };
        let fields = uses.into_iter().filter_map(Code::parent);
        let is_it = |code: &Code| matches!(code.kind(), Kind::Field { .. }) && code.name() == name;
        fields.filter(is_it).collect()
    }
}

/// Every change at a `wanted` place that is not only a guess, from top to bottom.
pub(super) fn sure_changes<'a>(
    changes: &ChangesIn,
    function: Code<'a>,
    wanted: impl Fn(Code<'a>) -> bool,
) -> Vec<ChangeOf<'a>> {
    let mut found = Vec::new();
    for ((name, created_by), all) in changes {
        // For a `static`, nobody knows what else changes it.
        let Some(created_by) = *created_by else {
            continue;
        };
        for change in all {
            let at = function.at(change.at);
            if matches!(change.effect, Effect::Unsure(_)) || !wanted(at) {
                continue;
            }
            let field = change.field.first();
            let is_name = |part: &&String| !part.starts_with(['[', '.']);
            found.push(ChangeOf {
                at,
                name: name.clone(),
                created_by: function.at(created_by),
                field: field.filter(is_name).cloned(),
            });
        }
    }
    found.sort_by_key(|change| (change.at.end_in_text(), change.name.clone()));
    found
}

/// Whether a method only changes the items of a list, and not how many there are.
fn keeps_length(call: Code) -> bool {
    let name = call.name();
    let is_known = name.starts_with("sort")
        || matches!(
            name,
            "as_mut_slice"
                | "chunks_exact_mut"
                | "chunks_mut"
                | "clone_from_slice"
                | "copy_from_slice"
                | "copy_within"
                | "fill"
                | "first_mut"
                | "get_mut"
                | "iter_mut"
                | "last_mut"
                | "make_ascii_lowercase"
                | "make_ascii_uppercase"
                | "reverse"
                | "rotate_left"
                | "rotate_right"
                | "split_at_mut"
                | "swap"
                | "values_mut"
        );
    // `list.swap(&mut other)` takes all of the other one. What `lock.get_mut()` gives is the list.
    let count = call.args().len();
    let is_about_items = match name {
        "swap" => count == 2,
        "get_mut" => count == 1,
        _ => true,
    };
    is_known && is_about_items && call.sure_targets().is_empty()
}

/// Each change of a value, and whether it is about the value itself. For `rows[i].count`, that
/// is not so for a change of `rows` or `i`.
fn changes_of<'c>(
    name: &'c Name,
    changes: &'c ChangesIn,
) -> impl Iterator<Item = (&'c Change, bool)> {
    let own = name.own.iter().map(|part| (part, true));
    let owners = own.chain(name.others.iter().map(|part| (part, false)));
    owners.flat_map(move |(part, is_own)| {
        let all = changes.get(&part.variable).into_iter().flatten();
        let all = all.filter(move |change| touches(change, &part.field));
        all.map(move |change| (change, is_own))
    })
}

/// Whether a change of one part of a variable is also one of another part.
fn touches(change: &Change, value: &[String]) -> bool {
    // `0` and `i` can be the same.
    let is_index = |part: &str| part.starts_with('[');
    let is_same = |(changed, value): &(&String, &String)| {
        changed == value || is_index(changed) && is_index(value)
    };
    let same = change.field.iter().zip(value).take_while(is_same).count();
    match (change.field.get(same), value.get(same)) {
        // `list[0] = 1` does not change `list.len()`.
        (Some(changed), Some(value)) if value == ".len()" => !is_index(changed),
        (None, Some(value)) if value == ".len()" => !change.keeps_length,
        // A method can look at any field.
        (Some(_), Some(value)) => value.ends_with(')'),
        _ => true,
    }
}

/// All places that can change one value.
#[derive(Debug, Default)]
struct Harmful {
    at: Vec<NodeId>,
    /// Where they start and end, sorted.
    spans: Vec<(u32, u32)>,
    /// The closures around them. A closure can run again after a change in it.
    closures: HashSet<NodeId>,
    /// Where it can be another value than before, in each function and closure.
    values: Mutex<HashMap<NodeId, Arc<Values>>>,
}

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

    fn values_in(&self, step: &Step, code: Code) -> Arc<Values> {
        let mut all = self.values.lock().unwrap_or_else(PoisonError::into_inner);
        let find = || {
            let tree = &code.source().tree;
            Arc::new(step.order.values(tree, self.at.iter().copied()))
        };
        Arc::clone(all.entry(step.root).or_insert_with(find))
    }

    fn is_inside(&self, code: Code) -> bool {
        let span = code.span();
        let first = self.spans.partition_point(|&(start, _)| start < span.start);
        let next = self.spans.get(first);
        next.is_some_and(|&(start, end)| start < span.end && end <= span.end)
    }
}

/// The function or closure around some code, and where the code is in it.
pub(super) struct Step {
    pub order: Arc<Order>,
    pub root: NodeId,
    pub node: NodeId,
    /// The closure that the code is in, if that is not `root` itself.
    closure: Option<NodeId>,
}

/// Every function and closure around some code. It starts with the inner one.
pub(super) fn steps_to(code: Code<'_>) -> Vec<Step> {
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

/// The changes in one function, and which of them can harm a value.
#[derive(Debug, Default)]
pub(crate) struct Harm {
    /// By whether the value may get smaller.
    all: [Mutex<HashMap<Name, Arc<Harmful>>>; 2],
}

/// What is needed to say if something changed.
#[derive(Clone, Copy)]
pub(super) struct ChangedBy<'c, 'a> {
    pub function: Code<'a>,
    pub changes: &'c ChangesIn,
    pub harm: &'c Harm,
    /// The changes that surely make a number smaller. `None` as long as we want to find them.
    pub smaller: Option<&'c HashSet<NodeId>>,
    /// The variables that somebody compares without a `*`. So they are no `&mut`.
    pub plain: &'c HashSet<Variable>,
}

impl ChangedBy<'_, '_> {
    /// Whether nothing in the function changes a value.
    pub fn never(&self, value: &Value) -> bool {
        let mut names = value.names.iter();
        names.all(|name| self.harmful(name, false).at.is_empty())
    }

    /// Whether a value is surely still the same, or still below the other side.
    pub fn is_same(&self, since: &Since, steps: &[Step]) -> bool {
        let is_below = matches!(since.sign, Sign::Less | Sign::AtMost);
        // In `MAX - count` it is the other way around.
        let stays_below = is_below && since.value.is_name() && self.smaller.is_some();
        let mut names = since.value.names.iter();
        names.all(|name| {
            let harmful = self.harmful(name, stays_below);
            harmful.at.is_empty() || self.is_before(&harmful, since, steps)
        })
    }

    /// Whether all of these changes are before the comparison, or after its use.
    fn is_before(&self, harmful: &Harmful, since: &Since, steps: &[Step]) -> bool {
        let tree = &self.function.source().tree;
        let root = Order::root_of(tree, since.node);
        let Some(step) = steps.iter().find(|step| Some(step.root) == root) else {
            return false;
        };
        let is_in_closure = step
            .closure
            .is_some_and(|one| harmful.closures.contains(&one));
        let values = harmful.values_in(step, self.function);
        let is_inside = |code| harmful.is_inside(self.function.at(code));
        !is_in_closure
            && values.is_same(&step.order, tree, since.node, step.node)
            && !since.code.is_some_and(is_inside)
    }

    /// The changes of this value that count.
    fn harmful(&self, name: &Name, stays_below: bool) -> Arc<Harmful> {
        let all = &self.harm.all[usize::from(stays_below)];
        let lock = || all.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = lock().get(name) {
            return Arc::clone(known);
        }
        let own = name.own.as_ref();
        let is_plain =
            own.is_some_and(|own| own.field.is_empty() && self.plain.contains(&own.variable));
        let is_smaller = |at: &NodeId| self.smaller.is_some_and(|smaller| smaller.contains(at));
        let counts = |(change, is_own): &(&Change, bool)| match change.effect {
            Effect::Smaller => !(stays_below && *is_own && is_smaller(&change.at)),
            Effect::Unsure(By::Value) => !(is_plain && *is_own),
            _ => true,
        };
        let changes = changes_of(name, self.changes).filter(counts);
        let at = changes.map(|(change, _)| change.at).collect();
        let found = Arc::new(Harmful::new(self.function, at));
        lock().insert(name.clone(), Arc::clone(&found));
        found
    }
}

/// How something makes a number smaller, if it is sure.
pub(super) enum Smaller<'a> {
    Always,
    /// Only if the first one is not less than the second one. Below zero, a release build starts
    /// again at the largest number.
    IfNotLess(Code<'a>, Code<'a>),
    Never,
}

impl<'a> Smaller<'a> {
    /// For an assignment such as `count -= 1`.
    pub fn of(assign: Code<'a>) -> Self {
        let Kind::Assign {
            target,
            op: Some(op),
            value,
        } = *assign.kind()
        else {
            return Smaller::Never;
        };
        let [target, value] = [target, value].map(|side| assign.at(side));
        let sign = has_sign(target);
        let (is_signed, is_unsigned) = (sign == Some(true), sign == Some(false));
        match assign.text_of(op) {
            "-=" if value.number() == Some(0) => Smaller::Always,
            "-=" if is_signed && value.number().is_some() => Smaller::Always,
            // `other` can be less than zero.
            "-=" if is_signed => Smaller::Never,
            "-=" if is_unsigned || value.number().is_some() => Smaller::IfNotLess(target, value),
            // `-5 / 10` is more than `-5`.
            "/=" | "%=" | ">>=" | "&=" if is_unsigned => Smaller::Always,
            _ => Smaller::Never,
        }
    }
}
