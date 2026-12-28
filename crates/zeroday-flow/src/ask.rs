//! What a rule asks for.

/// A function or method, found by its name. Made with [`call`] or [`method`].
#[derive(Clone, Debug, PartialEq)]
pub struct Function {
    pub(crate) name: &'static str,
    /// Whether any type may have the method.
    pub(crate) is_method: bool,
    pub(crate) after: Option<&'static str>,
}

/// A function such as `sqlx::query`, also if it was imported under another name.
///
/// The end of the full name has to match. Start with `crate::` for a function of
/// your own project. If a setting that can hide a bug has such a name and nobody
/// calls it, the manifest says so. `Store::save` also finds `x.save()` if we can tell that `x`
/// is a `Store`.
pub fn call(name: &'static str) -> Function {
    Function {
        name,
        is_method: false,
        after: None,
    }
}

/// Every `x.name()`, whatever the type of `x` is.
pub fn method(name: &'static str) -> Function {
    Function {
        is_method: true,
        ..call(name)
    }
}

impl Function {
    /// Only counts if the `x` in `x.name()` comes from a call to this function.
    /// `method("arg").after("Command::new")` finds
    /// `Command::new("ls").arg("-l")`, also with other calls in between.
    pub fn after(self, name: &'static str) -> Self {
        Function {
            after: Some(name),
            ..self
        }
    }

    /// One of its arguments, counted from 0. The `x` in `x.name()` does not
    /// count.
    pub fn arg(self, number: usize) -> Argument {
        Argument {
            function: self,
            number,
        }
    }
}

impl From<&'static str> for Function {
    /// The same as [`call`].
    fn from(name: &'static str) -> Self {
        call(name)
    }
}

/// An argument of a function. Made with [`Function::arg`].
#[derive(Clone, Debug, PartialEq)]
pub struct Argument {
    pub(crate) function: Function,
    pub(crate) number: usize,
}

/// Where untrusted data comes from. Either [`web_request_params`],
/// [`input_of_type`], or what a [`Function`] gives back.
#[derive(Clone, Debug, PartialEq)]
pub struct Source(pub(crate) Origin);

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Origin {
    WebRequest,
    InputOfType(&'static str),
    Function(Function),
}

impl From<Function> for Source {
    fn from(function: Function) -> Self {
        Source(Origin::Function(function))
    }
}

/// Everything a visitor of a website can choose. That is each input of a
/// function or closure with a type such as `Query<Params>` or `Json<User>` from
/// a well known web framework.
pub fn web_request_params() -> Source {
    Source(Origin::WebRequest)
}

/// Each input of a function or closure with this type, such as your own
/// `crate::web::SignedJson`.
pub fn input_of_type(name: &'static str) -> Source {
    Source(Origin::InputOfType(name))
}

/// Where untrusted data does harm. For a [`Function`] that is any of its
/// arguments, and for an [`Argument`] only that one.
#[derive(Clone, Debug, PartialEq)]
pub struct Sink {
    pub(crate) function: Function,
    /// `None` for all of them.
    pub(crate) argument: Option<usize>,
}

impl From<Function> for Sink {
    fn from(function: Function) -> Self {
        Sink {
            function,
            argument: None,
        }
    }
}

impl From<Argument> for Sink {
    fn from(argument: Argument) -> Self {
        Sink {
            function: argument.function,
            argument: Some(argument.number),
        }
    }
}

/// What makes data safe. Either [`parse_to_number`], or a [`Function`] with a
/// safe result.
#[derive(Clone, Debug, PartialEq)]
pub struct Cleaner(pub(crate) Clean);

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Clean {
    Numbers,
    Function(Function),
}

impl From<Function> for Cleaner {
    fn from(function: Function) -> Self {
        Cleaner(Clean::Function(function))
    }
}

/// Numbers and other values that cannot hold any text somebody wants, such as a
/// `bool`, a `Uuid` or an enum without data. We have to know the type, as in
/// `x.parse::<i64>()` or `let id: i64`.
pub fn parse_to_number() -> Cleaner {
    Cleaner(Clean::Numbers)
}

/// How closely to look at the functions on the way.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Speed {
    Fast,
    #[default]
    Normal,
    Precise,
}

/// What to follow, from where to where.
///
/// ```
/// use zeroday_flow::{Taint, call, parse_to_number, web_request_params};
///
/// let sql = Taint::new()
///     .source(web_request_params())
///     .sink(call("sqlx::query").arg(0))
///     .cleaned_by(parse_to_number());
/// ```
///
/// When data goes into a function, the first of these decides what comes out:
///
/// 1. What you say about it here.
/// 2. Its code, if it is in the project.
/// 3. What we know about well known libraries.
/// 4. A guess that the data comes out unchanged. The route shows each guess.
#[derive(Clone, Debug, Default)]
pub struct Taint {
    pub(crate) sources: Vec<Source>,
    pub(crate) sinks: Vec<Sink>,
    pub(crate) cleaners: Vec<Cleaner>,
    pub(crate) checks: Vec<Function>,
    pub(crate) passes: Vec<(Function, Vec<usize>)>,
    pub(crate) speed: Speed,
    pub(crate) unknown_is_clean: bool,
    pub(crate) no_library_sinks: bool,
}

impl Taint {
    /// Follows nothing yet. Add at least one source and one sink.
    pub fn new() -> Self {
        Self::default()
    }

    /// Where untrusted data comes from.
    pub fn source(mut self, source: impl Into<Source>) -> Self {
        self.sources.push(source.into());
        self
    }

    /// Where it does harm.
    ///
    /// If we know the function, dangerous functions of the same kind are added.
    /// With `sqlx::query`, those are the ones that run SQL in other libraries.
    /// [`Taint::without_library_data`] turns that off.
    pub fn sink(mut self, sink: impl Into<Sink>) -> Self {
        self.sinks.push(sink.into());
        self
    }

    /// What makes it safe for these sinks.
    pub fn cleaned_by(mut self, cleaner: impl Into<Cleaner>) -> Self {
        self.cleaners.push(cleaner.into());
        self
    }

    /// Does not look into other functions, and assumes that data comes out of
    /// them unchanged. The fastest, with the most false alarms. It also misses
    /// a sink that is in another function.
    pub fn fast(mut self) -> Self {
        self.speed = Speed::Fast;
        self
    }

    /// Reads each function once. This is the default.
    pub fn normal(mut self) -> Self {
        self.speed = Speed::Normal;
        self
    }

    /// Reads a function again for each set of `true` and `false` it is called
    /// with. The slowest, with the fewest false alarms.
    pub fn precise(mut self) -> Self {
        self.speed = Speed::Precise;
        self
    }

    /// A function that says whether its arguments are safe. With `is_allowed`,
    /// `x` is safe inside `if is_allowed(&x)` and after `is_allowed(&x)?`.
    pub fn trusted_check(mut self, check: impl Into<Function>) -> Self {
        self.checks.push(check.into());
        self
    }

    /// Only these arguments of a function reach its result, counted from 0. For
    /// a method, 0 is the `x` in `x.name()`.
    pub fn only_passes(mut self, function: impl Into<Function>, arguments: &[usize]) -> Self {
        self.passes.push((function.into(), arguments.to_vec()));
        self
    }

    /// Assumes that a function we cannot read gives a safe result. This hides
    /// the most, so it can also hide real bugs.
    pub fn unknown_is_clean(mut self) -> Self {
        self.unknown_is_clean = true;
        self
    }

    /// Only uses the sinks you named.
    pub fn without_library_data(mut self) -> Self {
        self.no_library_sinks = true;
        self
    }

    /// Settings that can hide a bug if they are wrong, as text.
    pub fn risky_settings(&self) -> Vec<String> {
        let named = self.risky_functions();
        let mut all: Vec<String> = named
            .map(|(setting, function)| format!("{setting} {}", function.name))
            .collect();
        all.extend((self.speed == Speed::Fast).then(|| "fast".to_owned()));
        all.extend(self.unknown_is_clean.then(|| "unknown_is_clean".to_owned()));
        all.extend(
            self.no_library_sinks
                .then(|| "without_library_data".to_owned()),
        );
        all
    }

    /// The functions in those settings.
    pub(crate) fn risky_functions(&self) -> impl Iterator<Item = (&'static str, &Function)> {
        let cleaners = self.cleaners.iter().filter_map(|cleaner| match &cleaner.0 {
            Clean::Function(function) => Some(("cleaned_by", function)),
            Clean::Numbers => None,
        });
        let checks = self.checks.iter().map(|check| ("trusted_check", check));
        let passes = self.passes.iter().map(|(f, _)| ("only_passes", f));
        cleaners.chain(checks).chain(passes)
    }

    /// The same without any setting that can hide something.
    pub fn strict(mut self) -> Self {
        self.cleaners.retain(|cleaner| cleaner.0 == Clean::Numbers);
        self.checks.clear();
        self.passes.clear();
        self.speed = Speed::Normal;
        self.unknown_is_clean = false;
        self.no_library_sinks = false;
        self
    }
}
