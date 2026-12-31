use zeroday_ast::Gives;

use crate::{Code, Condition, Kind};

/// A value, and whether it was an `Ok` or a `Some`. With `false`, it was an `Err` or a `None`.
type Outcome<'a> = (Code<'a>, bool);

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
    /// like, `unwrap_err()`, `err()`, and closures as in `save().map_err(|e| ..)`. For
    /// `let saved = save();`, it gives the `save()`. It is empty if this code can also run without an
    /// error, and if nobody knows. For the opposite, see [`Code::is_after_success_of`].
    pub fn failed_before(self) -> Vec<Code<'a>> {
        let conditions = self.conditions().into_iter();
        let by_question = conditions.filter_map(|one| one.outcome());
        let before = self.always_before();
        let is_method = |code: &Code| matches!(code.kind(), Kind::MethodCall { .. });
        let mut methods = before.into_iter().filter(is_method).collect::<Vec<_>>();
        // After an `unwrap()` it was a good one, unless somebody asked for the `err()` first.
        let has_err = methods.iter().any(|call| call.name() == "err");
        methods.retain(|call| has_err || matches!(call.name(), "expect_err" | "unwrap_err"));
        let unwrapped = methods.into_iter().filter_map(Code::outcome_after_unwrap);
        let closures = self.around().filter_map(Code::runs_for);
        let mut found: Vec<Code> = Vec::new();
        for outcome in by_question.chain(unwrapped).chain(closures) {
            if let (value, false) = first_result(outcome)
                && !found.contains(&value)
            {
                found.push(value);
            }
        }
        found
    }

    /// What is known about the `x` after `x.unwrap()` and `x.unwrap_err()`.
    fn outcome_after_unwrap(self) -> Option<Outcome<'a>> {
        let is_good = match self.name() {
            "expect_err" | "unwrap_err" if !self.is_own_method() => false,
            _ if self.gives() == Some(Gives::Inside) => true,
            _ => return None,
        };
        Some((self.receiver()?, is_good))
    }

    /// Whether a pattern fits every `Ok(..)` and `Some(..)`, or every `Err(..)` and `None`.
    fn fits_each(self, is_good: bool) -> bool {
        let parts = match self.kind() {
            Kind::Pattern { parts, .. } => &parts[..],
            Kind::Path { .. } => &[],
            _ => return false,
        };
        let is_all = |part: Code| match part.kind() {
            Kind::Binding { inner, .. } => inner.is_none(),
            _ => matches!(part.text(), "_" | ".." | "()"),
        };
        self.is_for_good() == Some(is_good)
            && self.is_of_usual_enum()
            && parts.iter().all(|&part| is_all(self.at(part)))
    }
}

/// The same for where a `Result` comes from. For `save().await.map_err(..)` and for a variable with
/// it, that is the `save()`. If `save().err()` is a `Some`, then the `save()` is an `Err`.
fn first_result(outcome: Outcome<'_>) -> Outcome<'_> {
    /// How many steps to go. Real code has a few.
    const MAX: usize = 50;

    let (mut at, mut is_good) = outcome;
    for _ in 0..MAX {
        let next = match *at.kind() {
            Kind::Await { value } | Kind::Borrow { value, .. } => Some(at.at(value)),
            Kind::MethodCall { receiver, .. } if at.name() == "err" && !at.is_own_method() => {
                is_good = !is_good;
                Some(at.at(receiver))
            }
            Kind::MethodCall { receiver, .. } => {
                let is_same = matches!(
                    at.gives(),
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
    (at, is_good)
}

impl<'a> Condition<'a> {
    /// What this says about a value.
    fn outcome(&self) -> Option<Outcome<'a>> {
        let Condition {
            code, about, is, ..
        } = *self;
        let pattern = match *code.kind() {
            Kind::LetCondition { pattern, .. } | Kind::Let { pattern, .. } => code.at(pattern),
            Kind::OrReturn { .. } => return Some((about, true)),
            Kind::MethodCall { .. } => {
                let is_good = match (code.name(), is) {
                    ("is_ok" | "is_some", _) => is,
                    ("is_err" | "is_none", _) => !is,
                    // With the other answer, nobody knows what the closure said.
                    ("is_ok_and" | "is_some_and", true) | ("is_none_or", false) => true,
                    ("is_err_and", true) => false,
                    _ => return None,
                };
                let on = code.receiver()?;
                return (!code.is_own_method()).then_some((on, is_good));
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
        let options = match pattern.kind() {
            Kind::AnyOf { options } => options.iter().map(|&option| pattern.at(option)).collect(),
            _ => vec![pattern],
        };
        let is_good = |is_good: bool| match is {
            true => options.iter().all(|one| one.is_for_good() == Some(is_good)),
            // If no `Err` fits, it is an `Ok`.
            false => options.iter().any(|one| one.fits_each(!is_good)),
        };
        let is_good = [true, false].into_iter().find(|&good| is_good(good))?;
        Some((about, is_good))
    }
}
