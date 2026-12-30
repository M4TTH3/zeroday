//! What can run before and after some code.

use std::collections::BTreeMap;
use std::sync::Arc;

use zeroday_ast::{After, ExitKind, NodeId, Order, Place, while_alive};

use crate::{Code, Kind};

/// Where a function can end.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Exit<'a> {
    /// The code that ends it: a `return`, a `x?`, a macro such as `bail!`, or the last value. A
    /// `match` at the end has one exit for each branch. Without a last value, it is the whole
    /// body.
    pub code: Code<'a>,
    /// How it ends.
    pub kind: ExitKind,
}

/// These go by what runs, and not by the text as [`Code::is_written_before`] does. They know
/// loops, branches, `return` and `?`, but not what is in a variable, so they also give ways that
/// no real run takes. A closure or an `async` block has an order of its own, and is only one
/// piece of code for what is around it, because it can run later or never.
///
/// Names and types do not run, so they are not in the lists. Look for a call with
/// [`Code::is_call_to`].
impl<'a> Code<'a> {
    /// Whether this is a call, a method call or a macro with this name. See [`Code::is_named`].
    ///
    /// ```
    /// use zeroday_sdk::Code;
    ///
    /// fn is_check(code: Code) -> bool {
    ///     code.is_call_to("crate::check")
    /// }
    /// ```
    pub fn is_call_to(self, name: &str) -> bool {
        self.is_any_call() && self.is_named(name)
    }

    pub(crate) fn is_any_call(self) -> bool {
        matches!(
            self.kind(),
            Kind::Call { .. } | Kind::MethodCall { .. } | Kind::Macro { .. }
        )
    }

    /// Everything that can run after this in the same function, until `stop` says yes. That code
    /// is not in the list. For a function or closure, it starts at the top of it.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx};
    ///
    /// /// What can still run after `close`, up to the next `open`.
    /// fn after_close<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let close = cx.calls("crate::close");
    ///     let is_open = |code: Code| code.is_call_to("crate::open");
    ///     close.iter().flat_map(|close| close.code_after(is_open)).collect()
    /// }
    /// ```
    pub fn code_after(self, stop: impl Fn(Code<'a>) -> bool) -> Vec<Code<'a>> {
        self.after(&stop).0
    }

    /// Everything that can run before this in the same function, going back until `stop` says
    /// yes. That code is not in the list.
    pub fn code_before(self, stop: impl Fn(Code<'a>) -> bool) -> Vec<Code<'a>> {
        let stop = |node| stop(self.at(node));
        let before = self
            .order()
            .and_then(|(order, _)| order.before(&self.source().tree, self.place.node, &stop));
        before.map_or_else(Vec::new, |before| self.sorted(before.nodes))
    }

    /// Whether `wanted` says yes to something on every way that leads here, from the start of
    /// the function. Also yes for code that never runs, and never for a function itself.
    ///
    /// A check with `if` has to end the other way, or it does not count. For many calls,
    /// [`Code::without_before`] is faster.
    pub fn is_always_after(self, wanted: impl Fn(Code<'a>) -> bool) -> bool {
        let wanted = |node| wanted(self.at(node));
        let before = self
            .order()
            .and_then(|(order, _)| order.before(&self.source().tree, self.place.node, &wanted));
        before.is_some_and(|before| !before.from_start)
    }

    /// The ones of `all` that can run without a `wanted` before them in the same function.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx};
    ///
    /// /// Every `delete` that can run without a `check` before it.
    /// fn unchecked<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let is_check = |code: Code| code.is_call_to("crate::check");
    ///     Code::without_before(cx.calls("crate::delete"), is_check)
    /// }
    /// ```
    pub fn without_before(
        all: impl IntoIterator<Item = Code<'a>>,
        wanted: impl Fn(Code<'a>) -> bool,
    ) -> Vec<Code<'a>> {
        // One walk from the start of a function answers it for all code in there.
        let mut reached: BTreeMap<Place, After> = BTreeMap::new();
        let mut all: Vec<Code> = all.into_iter().collect();
        all.retain(|code| {
            let Some((order, root)) = code.order() else {
                return true;
            };
            let place = Place {
                node: root,
                ..code.place
            };
            let tree = &code.source().tree;
            let reached = reached.entry(place).or_insert_with(|| {
                let stop = |node| wanted(code.at(node));
                order.after(tree, root, &stop).unwrap_or_default()
            });
            order.piece_of(tree, code.place.node).is_none_or(|piece| {
                piece == root
                    || reached.nodes.binary_search(&piece).is_ok()
                    || reached.stops.binary_search(&piece).is_ok()
            })
        });
        all
    }

    /// Where the function can end after this, without a `wanted` in between. For a function or
    /// closure, it starts at the top of it. This finds what somebody forgot on one of the ways
    /// out.
    ///
    /// ```
    /// use zeroday_sdk::{Code, Exit, ExitKind, FileCx};
    ///
    /// /// Where a handler ends well, but wrote nothing into the log.
    /// fn silent<'a>(handler: Code<'a>) -> Vec<Exit<'a>> {
    ///     let mut exits = handler.exits_without(|code| code.is_call_to("crate::audit"));
    ///     exits.retain(|exit| matches!(exit.kind, ExitKind::End | ExitKind::Return));
    ///     exits
    /// }
    /// ```
    pub fn exits_without(self, wanted: impl Fn(Code<'a>) -> bool) -> Vec<Exit<'a>> {
        self.after(&wanted).1
    }

    /// Whether the code after this never runs, because this always ends with `return`, `break`,
    /// `bail!`, `panic!`, `exit(1)` or the like. This is for the block of an `if` that has to
    /// stop bad input.
    ///
    /// ```
    /// use zeroday_sdk::{Code, Kind};
    ///
    /// /// Whether this is something like `if bad { return; }`.
    /// fn stops(code: Code) -> bool {
    ///     matches!(*code.kind(), Kind::If { then, .. } if code.at(then).always_leaves())
    /// }
    /// ```
    pub fn always_leaves(self) -> bool {
        let order = self.order();
        order.is_some_and(|(order, root)| {
            root != self.place.node && !order.is_passed(&self.source().tree, self.place.node)
        })
    }

    /// Everything that can run while the value of this code is still there. For something like
    /// `state.lock().unwrap()`, that is all that runs with the lock.
    ///
    /// It knows that a value is gone after `drop(guard)`, or if it is given away in another way,
    /// at the end of the block with its variable, and without a variable at the end of the line.
    /// In `match x.lock().get() { .. }`, and also after `if let` and `for`, it stays until the end
    /// of all of it.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx, Kind};
    ///
    /// /// Every `.await` while a lock is held.
    /// fn waits_with_a_lock<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let locks = cx.method_calls("lock").into_iter();
    ///     let held = locks.flat_map(Code::code_while_alive);
    ///     held.filter(|code| matches!(code.kind(), Kind::Await { .. })).collect()
    /// }
    /// ```
    pub fn code_while_alive(self) -> Vec<Code<'a>> {
        let Some((order, root)) = self.order() else {
            return Vec::new();
        };
        self.sorted(while_alive(self.source(), &order, root, self.place.node))
    }

    fn after(self, stop: &dyn Fn(Code<'a>) -> bool) -> (Vec<Code<'a>>, Vec<Exit<'a>>) {
        let stop = |node| stop(self.at(node));
        let after = self
            .order()
            .and_then(|(order, _)| order.after(&self.source().tree, self.place.node, &stop));
        let after = after.unwrap_or_default();
        let exits = after.exits.into_iter();
        let mut exits: Vec<Exit> = exits
            .map(|(node, kind)| Exit {
                code: self.at(node),
                kind,
            })
            .collect();
        exits.sort_by_key(|exit| exit.code.end_in_text());
        (self.sorted(after.nodes), exits)
    }

    /// The order of the function that this is in, and that function. For a function or closure,
    /// this is its own.
    fn order(self) -> Option<(Arc<Order>, NodeId)> {
        let tree = &self.source().tree;
        let root = match Order::is_root(self.kind()) {
            true => self.place.node,
            false => Order::root_of(tree, self.place.node)?,
        };
        let place = Place {
            node: root,
            ..self.place
        };
        Some((self.sources.order_of(place), root))
    }

    fn sorted(self, nodes: Vec<NodeId>) -> Vec<Code<'a>> {
        let mut all: Vec<Code> = nodes.into_iter().map(|node| self.at(node)).collect();
        all.sort_by_key(|code| code.end_in_text());
        all
    }

    /// What is inside of something comes first, as it also runs first.
    fn end_in_text(self) -> (u32, std::cmp::Reverse<u32>) {
        let span = self.span();
        (span.end, std::cmp::Reverse(span.start))
    }
}
