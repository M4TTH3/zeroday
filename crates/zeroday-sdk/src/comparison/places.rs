//! Where a function uses the same variable or field again.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use zeroday_ast::{Kind, NodeId, Order, Waits, waits};

use super::changed::ChangeOf;
use crate::Code;

/// The fields and stores of a function, so that nobody has to read all of it for each question.
#[derive(Debug, Default)]
pub(crate) struct Places {
    /// The fields and paths, by their last name.
    named: HashMap<String, Vec<NodeId>>,
    /// The calls that put something into what they are called on.
    stores: Vec<NodeId>,
    changes: OnceLock<Vec<Changed>>,
    asked: Mutex<HashMap<(usize, NodeId), AskedCodes>>,
}

/// A place that changes a variable or a field, see [`ChangeOf`].
#[derive(Debug)]
pub(crate) struct Changed {
    pub at: NodeId,
    pub target: NodeId,
    /// The number of the variable or field in this function.
    pub number: usize,
}

/// The code that asks for a value. `None` if there is too much to follow.
type AskedCodes = Arc<Option<Vec<NodeId>>>;

impl Places {
    pub fn of(function: Code) -> Self {
        let mut places = Places::default();
        for code in function.inside() {
            let node = code.place.node;
            if matches!(code.kind(), Kind::Field { .. } | Kind::Path { .. }) {
                let name = code.name().to_owned();
                places.named.entry(name).or_default().push(node);
            } else if code.stores_in().is_some() {
                places.stores.push(node);
            }
        }
        places
    }

    /// Everything that surely changes, from top to bottom. A function can have a hundred checks, and
    /// each of them wants to know this.
    pub fn changes(&self, function: Code) -> &[Changed] {
        self.changes.get_or_init(|| {
            let mut numbers = HashMap::new();
            let mut changes = function.changes_inside(|_| true);
            changes.sort_by_key(|change| change.at.end_in_text());
            let changes = changes.into_iter();
            let changes = changes.map(|ChangeOf { at, target }| {
                // Another variable can have the same name.
                let created_by = target.created_by().map(|code| code.place.node);
                let new = numbers.len();
                let number = numbers.entry((target.text(), created_by)).or_insert(new);
                Changed {
                    at: at.place.node,
                    target: target.place.node,
                    number: *number,
                }
            });
            changes.collect()
        })
    }

    /// What asks for the value of a variable or field in `root`, which is a function or a closure.
    /// Only the first check in there has to `find` it.
    pub fn asked(
        &self,
        changed: &Changed,
        root: Code,
        find: impl FnOnce() -> Option<Vec<NodeId>>,
    ) -> AskedCodes {
        let place = (changed.number, root.place.node);
        let known = || self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(asked) = known().get(&place) {
            return Arc::clone(asked);
        }
        let asked = Arc::new(find());
        known().insert(place, Arc::clone(&asked));
        asked
    }

    /// Every store at a `wanted` place.
    pub fn stores<'a>(
        &self,
        function: Code<'a>,
        wanted: impl Fn(Code<'a>) -> bool,
    ) -> impl Iterator<Item = ChangeOf<'a>> {
        let calls = self.stores.iter().map(move |&node| function.at(node));
        let calls = calls.filter(move |&call| wanted(call));
        calls
            .filter_map(|at| Some(at).zip(at.stores_in()))
            .map(|(at, target)| ChangeOf { at, target })
    }
}

impl<'a> Code<'a> {
    /// What a method puts its input into, such as the `all` in `all.push(ok)` and the `flag` in
    /// `flag.store(ok, order)`. It only goes by the name of the method.
    pub(crate) fn stores_in(self) -> Option<Code<'a>> {
        let stores = matches!(
            self.name(),
            "append"
                | "extend"
                | "compare_exchange"
                | "compare_exchange_weak"
                | "fetch_add"
                | "fetch_and"
                | "fetch_max"
                | "fetch_min"
                | "fetch_or"
                | "fetch_sub"
                | "fetch_xor"
                | "get_or_insert"
                | "insert"
                | "or_insert"
                | "push"
                | "push_back"
                | "push_front"
                | "replace"
                | "send_replace"
                | "set"
                | "store"
                | "swap"
        );
        let is_method = matches!(self.kind(), Kind::MethodCall { .. });
        self.receiver().filter(|_| is_method && stores)
    }

    /// Everything that a call can put one of its inputs into, if nobody knows what it does: what a
    /// `push` is called on, the tasks in `tasks.spawn(x)`, and the `ok` in `replace(&mut ok, x)`.
    pub(crate) fn can_keep(self, input: Code<'a>) -> Vec<Code<'a>> {
        if self.receiver() == Some(input) {
            return Vec::new();
        }
        let tasks = self
            .receiver()
            .filter(|_| waits(self.name()) == Some(Waits::InTask));
        let others = self.args().into_iter().filter(|&other| other != input);
        let changed = others.filter_map(|other| match *other.kind() {
            Kind::Borrow {
                mutable: true,
                value,
            } => Some(other.at(value)),
            _ => None,
        });
        self.stores_in()
            .or(tasks)
            .into_iter()
            .chain(changed)
            .collect()
    }

    /// Every use of the `ok` in `ok = x`, or of the `self.ok` in `self.ok = x`. For the
    /// `*self.ok.lock().unwrap()` in `*self.ok.lock().unwrap() = x`, that is `self.ok` too.
    pub(crate) fn uses_of_place(self) -> Vec<Code<'a>> {
        self.few_uses_of_place(usize::MAX).unwrap_or_default()
    }

    /// The same, or `None` if there can be more than `most`. If thousands of calls put something into
    /// one list, nobody wants to look at all of them for each call.
    pub(crate) fn few_uses_of_place(self, most: usize) -> Option<Vec<Code<'a>>> {
        let at = self.place_inside();
        let uses = match at.kind() {
            Kind::Field { .. } => Vec::new(),
            _ => at.few_variable_uses(most)?,
        };
        if !uses.is_empty() {
            return Some(uses);
        }
        // A field, or a `static`.
        let Some(function) = at.function() else {
            return Some(Vec::new());
        };
        let compared = function.compared();
        let places = compared.get().map(|all| all.places(function));
        let named = places.and_then(|places| places.named.get(at.name()));
        let named = named.map_or(&[][..], Vec::as_slice);
        if named.len() > most {
            return None;
        }
        let named = named.iter().map(|&node| at.at(node));
        let same = named.filter(|&code| code != at && is_same(code, at));
        Some(same.collect())
    }

    /// The `x.state` and the `x` for an `x.state.ok`.
    pub(crate) fn owners(self) -> impl Iterator<Item = Code<'a>> {
        let owner = |code: Code<'a>| match *code.kind() {
            Kind::Field { of, .. } => Some(code.at(of).place_inside()),
            _ => None,
        };
        std::iter::successors(owner(self.place_inside()), move |&code| owner(code))
    }

    /// The uses of the owner of a field that are about all of it, and not only about another field.
    /// After `x.ok = value`, an `x.is_bad()` can look at that.
    pub(crate) fn uses_as_owner(self) -> Vec<Code<'a>> {
        let is_field = |code: Code| matches!(code.kind(), Kind::Field { .. });
        let mut uses = self.uses_of_place();
        uses.retain(|code| !code.parent().is_some_and(is_field));
        uses
    }

    /// Whether something about all of the owners can run after some code.
    pub(crate) fn has_owner_uses_after(self, by: Code<'a>) -> bool {
        let uses: Vec<Code> = self.owners().flat_map(Code::uses_as_owner).collect();
        !uses.is_empty() && {
            let after = by.nodes_after();
            uses.into_iter().any(|code| code.can_run_after(by, &after))
        }
    }

    /// The numbers of all code that can run after this in the same function.
    pub(crate) fn nodes_after(self) -> HashSet<NodeId> {
        let after = self.code_after(|_| false).into_iter();
        after.map(|code| code.place.node).collect()
    }

    /// Whether this can run after some other code, with the numbers of what comes after that one.
    /// What is in another function or closure can run at any time.
    pub(crate) fn can_run_after(self, by: Code<'a>, after: &HashSet<NodeId>) -> bool {
        let root = |code: Code<'a>| code.around().find(|code| Order::is_root(code.kind()));
        after.contains(&self.place.node) || root(self) != root(by)
    }

    /// The `self.ok` in `*self.ok.lock().unwrap()`.
    fn place_inside(self) -> Code<'a> {
        let mut at = self;
        while let Some(inside) = match *at.kind() {
            Kind::Unary { value, .. }
            | Kind::Borrow { value, .. }
            | Kind::OrReturn { value }
            | Kind::Await { value } => Some(value),
            Kind::Index { of, .. } => Some(of),
            Kind::MethodCall { receiver, .. } => Some(receiver),
            _ => None,
        } {
            at = at.at(inside);
        }
        at
    }

    /// Where the variables of this code are used, or `None` if there can be more than `most` places.
    pub(crate) fn few_variable_uses(self, most: usize) -> Option<Vec<Code<'a>>> {
        let names = &self.source().names;
        let variables = self.variables().into_iter();
        let count: usize = variables.map(|one| names.uses_of(one).len()).sum();
        (count <= most).then(|| self.variable_uses())
    }
}

/// Whether both are the same field or `static`.
fn is_same<'a>(one: Code<'a>, other: Code<'a>) -> bool {
    one.text() == other.text() || one.is_same_variable(other)
}
