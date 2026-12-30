//! Where the value of some code comes from.

use zeroday_ast::{Gives, Kind, gives};

use crate::Code;

/// Methods of iterators that give the same items, or one of them.
const KEEP_ITEMS: &[&str] = &[
    "chain",
    "enumerate",
    "filter",
    "find",
    "flatten",
    "last",
    "next",
    "next_back",
    "nth",
    "peekable",
    "rev",
    "rfind",
    "skip",
    "skip_while",
    "step_by",
    "take",
    "take_while",
    "zip",
];

impl<'a> Code<'a> {
    /// The value without everything that only borrows, copies or opens it. That is `x` for `&x`,
    /// `*x`, `x?`, `x.await`, `x.unwrap()`, `x.clone()`, `x.as_str()`, `x.to_string()`,
    /// `x.context("..")?` and any mix of them. Other code comes back as it is.
    ///
    /// `x.unwrap_or(y)` stays, as it can give another value. So does `x as u8`.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx};
    ///
    /// /// Every `delete(path)` that gets the home folder, also as `delete(&home_dir()?)` or
    /// /// after `let home = home_dir()?;`.
    /// fn deletes_home<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let is_home = |path: Code| {
    ///         let mut path = path.unwrapped();
    ///         while let Some(from) = path.made_from() {
    ///             path = from.unwrapped();
    ///         }
    ///         path.is_named("home_dir")
    ///     };
    ///     let mut calls = cx.calls("delete");
    ///     calls.retain(|call| call.arg(0).is_some_and(is_home));
    ///     calls
    /// }
    /// ```
    pub fn unwrapped(self) -> Code<'a> {
        let mut code = self;
        while let Some(inside) = code.unwrapped_once() {
            code = inside;
        }
        code
    }

    pub(crate) fn unwrapped_once(self) -> Option<Code<'a>> {
        let inside = match *self.kind() {
            Kind::Borrow { value, .. } | Kind::OrReturn { value } | Kind::Await { value } => value,
            Kind::Unary { op, value } if self.text_of(op) == "*" => value,
            Kind::MethodCall { receiver, .. } if self.gives_the_same() => receiver,
            // `Arc::clone(&x)`, but not `git::clone(url)`.
            Kind::Call { callee, ref args } if self.name() == "clone" && args.len() == 1 => {
                let ty = self.at(callee).text().rsplit("::").nth(1)?;
                ty.starts_with(char::is_uppercase).then_some(args[0])?
            }
            _ => return None,
        };
        Some(self.at(inside))
    }

    /// Whether a method gives what it is called on, or what is in that.
    fn gives_the_same(self) -> bool {
        match gives(self.name()) {
            Some(Gives::Same) => true,
            // The `context` of a type in the project can be anything.
            Some(Gives::Inside | Gives::OtherError | Gives::Itself | Gives::Held) => {
                self.sure_targets().is_empty()
            }
            Some(Gives::InsideOr | Gives::Around) | None => false,
        }
    }

    /// What a variable was made from: the `b` in `let a = b`, `if let Some(a) = b` and
    /// `let (a, c) = b`. Ask one of the places that use the variable. `None` if it is no variable,
    /// and for inputs, loops and the arms of a `match`. [`Code::created_by`] knows those too.
    ///
    /// With `let mut a = b`, this is only what it starts with. If there is one `let` for each
    /// system, it is the last one.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx};
    ///
    /// /// Every `send(x)` after `let x = read_file(..)`.
    /// fn sends_files<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let is_file = |sent: Code| {
    ///         let from = sent.unwrapped().made_from();
    ///         from.is_some_and(|from| from.unwrapped().is_named("read_file"))
    ///     };
    ///     let mut calls = cx.calls("send");
    ///     calls.retain(|call| call.args().into_iter().any(is_file));
    ///     calls
    /// }
    /// ```
    pub fn made_from(self) -> Option<Code<'a>> {
        let by = self.created_by()?;
        let is_let = matches!(by.kind(), Kind::Let { .. } | Kind::LetCondition { .. });
        by.value().filter(|_| is_let)
    }

    /// The same, but only if the variable is all of `b` or what is in its `Some(..)`, and cannot
    /// change after that. `None` if there is one variable for each system.
    pub(crate) fn always_made_from(self) -> Option<Code<'a>> {
        match self.each_made_from()[..] {
            [only] => Some(only),
            _ => None,
        }
    }

    /// The same with all of them, as for `#[cfg(unix)] let a = 1; #[cfg(windows)] let a = 2;`.
    /// Empty if one of them is something else.
    pub(crate) fn each_made_from(self) -> Vec<Code<'a>> {
        let names = &self.source().names;
        if !matches!(self.kind(), Kind::Path { .. }) {
            return Vec::new();
        }
        let all = names.versions_of(self.place.node);
        let all = all.map(|one| self.at(names.created_at(one)).only_from());
        all.collect::<Option<_>>().unwrap_or_default()
    }

    /// The `b` in `let a = b` and `let Some(a) = b`, for this `a`. `None` if it is `mut`.
    fn only_from(self) -> Option<Code<'a>> {
        let mut around = self.around();
        let mut by = around.next()?;
        if let Kind::Pattern { parts, .. } = by.kind()
            && let (Some(true), 1) = (by.is_for_good(), parts.len())
        {
            by = around.next()?;
        }
        let is_let = matches!(by.kind(), Kind::Let { .. } | Kind::LetCondition { .. });
        let is_fixed = matches!(self.kind(), Kind::Binding { mutable: false, .. });
        by.value().filter(|_| is_let && is_fixed)
    }

    /// Whether some code is a variable such as `header: &mut Header`, or the `row` in
    /// `for row in rows.iter_mut()`.
    pub(crate) fn is_mutable_reference(self) -> bool {
        /// How many variables to follow. Real code has a few.
        const MAX: usize = 10;

        let mut todo = vec![self];
        for _ in 0..MAX {
            let Some(code) = todo.pop() else {
                return false;
            };
            let is_variable = matches!(code.kind(), Kind::Path { .. });
            let Some(by) = code.created_by().filter(|_| is_variable) else {
                continue;
            };
            let from = match *by.kind() {
                Kind::Param { mutable: true, .. } => return true,
                Kind::For { over, .. } => Some(by.at(over)),
                // The `row` in `rows.iter_mut().for_each(|row| ..)`.
                Kind::Param { .. } => by
                    .parent()
                    .filter(|closure| matches!(closure.kind(), Kind::Closure { .. }))
                    .and_then(|closure| closure.parent()?.receiver()),
                Kind::Arm { .. } => by.parent().and_then(|parent| match *parent.kind() {
                    Kind::Match { on, .. } => Some(parent.at(on)),
                    _ => None,
                }),
                _ => by.value(),
            };
            let Some(from) = from else {
                continue;
            };
            // Each value that an `if` or a `match` can give.
            let values = from.source().tree.last_values(from.place.node);
            for value in values.into_iter().map(|value| from.at(value)) {
                if value.gives_mutable() {
                    return true;
                }
                if matches!(value.kind(), Kind::Path { .. }) {
                    todo.push(value);
                }
            }
        }
        false
    }

    /// Whether some code is like `&mut rows` or `rows.iter_mut().enumerate()`. What is in a field
    /// after that, or what another method gives, can be a plain number.
    fn gives_mutable(self) -> bool {
        let mut code = self;
        loop {
            let name = code.name();
            match code.kind() {
                Kind::Borrow { mutable: true, .. } => return true,
                Kind::Field { .. } | Kind::Index { .. } => return false,
                Kind::Call { .. } | Kind::MethodCall { .. } => {
                    let bodies = code.possible_bodies().unwrap_or_default();
                    if name.ends_with("_mut") || bodies.into_iter().any(Code::returns_mutable) {
                        return true;
                    }
                    if !KEEP_ITEMS.contains(&name) && !only_opens(name) {
                        return false;
                    }
                }
                _ => {}
            }
            match code.towards_start() {
                Some(next) => code = next,
                None => return false,
            }
        }
    }
}

/// Whether a method gives what is in a value, and no copy of it.
fn only_opens(method: &str) -> bool {
    let is_copy = method.starts_with("to_") || matches!(method, "clone" | "cloned" | "copied");
    let gives = gives(method).filter(|_| !is_copy);
    matches!(
        gives,
        Some(Gives::Same | Gives::Inside | Gives::InsideOr | Gives::OtherError | Gives::Itself)
    )
}
