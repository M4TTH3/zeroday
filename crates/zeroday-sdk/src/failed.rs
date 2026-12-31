use zeroday_ast::Gives;

use crate::{Code, Condition, Kind};

/// What a value was.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Was {
    /// An `Ok` or a `Some`.
    Good,
    Err,
    /// There was nothing, as at the end of a list. That is no error.
    None,
}

type Outcome<'a> = (Code<'a>, Was);

impl<'a> Code<'a> {
    /// The calls and values that surely gave an error each time this code runs, such as the `save()`
    /// around `if let Err(e) = save() { log(e); }`, for the `log`.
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
    /// It knows `Err(..)` in patterns, what is left after `Ok(..)`, `is_err()` and the like,
    /// `unwrap_err()`, `err()`, and closures as in `save().map_err(|e| ..)`. For
    /// `let saved = save();`, it gives the `save()`. It is empty if this code can also run without an
    /// error, and if nobody knows.
    ///
    /// A `None` is no error, as in `let Some(job) = jobs.pop() else { break };`, where the list is
    /// just empty. If somebody makes an error out of it, that is in the list, such as the
    /// `find(id).ok_or(Missing)` in `if let Err(e) = find(id).ok_or(Missing) { log(e); }`. To find
    /// code after a `None`, look at [`Code::conditions`]. For the opposite of an error, see
    /// [`Code::is_after_success_of`].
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
        let closures = self.around().filter_map(Code::outcome_in_closure);
        let mut found: Vec<Code> = Vec::new();
        for outcome in by_question.chain(unwrapped).chain(closures) {
            if let (value, Was::Err) = first_result(outcome)
                && !found.contains(&value)
            {
                found.push(value);
            }
        }
        found
    }

    /// What is known about the `x` after `x.unwrap()` and `x.unwrap_err()`.
    fn outcome_after_unwrap(self) -> Option<Outcome<'a>> {
        let was = match self.name() {
            "expect_err" | "unwrap_err" if !self.is_own_method() => Was::Err,
            _ if self.gives() == Some(Gives::Inside) => Was::Good,
            _ => return None,
        };
        Some((self.receiver()?, was))
    }

    /// What the `x` in `x.ok()`, `x.err()` or `x.map_err(..)` was, if the call gave `was`. `None` if
    /// the call can give something else.
    fn outcome_before(self, was: Was) -> Option<Was> {
        let gives = self.gives();
        let makes_error = || match self.name() {
            "ok_or" | "ok_or_else" => true,
            "context" | "with_context" | "wrap_err" | "wrap_err_with" => {
                self.receiver().is_some_and(Code::is_option)
            }
            _ => false,
        };
        Some(match (self.name(), was) {
            ("err", _) if self.is_own_method() => return None,
            ("err", Was::Good) => Was::Err,
            ("err", _) => Was::Good,
            ("ok", Was::None) if gives.is_some() => Was::Err,
            (_, Was::Err) if gives == Some(Gives::OtherError) && makes_error() => Was::None,
            _ => match gives? {
                Gives::Same | Gives::Itself | Gives::Around | Gives::OtherError => was,
                _ => return None,
            },
        })
    }

    /// What is known about the `x` in a closure as in `x.map_err(|e| ..)`.
    fn outcome_in_closure(self) -> Option<Outcome<'a>> {
        let (on, is_good) = self.runs_for()?;
        let was = match self.parent()?.name() {
            _ if is_good => Was::Good,
            "ok_or_else" => Was::None,
            // The one of an `Option` gets nothing.
            "map_or_else" | "or_else" | "unwrap_or_else" if self.params().is_empty() => Was::None,
            "with_context" | "wrap_err_with" if on.is_option() => Was::None,
            _ => Was::Err,
        };
        Some((on, was))
    }

    fn is_option(self) -> bool {
        let ty = self.type_of();
        ty.is_some_and(|ty| ty.name.ends_with("Option"))
    }

    /// What a value was if this pattern fits.
    fn outcome_if_it_fits(self) -> Option<Was> {
        Some(match (self.is_for_good()?, self.variant().name()) {
            (true, _) => Was::Good,
            (false, "None") => Was::None,
            (false, _) => Was::Err,
        })
    }

    /// What a value was if this pattern does not fit. After an `Ok(..)` it is an `Err`. After an
    /// `Ok(5)`, nobody knows.
    fn outcome_if_not(self) -> Option<Was> {
        self.fits_each()
            .then(|| match self.variant().name() {
                "Ok" => Some(Was::Err),
                "Some" => Some(Was::None),
                "Err" | "None" => Some(Was::Good),
                _ => None,
            })
            .flatten()
    }

    /// Whether a pattern fits every `Ok(..)`, or every value of another variant.
    fn fits_each(self) -> bool {
        let parts = match self.kind() {
            Kind::Pattern { parts, .. } => &parts[..],
            Kind::Path { .. } => &[],
            _ => return false,
        };
        let is_all = |part: Code| match part.kind() {
            Kind::Binding { inner, .. } => inner.is_none(),
            _ => matches!(part.text(), "_" | ".." | "()"),
        };
        self.is_of_usual_enum() && parts.iter().all(|&part| is_all(self.at(part)))
    }
}

/// The same for where a `Result` comes from. For `save().await.map_err(..)` and for a variable with
/// it, that is the `save()`. If `save().err()` is a `Some`, then the `save()` is an `Err`, and so it
/// is if `save().ok()` is a `None`.
fn first_result(outcome: Outcome<'_>) -> Outcome<'_> {
    /// How many steps to go. Real code has a few.
    const MAX: usize = 50;

    let (mut at, mut was) = outcome;
    // The last call that made an error out of a `None`.
    let mut made = None;
    for _ in 0..MAX {
        let next = match *at.kind() {
            Kind::Await { value } | Kind::Borrow { value, .. } => Some(at.at(value)),
            Kind::MethodCall { receiver, .. } => at.outcome_before(was).map(|before| {
                if (before, was) == (Was::None, Was::Err) {
                    made = Some(at);
                }
                was = before;
                at.at(receiver)
            }),
            Kind::Path { .. } => at.only_value(),
            _ => None,
        };
        match next {
            Some(next) => at = next,
            None => break,
        }
    }
    match made {
        Some(made) if was != Was::Err => (made, Was::Err),
        _ => (at, was),
    }
}

impl<'a> Condition<'a> {
    /// What this says about a value.
    fn outcome(&self) -> Option<Outcome<'a>> {
        let Condition {
            code, about, is, ..
        } = *self;
        let pattern = match *code.kind() {
            Kind::LetCondition { pattern, .. } | Kind::Let { pattern, .. } => code.at(pattern),
            Kind::OrReturn { .. } => return Some((about, Was::Good)),
            Kind::MethodCall { .. } => {
                let was = match (code.name(), is) {
                    ("is_ok" | "is_some", true) | ("is_err" | "is_none", false) => Was::Good,
                    ("is_ok", false) | ("is_err", true) => Was::Err,
                    ("is_some", false) | ("is_none", true) => Was::None,
                    // With the other answer, nobody knows what the closure said.
                    ("is_ok_and" | "is_some_and", true) | ("is_none_or", false) => Was::Good,
                    ("is_err_and", true) => Was::Err,
                    _ => return None,
                };
                let on = code.receiver()?;
                return (!code.is_own_method()).then_some((on, was));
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
        let was = match is {
            true => {
                let first = options.first()?.outcome_if_it_fits();
                let is_same = |one: &Code| one.outcome_if_it_fits() == first;
                first.filter(|_| options.iter().all(is_same))
            }
            false => options.iter().find_map(|one| one.outcome_if_not()),
        };
        Some((about, was?))
    }
}
