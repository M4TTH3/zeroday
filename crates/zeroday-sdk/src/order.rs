//! What can run before and after some code.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use zeroday_ast::{After, Answer, ExitKind, NodeId, Order, Place, while_alive};

use crate::{Code, Kind};

/// Where a function can end.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Exit<'a> {
    /// The code that ends it: a `return`, a `x?`, a macro such as `bail!`, or the last value. A
    /// `match` at the end or after `return` has one exit for each branch. Without a last value, it
    /// is the whole body.
    pub code: Code<'a>,
    /// How it ends.
    pub kind: ExitKind,
}

/// Something that has to be so, or must not be so, for some code to run. See
/// [`Code::conditions`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Condition<'a> {
    /// What is asked. That is a condition such as `user.is_admin()`, or a part of one. It is the
    /// pattern for an arm of a `match` and for `matches!`, and all of `let Some(x) = y`,
    /// `check(x)?` and `assert_eq!(a, b)`.
    pub code: Code<'a>,
    /// What it is asked about. That is the `x` for an arm of `match x`, the `y` in
    /// `let Some(x) = y` and the `check(x)` in `check(x)?`. For others, it is the same as `code`.
    pub about: Code<'a>,
    /// Whether it has to be true, to fit or to go well. A `check(x)?` above only says that it
    /// went well, and not that it gave `true`.
    pub is: bool,
}

/// Questions about what runs, and not about the text as in [`Code::is_written_before`]:
///
/// - They know loops, branches, `return` and `?`. They do not know what is in a variable, so they
///   also give ways that no real run takes.
/// - A closure or an `async` block can run later or never. So for the code around it, it is only
///   one piece of code, and it has an order of its own.
/// - Code with a `#[cfg]` can be missing. Only with `#[cfg(unix)]` and `#[cfg(not(unix))]` right
///   after each other, one of them always runs.
/// - What is in a macro such as `debug!` or `defer!` may not run there, so that can be missing too.
///   They know the usual ones that always run it, such as `println!`, and that one of your own
///   macros can have a `return`.
/// - Names and types do not run, so they are not in the lists. Look for a call with
///   [`Code::is_call_to`].
impl<'a> Code<'a> {
    /// Whether this is a call, a method call or a macro with this name. Names work like in
    /// [`Code::is_named`]. Only a single name such as `lock` also fits every method called that,
    /// even if nobody knows the type, as in `make().lock()`.
    ///
    /// Most rules look for a check with this. So unlike [`Code::is_named`], it does not take for
    /// granted that a method of a library gives the same type again.
    ///
    /// ```
    /// use zeroday_sdk::Code;
    ///
    /// fn is_check(code: Code) -> bool {
    ///     code.is_call_to("crate::check")
    /// }
    /// ```
    ///
    /// # Panics
    ///
    /// If nothing can have this name.
    pub fn is_call_to(self, name: &str) -> bool {
        if !self.is_any_call() {
            return false;
        }
        self.run.check_name("is_call_to", name);
        let is_guess =
            || matches!(self.kind(), Kind::MethodCall { .. }) && self.full_names().is_empty();
        self.has_single_name(name) || self.is_named(name) && !is_guess()
    }

    /// Whether `name` is only one word, and what this calls is called that.
    pub(crate) fn has_single_name(self, name: &str) -> bool {
        let (name, only_macros) = match name.strip_suffix('!') {
            Some(name) => (name, true),
            None => (name, false),
        };
        self.name() == name && (!only_macros || matches!(self.kind(), Kind::Macro { .. }))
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
    /// the function. Also yes for code that never runs, and never for a function itself, or for
    /// code such as the value of a `const`.
    ///
    /// A closure or `async` block only runs after somebody made it. So in
    /// `check(); ids.iter().for_each(|id| delete(id))`, the check always runs before `delete`. In
    /// `let run = || delete(); check(); run();`, the answer is no, because the closure was there
    /// before the check.
    ///
    /// In `if a && check() { delete() }`, the check always runs before `delete`, but not with
    /// `||`. In `let ok = a && check(); if ok { delete() }`, nobody knows what `ok` is, so the
    /// answer is no.
    ///
    /// This is about what ran, and not about what it said. After `if !check() { log(); }`, the
    /// answer is yes, because the check ran. For many calls, [`Code::without_before`] is faster.
    pub fn is_always_after(self, wanted: impl Fn(Code<'a>) -> bool) -> bool {
        let wanted = |node| wanted(self.at(node));
        let tree = &self.source().tree;
        let mut orders = self.orders_around();
        orders.any(|(order, _, node)| order.is_always_after(tree, node, &wanted))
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
            let tree = &code.source().tree;
            !code.orders_around().any(|(order, root, node)| {
                let place = Place {
                    node: root,
                    ..code.place
                };
                let reached = reached.entry(place).or_insert_with(|| {
                    let stop = |node| wanted(code.at(node));
                    order.after(tree, root, &stop).unwrap_or_default()
                });
                order.piece_of(tree, node).is_some_and(|piece| {
                    piece != root
                        && reached.nodes.binary_search(&piece).is_err()
                        && reached.stops.binary_search(&piece).is_err()
                })
            })
        });
        all
    }

    /// Everything that decides whether this code runs, up to the function that it is in. It also
    /// knows an `if x { return; }` above, and an `assert!`, `x?` and `let .. else`.
    ///
    /// These are only the ones that have to be so each time. In `if a || b { x }`, that is
    /// `a || b`, but not `a`. In `if a && !b { x }`, it is `a`, and `b` with `is: false`. For a
    /// variable from a simple `let`, what its value says is in the list too. Nobody knows here if
    /// something changed between the question and the code.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx};
    ///
    /// /// Every `delete` that also runs for somebody who is no admin.
    /// fn open_to_all<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let is_for_admins = |code: &Code| {
    ///         let conditions = code.conditions();
    ///         conditions.iter().any(|one| one.is && one.about.name() == "is_admin")
    ///     };
    ///     let mut all = cx.calls("crate::delete");
    ///     all.retain(|delete| !is_for_admins(delete));
    ///     all
    /// }
    /// ```
    pub fn conditions(self) -> Vec<Condition<'a>> {
        /// How many variables to look into. Real code has a few.
        const MAX_VALUES: usize = 100;

        // The last one is the next to look at.
        let mut todo = Vec::new();
        let mut at = self;
        // A closure only runs if the code around it was there to make it.
        while !matches!(at.kind(), Kind::Function { .. })
            && let Some(root) = Order::root_of(&self.source().tree, at.place.node)
        {
            let answers = self.order_of(root);
            let answers = answers.answers_for(&self.source().tree, at.place.node);
            todo.extend(answers.into_iter().rev());
            at = self.at(root);
        }
        let mut seen = HashSet::new();
        let mut found = Vec::new();
        let mut values = 0;
        while let Some(answer) = todo.pop() {
            // A part can come up again and again, as in `let b = a && a; let c = b && b;`.
            if !seen.insert(answer) {
                continue;
            }
            let condition = Condition::new(self, answer);
            let value = condition.value().filter(|_| values < MAX_VALUES);
            // `match x { true => .. }` is the same as `if x`.
            if value.is_none() || condition.about == condition.code {
                found.push(condition);
            }
            if let Some((value, is)) = value {
                values += 1;
                todo.extend(value.answers_if(is).into_iter().rev());
            }
        }
        // If `x?` is false, that says more than that it went well.
        found.retain(|one| {
            let answer = Answer {
                question: one.code.place.node,
                is: false,
            };
            !one.is || !matches!(one.code.kind(), Kind::OrReturn { .. }) || !seen.contains(&answer)
        });
        found
    }

    /// What is known if this is true, or if it is false.
    fn answers_if(self, is: bool) -> Vec<Answer> {
        let node = self.place.node;
        match self.order() {
            Some((order, _)) => order.answers_if(&self.source().tree, node, is),
            None => vec![Answer { question: node, is }],
        }
    }

    /// The value of a variable that never changes.
    fn only_value(self) -> Option<Code<'a>> {
        let Kind::Path { .. } = self.kind() else {
            return None;
        };
        let Kind::Let {
            pattern,
            value: Some(value),
            ..
        } = *self.created_by()?.kind()
        else {
            return None;
        };
        let is_simple = matches!(
            self.at(pattern).kind(),
            Kind::Binding { mutable: false, .. }
        );
        is_simple.then(|| self.at(value))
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
    /// It follows the value into variables, patterns, closures and structs, and out of blocks.
    /// The value is gone:
    ///
    /// - at the end of the block with its variable, or where the variable gets another value
    /// - without a variable, at the end of the line. In `match x.lock().get() { .. }`, and also
    ///   after `if let` and `for`, that is the end of all of it.
    /// - where a function or method gets it, as in `drop(x)`, `list.push(x)` and
    ///   `spawn(async move { x.go() })`. With `send(x).await`, only after the `.await`.
    /// - with one of your methods that takes `self`, and with `commit`, `rollback`, `finish` and
    ///   `close` of a library
    ///
    /// It is still there after `Some(x)`, `x.unwrap()`, `x?` and functions of a type, such as
    /// `Box::pin(x)` and `MutexGuard::map(x, ..)`, because their result mostly has it inside. In
    /// a field, it is there until the end of the function. For your own functions, the types say
    /// it: after `fn wrap(guard: Guard) -> Locked`, it is still there if `Locked` has a `Guard`.
    ///
    /// What a closure does with its input is not known, so the result of `x.map(|x| ..)` does not
    /// count as the value.
    ///
    /// Since the edition of 2024, Rust drops some values earlier, such as the one of an `if let`
    /// before its `else`. The edition comes from the `Cargo.toml`. Without one, it is 2024.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx, Kind};
    ///
    /// /// Every `.await` while a lock is held.
    /// fn waits_with_a_lock<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let mut found = Vec::new();
    ///     for lock in cx.method_calls("lock") {
    ///         let mut held = lock.code_while_alive();
    ///         // `x.lock().await` still waits for the lock itself.
    ///         held.retain(|code| matches!(code.kind(), Kind::Await { .. }) && !code.contains(lock));
    ///         found.extend(held);
    ///     }
    ///     found
    /// }
    /// ```
    pub fn code_while_alive(self) -> Vec<Code<'a>> {
        // A closure is a value too, so this is about the function around it.
        let Some(root) = Order::root_of(&self.source().tree, self.place.node) else {
            return Vec::new();
        };
        let project = self.project();
        let root = Place {
            node: root,
            ..self.place
        };
        let order = project.order_of(root);
        self.sorted(while_alive(project, &order, root, self.place.node))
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
        Some((self.order_of(root), root))
    }

    /// The order of the function around this, with that function and with where this is in it. For
    /// a closure or an `async` block, the next ones are about the code that makes it.
    fn orders_around(self) -> impl Iterator<Item = (Arc<Order>, NodeId, NodeId)> {
        let tree = &self.source().tree;
        let mut next = Some(self.place.node);
        std::iter::from_fn(move || {
            let node = next.take()?;
            if matches!(tree.kind(node), Kind::Function { .. }) {
                return None;
            }
            let root = Order::root_of(tree, node)?;
            next = Some(root);
            Some((self.order_of(root), root, node))
        })
    }

    pub(crate) fn order_of(self, root: NodeId) -> Arc<Order> {
        self.project().order_of(Place {
            node: root,
            ..self.place
        })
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

impl<'a> Condition<'a> {
    /// An answer to a question that is in the same file as `code`.
    fn new(code: Code<'a>, answer: Answer) -> Self {
        let code = code.at(answer.question);
        let around = |code: Code<'a>| code.parent().map(|parent| (parent, parent.kind()));
        let about = match *code.kind() {
            Kind::LetCondition { value, .. } | Kind::OrReturn { value } => Some(value),
            Kind::Let { value, .. } => value,
            _ => match around(code) {
                Some((arm, Kind::Arm { pattern, .. })) if *pattern == code.place.node => {
                    match around(arm) {
                        Some((_, Kind::Match { on, .. })) => Some(*on),
                        _ => None,
                    }
                }
                _ => None,
            },
        };
        Condition {
            code,
            about: about.map_or(code, |about| code.at(about)),
            is: answer.is,
        }
    }

    /// The code that this is really about, and what it has to be. That is the value of a
    /// variable, or the `x` of `match x { true => .. }`.
    fn value(self) -> Option<(Code<'a>, bool)> {
        match self.code.text() {
            "true" if self.about != self.code => Some((self.about, self.is)),
            "false" if self.about != self.code => Some((self.about, !self.is)),
            _ => self.code.only_value().map(|value| (value, self.is)),
        }
    }
}
