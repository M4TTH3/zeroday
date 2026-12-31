use zeroday_ast::{Gives, gives};

use crate::{Code, Condition, Kind};

impl<'a> Code<'a> {
    /// The calls and values that surely gave an error each time this code runs, such as the `save()`
    /// around `if let Err(e) = save() { log(e); }`, for the `log`. A `None` counts as an error too.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx};
    ///
    /// /// Every payment that somebody starts again after an error, so it can run twice.
    /// fn paid_twice<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let mut all = cx.calls("crate::pay");
    ///     all.retain(|pay| {
    ///         let failed = pay.failed_before();
    ///         failed.iter().any(|code| code.is_call_to("crate::pay"))
    ///     });
    ///     all
    /// }
    /// ```
    ///
    /// It knows `Err(..)` and `None` in patterns, what is left after `Ok(..)`, `is_err()` and the
    /// like, and closures as in `save().map_err(|e| ..)`. For `let saved = save();`, it gives the
    /// `save()`. It is empty if this code can also run without an error, and if nobody knows. For the
    /// opposite, see [`Code::is_after_success_of`].
    pub fn failed_before(self) -> Vec<Code<'a>> {
        let conditions = self.conditions();
        let by_question = conditions.iter().filter_map(|one| one.failed());
        let closures = self.around().filter_map(Code::only_after_error_of);
        let mut found: Vec<Code> = Vec::new();
        for value in by_question.chain(closures).map(Code::first_result) {
            if !found.contains(&value) {
                found.push(value);
            }
        }
        found
    }

    /// The `x` in `x.map_err(|e| ..)` and `x.unwrap_or_else(|| ..)`, for this closure.
    fn only_after_error_of(self) -> Option<Code<'a>> {
        if !matches!(self.kind(), Kind::Closure { .. }) {
            return None;
        }
        let call = self.parent()?;
        let is_first = call.arg(0) == Some(self);
        let is_for_error = match call.name() {
            "inspect_err" | "is_err_and" | "map_err" | "map_or_else" | "ok_or_else" | "or_else"
            | "unwrap_or_else" => true,
            // The one of `anyhow`.
            "with_context" | "wrap_err_with" => self.params().is_empty(),
            _ => false,
        };
        call.receiver().filter(|_| is_first && is_for_error)
    }

    /// Where a `Result` comes from. For `save().await.map_err(..)` and for a variable with it, that is
    /// the `save()`.
    fn first_result(self) -> Code<'a> {
        /// How many steps to go. Real code has a few.
        const MAX: usize = 50;

        let mut at = self;
        for _ in 0..MAX {
            let next = match *at.kind() {
                Kind::Await { value } | Kind::Borrow { value, .. } => Some(at.at(value)),
                Kind::MethodCall { receiver, .. } => {
                    let is_same = matches!(
                        gives(at.name()),
                        Some(Gives::Same | Gives::Itself | Gives::Around | Gives::OtherError)
                    );
                    is_same.then(|| at.at(receiver))
                }
                Kind::Path { .. } => at.only_value(),
                _ => None,
            };
            match next {
                Some(next) => at = next,
                None => break,
            }
        }
        at
    }

    /// Whether a pattern fits every `Ok(..)`, or every `Some(..)`.
    fn fits_each_success(self) -> bool {
        let Kind::Pattern { parts, .. } = self.kind() else {
            return false;
        };
        let is_all = |part: Code| match part.kind() {
            Kind::Binding { inner, .. } => inner.is_none(),
            _ => matches!(part.text(), "_" | ".." | "()"),
        };
        self.is_for_good() == Some(true) && parts.iter().all(|&part| is_all(self.at(part)))
    }
}

impl<'a> Condition<'a> {
    /// The value that was an `Err` or a `None`, if this says so.
    fn failed(&self) -> Option<Code<'a>> {
        let Condition {
            code, about, is, ..
        } = *self;
        let pattern = match *code.kind() {
            Kind::LetCondition { pattern, .. } | Kind::Let { pattern, .. } => code.at(pattern),
            // `x?` only says that there was none.
            Kind::OrReturn { .. } => return None,
            Kind::MethodCall { .. } => {
                let is_failed = match code.name() {
                    "is_err" | "is_none" | "is_err_and" => is,
                    "is_ok" | "is_some" | "is_none_or" => !is,
                    _ => false,
                };
                return code.receiver().filter(|_| is_failed);
            }
            _ => code,
        };
        // `matches!(x, Err(_))`
        let about = match about == code {
            true => pattern
                .parent()
                .filter(|call| call.name() == "matches")?
                .arg(0)?,
            false => about,
        };
        let is_failed = match (pattern.kind(), is) {
            (Kind::AnyOf { options }, true) => {
                let mut options = options.iter().map(|&option| pattern.at(option));
                options.all(|option| option.is_for_good() == Some(false))
            }
            (Kind::AnyOf { options }, false) => {
                let mut options = options.iter().map(|&option| pattern.at(option));
                options.any(Code::fits_each_success)
            }
            (_, true) => pattern.is_for_good() == Some(false),
            (_, false) => pattern.fits_each_success(),
        };
        is_failed.then_some(about)
    }
}
