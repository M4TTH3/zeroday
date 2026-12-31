//! Where the value of some code comes from.

use zeroday_ast::{Certainty, Gives, Kind};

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
        match zeroday_ast::gives(self.name()) {
            Some(Gives::Same) => true,
            Some(
                Gives::Inside | Gives::OtherError | Gives::Swapped | Gives::Itself | Gives::Held,
            ) => !self.is_own_method(),
            Some(Gives::InsideOr | Gives::Around) | None => false,
        }
    }

    /// Whether this calls a method of the project, as far as the types say. Then it is not the
    /// `unwrap` or the `map` of an `Option` or a `Result`, and can do anything.
    pub(crate) fn is_own_method(self) -> bool {
        let project = self.project();
        let is_method = matches!(self.kind(), Kind::MethodCall { .. });
        let targets = || project.calls().targets_of_call(project, self.place);
        is_method && targets().certainty > Certainty::SameName
    }

    /// What a method of a library gives. `None` for all that can give anything, such as an `unwrap`
    /// of the project.
    pub(crate) fn gives(self) -> Option<Gives> {
        let gives = zeroday_ast::gives(self.name())?;
        let is_method = matches!(self.kind(), Kind::MethodCall { .. });
        (is_method && !self.is_own_method()).then_some(gives)
    }

    /// For a closure that a method of an `Option` or a `Result` gets, what that is called on, and
    /// whether the closure only runs if there is a good value in it. With `false`, it only runs for
    /// an `Err` or a `None`.
    ///
    /// A future and an iterator also have a `map`. The one of a future runs for an error too.
    pub(crate) fn runs_for(self) -> Option<(Code<'a>, bool)> {
        if !matches!(self.kind(), Kind::Closure { .. }) {
            return None;
        }
        let call = self.parent()?;
        let number = call.args().iter().position(|arg| *arg == self)?;
        let is_good = match (call.name(), number) {
            (
                "inspect_err" | "is_err_and" | "map_err" | "map_or_else" | "ok_or_else" | "or_else"
                | "unwrap_or_else",
                0,
            ) => false,
            // The one of `anyhow`.
            ("with_context" | "wrap_err_with", 0) if self.params().is_empty() => false,
            (
                "and_then" | "filter" | "inspect" | "is_none_or" | "is_ok_and" | "is_some_and"
                | "map",
                0,
            )
            | ("map_or" | "map_or_else", 1) => true,
            _ => return None,
        };
        let on = call.receiver()?;
        (!call.is_own_method()).then_some((on, is_good))
    }

    /// What a variable was made from: the `b` in `let a = b`, `if let Some(a) = b`,
    /// `let (a, c) = b` and `match b { Ok(a) => .. }`. For the input of a closure, that is the `b`
    /// in `b.map(|a| ..)`, `b.map_err(|a| ..)` and other methods of an `Option` or a `Result`. Ask
    /// one of the places that use the variable. `None` if it is no variable, and for the inputs of
    /// functions and loops. [`Code::created_by`] knows those too.
    ///
    /// With `let mut a = b`, this is only what it starts with. If there is one `let` for each
    /// system, it is the last one. For the `e` in `Err(e)`, see [`Code::made_from_error`].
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
        match *by.kind() {
            Kind::Let { .. } | Kind::LetCondition { .. } => by.value(),
            Kind::Arm { .. } => match *by.parent()?.kind() {
                Kind::Match { on, .. } => Some(by.at(on)),
                _ => None,
            },
            Kind::Param { .. } => by.given_by_method().map(|(from, _)| from),
            _ => None,
        }
    }

    /// Like [`Code::made_from`], but only for a variable with the error of a `Result`: the `b` in
    /// `if let Err(a) = b`, `match b { Err(a) => .. }`, `b.map_err(|a| ..)`,
    /// `b.unwrap_or_else(|a| ..)` and `let a = b.unwrap_err()`.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx};
    ///
    /// /// Every `show(error)` for an error of the database.
    /// fn shown<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let is_from_database = |shown: Code| {
    ///         let from = shown.unwrapped().made_from_error();
    ///         from.is_some_and(|from| from.inside().any(|code| code.is_from("sqlx")))
    ///     };
    ///     let mut all = cx.calls("crate::show");
    ///     all.retain(|show| show.arg(0).is_some_and(is_from_database));
    ///     all
    /// }
    /// ```
    pub fn made_from_error(self) -> Option<Code<'a>> {
        let from = self.made_from()?;
        let names = &self.source().names;
        let variable = names.versions_of(self.place.node).next()?;
        let created = self.at(names.created_at(variable));
        let mut is_error = false;
        for part in created
            .around()
            .take_while(|part| part.is_part_of_pattern())
        {
            match part.kind() {
                // In `Ok(a) | Err(a)` it can be both.
                Kind::AnyOf { options } if is_error => {
                    let mut options = options.iter().map(|&option| part.at(option));
                    is_error = options.all(Code::is_error_pattern);
                }
                _ => is_error |= part.is_error_pattern(),
            }
        }
        if is_error {
            return Some(from);
        }
        if let Some(by) = created.creator()
            && matches!(by.kind(), Kind::Param { .. })
        {
            let (from, is_error) = by.given_by_method()?;
            return is_error.then_some(from);
        }
        // An `Option` with the error in it, or the error itself.
        let gives_error = matches!(from.name(), "err" | "expect_err" | "unwrap_err");
        let on = from.receiver().filter(|_| gives_error)?;
        (!from.is_own_method()).then_some(on)
    }

    /// Whether this is a pattern such as `Err(e)`.
    fn is_error_pattern(self) -> bool {
        match *self.kind() {
            Kind::Pattern {
                path: Some(path), ..
            } => self.at(path).name() == "Err",
            _ => false,
        }
    }

    /// For the input of a closure, the `b` in `b.map(|a| ..)`, and whether it gets the error of it.
    fn given_by_method(self) -> Option<(Code<'a>, bool)> {
        let closure = self.parent()?;
        let (from, is_good) = closure.runs_for()?;
        (closure.params().first() == Some(&self)).then_some((from, !is_good))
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
            let values = from.project().last_values(from.place);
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
                    if !keeps_items(name) {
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

/// Whether what a method gives is a part of what it is called on, so that a `&mut` stays one.
pub(crate) fn keeps_items(method: &str) -> bool {
    KEEP_ITEMS.contains(&method) || only_opens(method)
}

/// Whether a method gives what is in a value, and no copy of it.
fn only_opens(method: &str) -> bool {
    let is_copy = method.starts_with("to_") || matches!(method, "clone" | "cloned" | "copied");
    let gives = zeroday_ast::gives(method).filter(|_| !is_copy);
    matches!(
        gives,
        Some(
            Gives::Same
                | Gives::Inside
                | Gives::InsideOr
                | Gives::OtherError
                | Gives::Swapped
                | Gives::Itself
        )
    )
}
