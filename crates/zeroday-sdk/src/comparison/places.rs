//! Where a function uses the same variable or field again.

use std::collections::HashMap;

use zeroday_ast::{Kind, NodeId};

use super::changed::ChangeOf;
use crate::Code;

/// The fields and stores of a function, so that nobody has to read all of it for each question.
#[derive(Debug, Default)]
pub(crate) struct Places {
    /// The fields and paths, by their last name.
    named: HashMap<String, Vec<NodeId>>,
    /// The calls that put something into what they are called on.
    stores: Vec<NodeId>,
}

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
                | "fetch_and"
                | "fetch_or"
                | "insert"
                | "push"
                | "push_back"
                | "push_front"
                | "replace"
                | "set"
                | "store"
                | "swap"
        );
        let is_method = matches!(self.kind(), Kind::MethodCall { .. });
        self.receiver().filter(|_| is_method && stores)
    }

    /// Every use of the `ok` in `ok = x`, or of the `self.ok` in `self.ok = x`. For the
    /// `*self.ok.lock().unwrap()` in `*self.ok.lock().unwrap() = x`, that is `self.ok` too.
    pub(crate) fn uses_of_place(self) -> Vec<Code<'a>> {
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
        let uses = match at.kind() {
            Kind::Field { .. } => Vec::new(),
            _ => at.variable_uses(),
        };
        if !uses.is_empty() {
            return uses;
        }
        // A field, or a `static`.
        let Some(function) = at.function() else {
            return Vec::new();
        };
        let compared = function.compared();
        let places = compared.get().map(|all| all.places(function));
        let named = places.and_then(|places| places.named.get(at.name()));
        let named = named.into_iter().flatten().map(|&node| at.at(node));
        let same = named.filter(|&code| code != at && is_same(code, at));
        same.collect()
    }
}

/// Whether both are the same field or `static`.
fn is_same<'a>(one: Code<'a>, other: Code<'a>) -> bool {
    one.text() == other.text() || one.is_same_variable(other)
}
