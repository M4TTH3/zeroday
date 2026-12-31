//! What happens to a value in the end.

use std::collections::HashSet;

use zeroday_ast::{Kind, NodeId, Order, Place, ValueEndKind, ValueEnds, value_ends};

use crate::Code;

/// Where a value ends, from [`Code::value_ends`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ValueEnd<'a> {
    /// The code where it ends:
    ///
    /// - For a dropped one, the `return`, `x?`, `break`, `continue`, `drop(x)` or `x = other`. In a
    ///   pattern, the `_` or `..`. If a call that got the value can fail, what somebody asks for the
    ///   error, such as the `timeout(limit, x).await` in a `match`. If it is only gone at the end
    ///   of a block or a line, all of that.
    /// - The call or macro that gets it.
    /// - The `return`, or the last value of the function.
    /// - The field, such as `self.job` for `self.job = job`.
    pub code: Code<'a>,
    /// What happens to it there.
    pub kind: ValueEndKind,
}

impl<'a> Code<'a> {
    /// What happens to the value of this code in the end, on each way through the function: it is
    /// dropped, or a call gets it, or the function returns it, or it goes into a field. This is for
    /// something that has to end in a certain way, such as a program, a task or a transaction.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx, ValueEndKind};
    ///
    /// /// Every directory that can be gone after the function, although somebody can still have its
    /// /// path.
    /// fn gone_too_soon<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let mut all = cx.calls("tempfile::tempdir");
    ///     all.retain(|dir| {
    ///         dir.value_ends().iter().any(|end| end.kind == ValueEndKind::Dropped)
    ///     });
    ///     all
    /// }
    /// ```
    ///
    /// It follows the value like [`Code::code_while_alive`], so after `let app = App { job }` it is
    /// about the `app`. It starts where the call went well. After `if let Ok(job) = start()`, there
    /// is no value in the `else`, and an error in `start()?` is no end of it.
    ///
    /// You can also ask a variable or an input, such as each [`Code::params`] of a function that
    /// gets the value. If a pattern takes it apart, as in `let (tx, rx) = channel()`, each variable
    /// has its own end, and a `_` or `..` next to them drops the rest. Ask the variable if only one
    /// of them matters.
    ///
    /// It is empty if every way ends in a panic or never ends, and also if nobody knows, as for
    /// code that is in no function. After 200 variables on the way it stops, so then some ends are
    /// missing.
    ///
    /// - A panic ends every value, so that is not in the list. Neither is a `process::exit()`.
    /// - A call only gets what is written without a `&`. For a macro that is not known, nobody can
    ///   say, so that gets it too.
    /// - An `.await` is no end. After `task.await?;`, the task is `Dropped` like all others. Name the
    ///   `.await` in [`Code::value_ends_without`] if it matters whether somebody waits.
    /// - If a call that got the value gives an error, as `timeout(limit, task).await?` can, the value
    ///   is gone too. For `timeout(limit, connect()).await?` there was none yet. If the type is not
    ///   known, a variable is taken for a value, and a call that is written right in there for a
    ///   future.
    /// - In `select! { r = task => .., _ = stop() => .. }`, the `task` is `Dropped` with the whole
    ///   `select!` if `stop()` is faster. With `r = &mut task`, it is still there after that.
    /// - What a function of a library type gives is taken to have the value in it, as with
    ///   `Box::pin(x)` and `Conn::open(x)`. Most other functions of a library only get it.
    /// - `job.map(|job| ..)` gets the value. Ask the input of the closure what happens to it there.
    /// - It does not follow one field that goes somewhere, as in `takes(app.job)`. Then `app` is
    ///   still `Dropped`.
    /// - The type is not known for most methods of a library. Those that take `self` count if they
    ///   are called `close`, `commit`, `finish`, `join`, `rollback`, `wait_with_output` or
    ///   `into_..`. For others, see [`Code::value_ends_without`].
    pub fn value_ends(self) -> Vec<ValueEnd<'a>> {
        self.value_ends_without(|_| false)
    }

    /// The same, but only for the ways where `done` says no to all that runs before the end. This
    /// finds what somebody forgot to end. [`Code::value_uses`] says whether something is done with
    /// this value, and not with another one.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx, ValueEndKind};
    ///
    /// /// Every task that nobody keeps or waits for, so nobody sees if it had a panic.
    /// fn forgotten<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let mut spawns = cx.calls("tokio::spawn");
    ///     spawns.retain(|spawn| {
    ///         let task = spawn.value_uses();
    ///         let ends = spawn.value_ends_without(|code| code.is_await() && task.contains(&code));
    ///         ends.iter().any(|end| end.kind == ValueEndKind::Dropped)
    ///     });
    ///     spawns
    /// }
    /// ```
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx, ValueEndKind};
    ///
    /// /// Every program that can go on after the function forgot it.
    /// fn left_running<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let mut spawns = cx.calls("std::process::Command::spawn");
    ///     spawns.retain(|spawn| {
    ///         let child = spawn.value_uses();
    ///         let is_end = |code: Code| {
    ///             let is_it = code.receiver().is_some_and(|on| child.contains(&on.unwrapped()));
    ///             is_it && matches!(code.name(), "wait" | "kill")
    ///         };
    ///         let ends = spawn.value_ends_without(is_end);
    ///         ends.iter().any(|end| end.kind == ValueEndKind::Dropped)
    ///     });
    ///     spawns
    /// }
    /// ```
    pub fn value_ends_without(self, done: impl Fn(Code<'a>) -> bool) -> Vec<ValueEnd<'a>> {
        let mut found: Vec<ValueEnd> = self
            .each_value()
            .into_iter()
            .flat_map(|value| value.ends_of_value(&|node| done(self.at(node))).ends)
            .map(|(node, kind)| ValueEnd {
                code: self.at(node),
                kind,
            })
            .collect();
        found.sort_by_key(|end| (end.code.end_in_text(), end.kind));
        found.dedup();
        found
    }

    /// All code in the function that is the value of this code, or has it inside. After
    /// `let job = start()?;`, that is `start()`, `start()?` and each `job`, also in a closure. It
    /// follows the value like [`Code::value_ends`], so after `let app = App { job }` it is each
    /// `app`.
    ///
    /// ```
    /// use zeroday_sdk::Code;
    ///
    /// /// Whether somebody calls `abort` on a task.
    /// fn is_aborted(spawn: Code) -> bool {
    ///     let calls = spawn.value_uses().into_iter().filter_map(Code::parent);
    ///     calls.into_iter().any(|call| call.is_call_to("abort"))
    /// }
    /// ```
    pub fn value_uses(self) -> Vec<Code<'a>> {
        let values = self.each_value().into_iter();
        let nodes = values.flat_map(|value| value.ends_of_value(&|_| false).values);
        let nodes: HashSet<NodeId> = nodes.collect();
        self.sorted(nodes.into_iter().collect())
    }

    /// This code, or each variable that a `let`, an input or an arm creates.
    fn each_value(self) -> Vec<Code<'a>> {
        let creates = matches!(
            self.kind(),
            Kind::Let { .. }
                | Kind::Param { .. }
                | Kind::For { .. }
                | Kind::Arm { .. }
                | Kind::LetCondition { .. }
                | Kind::Pattern { .. }
                | Kind::AnyOf { .. }
        );
        if !creates {
            return vec![self];
        }
        let inside = self.pattern().inside();
        inside
            .filter(|code| matches!(code.kind(), Kind::Binding { .. }))
            .collect()
    }

    fn ends_of_value(self, done: &dyn Fn(NodeId) -> bool) -> ValueEnds {
        let Some(root) = Order::root_of(&self.source().tree, self.place.node) else {
            return ValueEnds::default();
        };
        let project = self.project();
        let root = Place {
            node: root,
            ..self.place
        };
        let order = project.order_of(root);
        value_ends(project, &order, root, self.place.node, done)
    }
}
