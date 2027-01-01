//! What can run before and after some code.

use std::collections::HashSet;
use std::sync::Arc;

use zeroday_ast::{Answer, ExitKind, NodeId, Order, Place, is_select, is_select_name, while_alive};

use crate::{Code, Kind};

/// How many variables to look into for the conditions of some code. Real code has a few.
const MAX_VALUES: usize = 100;

/// Where a function can end, or what can leave some code, see [`Code::ways_out`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Exit<'a> {
    /// The code that ends it: a `return`, a `x?`, a macro such as `bail!`, or the last value. A
    /// `match` at the end or after `return` has one exit for each branch. Without a last value, it
    /// is the whole body. For what it gives, see [`Exit::value`].
    pub code: Code<'a>,
    /// How it ends.
    pub kind: ExitKind,
}

impl<'a> Exit<'a> {
    /// What the function gives here: the `x` for `return x`, and for an `x` at its end. For
    /// `return Err(e)` it is all of `Err(e)`. `None` if no code has that value, as after a plain
    /// `return`, a panic, a `bail!(..)`, a `for` or an `if` without an `else` at the end, and the `?`
    /// in `load()?`, which makes a new `Err`.
    ///
    /// ```
    /// use zeroday_sdk::Code;
    ///
    /// /// Whether a check of yours can say yes without a look at anything.
    /// fn has_a_plain_yes(check: Code) -> bool {
    ///     let exits = check.exits_without(|_| false);
    ///     let mut values = exits.iter().filter_map(|exit| exit.value());
    ///     values.any(|value| value.text() == "true")
    /// }
    /// ```
    pub fn value(&self) -> Option<Code<'a>> {
        let is_error = self.kind == ExitKind::Error;
        match *self.code.kind() {
            _ if self.kind == ExitKind::Panic => None,
            Kind::Return { value } => value.map(|value| self.code.at(value)),
            Kind::Macro { .. } | Kind::OrReturn { .. } if is_error => None,
            // It ends with a `;`, or with something that only gives a `()`.
            Kind::Block { value: None, .. }
            | Kind::If {
                otherwise: None, ..
            }
            | Kind::For { .. }
            | Kind::While { .. }
            | Kind::Assign { .. } => None,
            _ => Some(self.code),
        }
    }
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
    /// Whether it has to be true, to fit or to go well. For a `check(x)?`, see
    /// [`Condition::is_only_no_error`].
    pub is: bool,
    /// Whether this is a `check(x)?`, and nothing asks what it gave.
    pub(crate) only_no_error: bool,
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
    /// Whether this calls a function, method or macro. A value such as `Some(1)` or `Pair(1, 2)`
    /// looks the same in Rust, so it is also `true` for that, and for `println!(..)`.
    ///
    /// ```
    /// use zeroday_sdk::Code;
    ///
    /// /// Everything that a function calls.
    /// fn calls_in(function: Code) -> Vec<Code> {
    ///     function.inside().filter(|code| code.is_call()).collect()
    /// }
    /// ```
    pub fn is_call(self) -> bool {
        matches!(
            self.kind(),
            Kind::Call { .. } | Kind::MethodCall { .. } | Kind::Macro { .. }
        )
    }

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
        if !self.is_call() {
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

    /// Everything that can run after this in the same function, until `stop` says yes. That code
    /// is not in the list. For a function or closure, it starts at the top of it.
    ///
    /// For what runs after a check said no, ask [`Code::if_it_says`] first.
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
    /// answer is yes, because the check ran. For a check that has to say yes, use
    /// [`Code::is_allowed_by`].
    pub fn is_always_after(self, wanted: impl Fn(Code<'a>) -> bool) -> bool {
        let wanted = |node| wanted(self.at(node));
        let tree = &self.source().tree;
        let mut orders = self.orders_around();
        orders.any(|(order, _, node)| order.is_always_after(tree, node, &wanted))
    }

    /// Everything that always ran before this in the same function, also for code in a closure.
    pub(crate) fn always_before(self) -> Vec<Code<'a>> {
        let tree = &self.source().tree;
        let all = self.orders_around();
        let all = all.flat_map(|(order, _, node)| order.always_before(tree, node));
        all.map(|node| self.at(node)).collect()
    }

    /// Everything that decides whether this code runs, up to the function that it is in. It also
    /// knows an `if x { return; }` above, an `assert!`, `x?` and `let .. else`, and
    /// `x.then(|| ..)`.
    ///
    /// These are only the ones that have to be so each time. In `if a || b { x }`, that is
    /// `a || b`, but not `a`. In `if a && !b { x }`, it is `a`, and `b` with `is: false`. For a
    /// variable from a simple `let`, what its value says is in the list too. Nobody knows here if
    /// something changed between the question and the code. To know how a number compares to others,
    /// ask it for its [`Code::comparisons`].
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
            // `x.then(|| ..)`
            if let Some(asked) = at.runs_if() {
                todo.extend(asked.answers_if(true).into_iter().rev());
            }
        }
        self.each_condition(todo, MAX_VALUES, Code::answers_if)
    }

    /// What one answer says, also about what a variable in it was made from.
    pub(crate) fn said_by(self, answer: Answer) -> Vec<Condition<'a>> {
        /// Somebody asks this for each answer in a function.
        const MAX_VALUES: usize = 10;

        self.each_condition(vec![answer], MAX_VALUES, |value, is| match value.order() {
            Some((order, _)) => order.answers_in(value.place.node, is),
            None => vec![Answer::new(value.place.node, is)],
        })
    }

    /// The `x` in `x.then(|| ..)`, for this closure. The `then` of a future has an input.
    pub(crate) fn runs_if(self) -> Option<Code<'a>> {
        let call = self.parent()?;
        let is_closure = matches!(self.kind(), Kind::Closure { .. });
        let is_then = is_closure && self.params().is_empty() && call.name() == "then";
        call.receiver().filter(|_| is_then && !call.is_own_method())
    }

    /// The same for the code that runs if this is true, or if it is false.
    pub(crate) fn conditions_if(self, is: bool) -> Vec<Condition<'a>> {
        let answers = self.answers_if(is).into_iter().rev().collect();
        self.each_condition(answers, MAX_VALUES, Code::answers_if)
    }

    /// The conditions for these answers, and for what variables are made from. It starts with the
    /// last one. `parts` gives the answers that a value has in it.
    fn each_condition(
        self,
        mut todo: Vec<Answer>,
        max_values: usize,
        parts: impl Fn(Code<'a>, bool) -> Vec<Answer>,
    ) -> Vec<Condition<'a>> {
        let mut seen = HashSet::new();
        let mut found = Vec::new();
        let mut values = 0;
        while let Some(answer) = todo.pop() {
            // A part can come up again and again, as in `let b = a && a; let c = b && b;`.
            if !seen.insert(answer) {
                continue;
            }
            let condition = Condition::new(self, answer);
            let value = condition.value().filter(|_| values < max_values);
            // `match x { true => .. }` is the same as `if x`.
            if value.is_none() || condition.about == condition.code {
                found.push(condition);
            }
            if let Some((value, is)) = value {
                values += 1;
                todo.extend(parts(value, is).into_iter().rev());
            }
        }
        // If `x?` is true or false, that says more than that there was no error.
        let has_value = |code: Code| {
            let question = code.place.node;
            [true, false].map(|is| seen.contains(&Answer::new(question, is))) != [false, false]
        };
        found.retain(|one| !one.only_no_error || !has_value(one.code));
        found
    }

    /// What is known if this is true, or if it is false.
    fn answers_if(self, is: bool) -> Vec<Answer> {
        let node = self.place.node;
        match self.order() {
            Some((order, _)) => order.answers_if(&self.source().tree, node, is),
            None => vec![Answer::new(node, is)],
        }
    }

    /// What has to be known to get to this in its function.
    pub(crate) fn answers_before(self) -> Vec<Answer> {
        let order = self.order().map(|(order, _)| order);
        order.map_or_else(Vec::new, |order| {
            order.answers_for(&self.source().tree, self.place.node)
        })
    }

    /// The value of a variable that never changes. `None` if there is one for each system.
    pub(crate) fn only_value(self) -> Option<Code<'a>> {
        let [value] = self.each_made_from()[..] else {
            return None;
        };
        // In `let Some(a) = b`, `a` is not the same as `b`.
        let is_same = |by: Code| match *by.kind() {
            Kind::Let { pattern, .. } => matches!(by.at(pattern).kind(), Kind::Binding { .. }),
            _ => false,
        };
        self.created_by().is_some_and(is_same).then_some(value)
    }

    /// Where the function can end after this, without a `wanted` in between. This finds what
    /// somebody forgot on one of the ways out. For a function, a closure or its whole body, it
    /// starts at the top.
    ///
    /// Empty for code that never gets to its end, such as `return x` or `{ save(); return; }`.
    ///
    /// After `make()`, that also is the `return` in `if let Err(e) = make() { return; }`. If you
    /// only want the ways where it went well, ask the name that got the value, such as the `a` in
    /// `let a = make()?` or `if let Ok(a) = make()`. Or ask `make().if_it_says(true)`. See
    /// [`Code::if_it_says`], which is also for what a no of a check ends.
    ///
    /// ```
    /// use zeroday_sdk::{Code, Exit};
    ///
    /// /// Where a visitor gets what they asked for, but the log says nothing about it.
    /// fn silent<'a>(handler: Code<'a>) -> Vec<Exit<'a>> {
    ///     let mut exits = handler.exits_without(|code| code.is_call_to("crate::audit"));
    ///     exits.retain(Exit::ends_well);
    ///     exits
    /// }
    /// ```
    pub fn exits_without(self, wanted: impl Fn(Code<'a>) -> bool) -> Vec<Exit<'a>> {
        let is_block = matches!(self.kind(), Kind::Block { .. });
        let function = self
            .parent()
            .filter(|around| is_block && Order::is_root(around.kind()));
        let mut exits = function.unwrap_or(self).after(&wanted).1;
        if function.is_none() {
            exits.extend(self.exits_with_its_value());
            exits.sort_by_key(|exit| exit.code.end_in_text());
        }
        exits
    }

    /// Everything in this code that can leave it before its end: each `return`, `x?`, `break` and
    /// `continue`, and macros such as `bail!`. So a `loop` without any never ends. A `while` and a
    /// `for` also end by themselves, and that is not in the list.
    ///
    /// ```
    /// use zeroday_sdk::{Code, Exit, FileCx, Kind};
    ///
    /// /// Every `loop` that only an error or a panic can end.
    /// fn endless<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let mut all = cx.find(|code| matches!(code.kind(), Kind::Loop { .. }));
    ///     all.retain(|one| one.ways_out().iter().all(Exit::is_error));
    ///     all
    /// }
    /// ```
    ///
    /// A `break` for a loop in this code does not count, and neither does a `return` in a closure or
    /// an `async` block. A `continue` only counts if it is for a loop around this code. Code that
    /// never runs is left out. To see when one of these runs, ask its [`Code::conditions`].
    pub fn ways_out(self) -> Vec<Exit<'a>> {
        let Some((order, _)) = self.order() else {
            return Vec::new();
        };
        let ways = order.ways_out(self.project(), self.place).into_iter();
        let mut ways: Vec<Exit> = ways
            .map(|(node, kind)| Exit {
                code: self.at(node),
                kind,
            })
            .collect();
        ways.sort_by_key(|exit| exit.code.end_in_text());
        ways
    }

    /// Where the function ends because this gives its last value, such as each arm of a `match`
    /// at the end. The value is a part of this, so nothing comes after it.
    fn exits_with_its_value(self) -> Vec<Exit<'a>> {
        let values = self.project().last_values(self.place);
        let is_itself = values == [self.place.node] || Order::is_root(self.kind());
        let Some((_, root)) = self.order().filter(|_| !is_itself) else {
            return Vec::new();
        };
        let values: HashSet<NodeId> = values.into_iter().collect();
        let mut exits = self.at(root).after(&|_| false).1;
        exits.retain(|exit| {
            // An arm with `return x` or `x?` does not get to the end of the `match`.
            let is_at_the_end = match exit.kind {
                ExitKind::End => true,
                ExitKind::Return => !matches!(exit.code.kind(), Kind::Return { .. }),
                ExitKind::Error => matches!(exit.code.kind(), Kind::Call { .. }),
                _ => false,
            };
            is_at_the_end && values.contains(&exit.code.place.node)
        });
        exits
    }

    /// Whether this waits for something, so that others can run until it goes on. That is an
    /// `x.await`, and also `join!`, `try_join!`, `select!` and `select_biased!` of `tokio` and
    /// `futures`. It does not look into your own macros.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx};
    ///
    /// /// Every `lock` that somebody holds while others can run.
    /// fn held_too_long<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let mut locks = cx.method_calls("lock");
    ///     locks.retain(|lock| lock.code_while_alive().into_iter().any(Code::is_await));
    ///     locks
    /// }
    /// ```
    pub fn is_await(self) -> bool {
        const LIBRARIES: [&str; 3] = ["tokio", "futures", "futures_util"];

        match self.kind() {
            Kind::Await { .. } => true,
            Kind::Macro { .. } => {
                let is_one = self.can_be_select() || ["join", "try_join"].contains(&self.name());
                is_one && LIBRARIES.iter().any(|library| self.is_from(library))
            }
            _ => false,
        }
    }

    /// Whether this is a `select!`, which waits for several things and runs one of its branches.
    pub(crate) fn is_select(self) -> bool {
        self.can_be_select() && self.is_await()
    }

    /// After `use tokio::select as pick`, and also if the project has its own `select!`.
    fn can_be_select(self) -> bool {
        is_select(self.project(), self.place) || is_select_name(self.name())
    }

    /// Everything that can be the value of this, as the last line of each branch of an `if`, a
    /// `match` or a `select!`. For other code, that is only itself.
    pub(crate) fn last_values(self) -> Vec<Code<'a>> {
        let values = self.project().last_values(self.place).into_iter();
        values.map(|value| self.at(value)).collect()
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
    /// It also goes on after a `match` or a `select!` that gives it back, as in
    /// `let lock = select! { lock = m.lock() => lock, _ = stop() => return };`. That `select!` itself
    /// is not in the list, because it waited before there was a value.
    ///
    /// What a closure does with its input is not known, so the result of `x.map(|x| ..)` does not
    /// count as the value. This does not say why a value is gone. [`Code::value_ends`] does.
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
    pub(crate) fn order(self) -> Option<(Arc<Order>, NodeId)> {
        let tree = &self.source().tree;
        let root = match Order::is_root(self.kind()) {
            true => self.place.node,
            false => Order::root_of(tree, self.place.node)?,
        };
        Some((self.order_of(root), root))
    }

    /// The order of the function around this, with that function and with where this is in it. For
    /// a closure or an `async` block, the next ones are about the code that makes it.
    pub(crate) fn orders_around(self) -> impl Iterator<Item = (Arc<Order>, NodeId, NodeId)> {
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

    pub(crate) fn sorted(self, nodes: Vec<NodeId>) -> Vec<Code<'a>> {
        let mut all: Vec<Code> = nodes.into_iter().map(|node| self.at(node)).collect();
        all.sort_by_key(|code| code.end_in_text());
        all
    }

    /// What is inside of something comes first, as it also runs first.
    pub(crate) fn end_in_text(self) -> (u32, std::cmp::Reverse<u32>) {
        let span = self.span();
        (span.end, std::cmp::Reverse(span.start))
    }
}

impl<'a> Condition<'a> {
    /// Whether this is something like `check(x)?;`, which only says that there was no error, and
    /// not what `check` gave. With an `if !check(x)? { return }` this is `false`, since that asks
    /// for a `true` too. It is about how the code looks, so for a check that gives nothing, this
    /// is all it can say.
    ///
    /// ```
    /// use zeroday_sdk::Code;
    ///
    /// /// Whether somebody forgot that `verify` gives a `Result<bool, _>`.
    /// fn forgets_the_answer(delete: Code) -> bool {
    ///     let conditions = delete.conditions();
    ///     let mut checks = conditions.iter().filter(|one| one.about.name() == "verify");
    ///     checks.any(|check| check.is_only_no_error())
    /// }
    /// ```
    pub fn is_only_no_error(&self) -> bool {
        self.only_no_error
    }

    /// An answer to a question that is in the same file as `code`.
    pub(crate) fn new(code: Code<'a>, answer: Answer) -> Self {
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
            only_no_error: answer.only_no_error,
        }
    }

    /// The code that this is really about, and what it has to be. That is the value of a
    /// variable, or the `x` of `match x { true => .. }`.
    pub(crate) fn value(self) -> Option<(Code<'a>, bool)> {
        match self.code.pattern().text() {
            "true" if self.about != self.code => Some((self.about, self.is)),
            "false" if self.about != self.code => Some((self.about, !self.is)),
            _ => self.code.only_value().map(|value| (value, self.is)),
        }
    }
}
