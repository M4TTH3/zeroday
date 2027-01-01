//! What a rule asks for.

use std::collections::{BTreeSet, HashSet};
use std::panic::Location;
use std::path::Path;
use std::sync::Arc;

use zeroday_ast::{Concept, Place, Project, check_name};

use crate::numbers::NumbersRead;

/// A function, method or macro, found by its name. Made with [`call`] or [`method`]. It
/// can also be code that you found by yourself with `any_of`.
#[derive(Clone, Debug, PartialEq)]
pub struct Function {
    pub(crate) called: Called,
    pub(crate) after: Option<&'static str>,
    /// If it is one of the project's own, the calls that can go to it. This is looked up
    /// before the data is followed.
    pub(crate) own: Option<Arc<Picked>>,
    pub(crate) fit: NameFit,
}

/// How well a name in the code has to fit the one in a rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NameFit {
    /// It can be that one, as for a source or a sink. This misses less.
    Possible,
    /// Nothing else has this name, as for all that makes data safe.
    Sure,
    /// The same, and it is the whole name. That is for the library files of a user, which count in
    /// every rule.
    Exact,
}

impl NameFit {
    /// Whether some code has the name.
    pub fn is_named(self, project: &Project, code: Place, name: &str) -> bool {
        match self {
            NameFit::Possible => project.is_named(code, name),
            NameFit::Sure => project.is_surely_named(code, name),
            NameFit::Exact => project.is_exactly_named(code, name),
        }
    }

    /// The same for a full name.
    pub fn fits(self, project: &Project, full_name: &str, name: &str) -> bool {
        match self {
            NameFit::Possible => project.name_ends_with(full_name, name),
            NameFit::Sure => project.is_surely(full_name, name),
            NameFit::Exact => project.is_exactly(full_name, name),
        }
    }

    /// Everything in the project with this name.
    pub fn all(self, project: &Project, name: &str) -> Vec<Place> {
        match self {
            NameFit::Possible => project.named(name),
            NameFit::Sure => project.surely_named(name),
            NameFit::Exact => project.exactly_named(name),
        }
    }
}

/// How to find it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Called {
    /// By the end of its full name.
    Name(&'static str),
    /// By the name of a method, whatever type has it.
    Method(&'static str),
    /// See [`field`].
    Field(&'static str),
    /// The rule found this code by itself, and passed it to `any_of` in this line.
    AnyOf(Arc<[Place]>, &'static Location<'static>),
    /// The same with `value_of`.
    ValueOf(Arc<[Place]>, &'static Location<'static>),
    /// The code for one of the last two, for a macro, or for the inputs of functions. It
    /// is looked up before the data is followed.
    Picked(Arc<Picked>),
}

/// The places a rule means.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Picked {
    /// How the rule calls it.
    pub label: String,
    /// Whether it can only be code of this project, so there is a mistake if it is empty.
    pub is_own: bool,
    pub sure: HashSet<Place>,
    /// Where it can also be something else, because we do not know a type.
    pub maybe: HashSet<Place>,
    /// Calls where it is about what they give back, and not about what goes in.
    pub results: HashSet<Place>,
    /// Where a function returns with an error, as the `?` in `load()?`. Only if the rule follows
    /// errors.
    pub errors: HashSet<Place>,
}

impl Picked {
    pub fn new(label: String, is_own: bool) -> Self {
        Picked {
            label,
            is_own,
            sure: HashSet::new(),
            maybe: HashSet::new(),
            results: HashSet::new(),
            errors: HashSet::new(),
        }
    }

    pub fn has(&self, place: Place) -> bool {
        self.sure.contains(&place) || self.maybe.contains(&place)
    }

    /// Adds some code because of its value.
    pub fn add_value(&mut self, project: &Project, place: Place) {
        match project.file(place.file).tree.call(place.node).is_some() {
            true => self.results.insert(place),
            false => self.sure.insert(place),
        };
    }

    /// Adds everything of another one.
    pub fn add_all(&mut self, other: Picked) {
        self.sure.extend(other.sure);
        self.maybe.extend(other.maybe);
        self.results.extend(other.results);
        self.errors.extend(other.errors);
    }

    /// Whether it is about the value of this code.
    pub fn has_value(&self, project: &Project, place: Place) -> bool {
        match project.file(place.file).tree.call(place.node).is_some() {
            true => self.results.contains(&place),
            false => self.has(place),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.sure.is_empty() && self.maybe.is_empty() && self.results.is_empty()
    }
}

/// A function such as `sqlx::query`, also if it was imported under another name. With a
/// `!` at the end it is a macro, such as `tracing::info!`. Its text is argument 0, if there is no
/// `target: "audit"` or `id = 1` before it.
///
/// The end of the full name has to match. `Store::save` also finds `x.save()` if
/// we can tell that `x` is a `Store`.
///
/// Start with `crate::` for a function of your own project. It can also be the name that a
/// `use` gives it. As a source or a sink, it is then also found in `x.save()` if nobody
/// wrote down what `x` is, and for the method of a trait, in each type with the trait. With
/// more than 16 methods of that name it is not, and the manifest lists the name. If there is
/// no such function, because it has a new name for example, the manifest says so.
///
/// Where it makes data safe, the type has to be written down, and a `use` only counts if it
/// is `pub` and nothing else can have the name.
///
/// # Panics
///
/// If nothing can have this name.
#[track_caller]
pub fn call(name: &'static str) -> Function {
    check_name(name.strip_suffix('!').unwrap_or(name));
    Function::new(Called::Name(name))
}

/// Every `x.name()`, whatever the type of `x` is.
///
/// # Panics
///
/// If no method can have this name.
#[track_caller]
pub fn method(name: &'static str) -> Function {
    check_name(name);
    assert!(
        !name.contains("::"),
        "a method has no type in its name. Use call({name:?}) for the one of a type"
    );
    Function::new(Called::Method(name))
}

/// A field of a struct, such as `crate::User::email`.
///
/// As a source, it is every place that reads it. That is also so if all of `user` goes
/// into a function that we cannot read, as in `log(&user)`, or a value with a `User` in
/// it. As a sink, it is every place that writes to it with `=`, in `User { email }`, or
/// with a method such as `push_str`.
///
/// In a type like `struct Token(String)`, the name is a number, as in
/// `crate::Token::0`.
///
/// If nobody wrote down the type of `x`, then `x.email` is a source and a sink too.
///
/// # Panics
///
/// If no field can have this name.
#[track_caller]
pub fn field(name: &'static str) -> ValueOf {
    check_name(name);
    ValueOf(Function::new(Called::Field(name)))
}

/// The value of some code, so it has no arguments. Made with [`field`] or [`value_of`].
#[derive(Clone, Debug, PartialEq)]
pub struct ValueOf(Function);

/// Any code that a rule found by itself.
///
/// A function stands for every call to it. As a sink, a call is about what goes into it, so
/// use [`value_of`] for what comes out, such as the `load(id)` in `load(id).len()`. An input of
/// a function can only be a source. For anything else it is about the value, or about what is
/// written for an `Assign`.
#[track_caller]
pub fn any_of(places: impl IntoIterator<Item = Place>) -> Function {
    let places = places.into_iter().collect();
    Function::new(Called::AnyOf(places, Location::caller()))
}

/// What some code gives, that a rule found by itself. For a function or closure as a sink,
/// that is everything it returns. Errors only count with [`Taint::through_errors`].
#[track_caller]
pub fn value_of(places: impl IntoIterator<Item = Place>) -> ValueOf {
    let places = places.into_iter().collect();
    ValueOf(Function::new(Called::ValueOf(places, Location::caller())))
}

/// Every input of these functions and closures, but not `self`.
#[track_caller]
pub fn inputs_of(functions: impl IntoIterator<Item = Place>) -> Source {
    let functions = functions.into_iter().collect();
    Source(Origin::InputsOf(functions, Location::caller()))
}

impl Function {
    pub(crate) fn new(called: Called) -> Self {
        Function {
            called,
            after: None,
            own: None,
            fit: NameFit::Possible,
        }
    }

    /// Some code of the project.
    pub(crate) fn found(picked: Picked) -> Self {
        Function::new(Called::Picked(Arc::new(picked)))
    }

    /// How the rule calls it.
    pub(crate) fn label(&self) -> String {
        match &self.called {
            Called::Name(name) | Called::Method(name) | Called::Field(name) => (*name).to_owned(),
            Called::AnyOf(_, line) => label("any_of", line),
            Called::ValueOf(_, line) => label("value_of", line),
            Called::Picked(picked) => picked.label.clone(),
        }
    }

    /// The code, if the rule found it by itself.
    pub(crate) fn picked(&self) -> Option<&Picked> {
        match &self.called {
            Called::Picked(picked) => Some(picked),
            _ => None,
        }
    }

    /// Only counts if the `x` in `x.name()` comes from a call to this function.
    /// `method("arg").after("Command::new")` finds
    /// `Command::new("ls").arg("-l")`, also with other calls in between.
    pub fn after(self, name: &'static str) -> Self {
        Function {
            after: Some(name),
            ..self
        }
    }

    /// One of its arguments, counted from 0. The `x` in `x.name()` does not count, and
    /// neither does the one in `Store::name(x)` if `Store` is yours. For a type of a
    /// library, that `x` is number 0.
    pub fn arg(self, number: usize) -> Argument {
        Argument {
            function: self,
            which: Which::Number(number),
        }
    }

    /// The `x` in `x.name()`.
    pub fn receiver(self) -> Argument {
        Argument {
            function: self,
            which: Which::Receiver,
        }
    }
}

/// Something without a name, by the line of the rule that has it.
pub(crate) fn label(what: &str, line: &Location) -> String {
    let file = Path::new(line.file()).file_name().unwrap_or_default();
    format!("{what} in {}:{}", file.display(), line.line())
}

impl From<&'static str> for Function {
    /// The same as [`call`].
    fn from(name: &'static str) -> Self {
        call(name)
    }
}

/// An argument of a function. Made with [`Function::arg`] or
/// [`Function::receiver`]. A [`Function`] stands for all of its arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct Argument {
    pub(crate) function: Function,
    pub(crate) which: Which,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Which {
    All,
    Receiver,
    /// The value before the dot does not count.
    Number(usize),
    /// The same as a library file counts, where that value is number 0.
    Position(usize),
}

impl<F: Into<Function>> From<F> for Argument {
    fn from(function: F) -> Self {
        Argument {
            function: function.into(),
            which: Which::All,
        }
    }
}

impl From<ValueOf> for Argument {
    fn from(value: ValueOf) -> Self {
        value.0.into()
    }
}

/// Where untrusted data does harm. Either a [`Function`], an [`Argument`] of one, some code with
/// [`field`] or `value_of`, or [`calls_that`].
#[derive(Clone, Debug, PartialEq)]
pub struct Sink(Reached);

#[derive(Clone, Debug, PartialEq)]
enum Reached {
    Argument(Argument),
    Concept(Concept),
}

impl<A: Into<Argument>> From<A> for Sink {
    fn from(argument: A) -> Self {
        Sink(Reached::Argument(argument.into()))
    }
}

/// Every call that does this, in all libraries that zeroday knows and in your own library files. Each
/// of them says which argument it is about.
///
/// ```
/// use zeroday_ast::{Concept, SEND_REQUEST};
/// use zeroday_flow::{Taint, calls_that, web_request_params};
///
/// let forged = Taint::new()
///     .source(web_request_params())
///     .sink(calls_that(SEND_REQUEST));
///
/// // One of your own, which only your library files use.
/// const SPEND_MONEY: Concept = Concept::new("spend-money");
/// let paid = Taint::new()
///     .source(web_request_params())
///     .sink(calls_that(SPEND_MONEY));
/// ```
pub fn calls_that(does: Concept) -> CallsThat {
    CallsThat(does)
}

/// See [`calls_that`].
#[derive(Clone, Copy, Debug)]
pub struct CallsThat(Concept);

impl From<CallsThat> for Sink {
    fn from(calls: CallsThat) -> Self {
        Sink(Reached::Concept(calls.0))
    }
}

/// How the manifest writes a [`calls_that`].
pub(crate) fn label_of(concept: Concept) -> String {
    format!("calls_that({})", concept.name())
}

/// Where untrusted data comes from. Either [`web_request_params`], [`numbers_read`],
/// [`input_of_type`], [`public_inputs`], `inputs_of`, a [`field`], or what a [`Function`] gives
/// back.
///
/// [`numbers_read`]: crate::numbers_read
#[derive(Clone, Debug, PartialEq)]
pub struct Source(pub(crate) Origin);

impl Source {
    fn label(&self) -> String {
        match &self.0 {
            Origin::WebRequest => "web_request_params".to_owned(),
            Origin::Numbers(_) => "numbers_read".to_owned(),
            Origin::InputOfType(ty) => (*ty).to_owned(),
            Origin::PublicInputs => "public_inputs".to_owned(),
            Origin::InputsOf(_, line) => label("inputs_of", line),
            Origin::Function(function) => function.label(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Origin {
    WebRequest,
    Numbers(NumbersRead),
    InputOfType(&'static str),
    PublicInputs,
    /// Every input of these functions, which the rule passed on in this line.
    InputsOf(Arc<[Place]>, &'static Location<'static>),
    Function(Function),
}

impl From<ValueOf> for Source {
    fn from(value: ValueOf) -> Self {
        Source(Origin::Function(value.0))
    }
}

impl From<Function> for Source {
    fn from(function: Function) -> Self {
        Source(Origin::Function(function))
    }
}

/// Everything a visitor of a website can choose. That is each input with a type
/// such as `Query<Params>` or `Json<User>` from a well known web framework. It is
/// also what a framework fills in without such a type, such as `name` for
/// `#[get("/<name>")]`, or `body: String` in a function that is passed to `post`.
/// Your own types with `impl FromRequest` count too.
///
/// `HeaderMap`, `Uri` and `http::Request` are also what a program sends. An input with
/// one of those does not count if only your own code calls the function, unless the
/// value looks like somebody else sent it, as in `log(server.accept()?.headers())`.
pub fn web_request_params() -> Source {
    Source(Origin::WebRequest)
}

/// Each input of a function or closure with this type, such as your own
/// `crate::web::SignedJson`.
///
/// The type can also be a part of the written one, as in `Option<&SignedJson>` or
/// `Vec<SignedJson>`. `has_type` of a rule does not count those, but `has_type_inside` does.
pub fn input_of_type(name: &'static str) -> Source {
    Source(Origin::InputOfType(name))
}

/// Each input of the functions and methods that other packages can call, for rules about what
/// others may do with a library. That goes by `is_exported`, so a `pub` function in a private
/// module only counts if a `pub use` passes it on. `self` does not count.
pub fn public_inputs() -> Source {
    Source(Origin::PublicInputs)
}

/// What makes data safe. Either [`parse_to_number`], a [`field`] that is always safe, a
/// [`Function`] with a safe result, or an [`Argument`] that it fills with something safe, as
/// in `method("refill").arg(0)`.
#[derive(Clone, Debug, PartialEq)]
pub struct Cleaner(pub(crate) Clean);

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Clean {
    Numbers,
    Function(Function),
    /// The function puts something new into this argument.
    Argument(Argument),
}

impl From<ValueOf> for Cleaner {
    fn from(value: ValueOf) -> Self {
        Cleaner(Clean::Function(value.0))
    }
}

impl From<Function> for Cleaner {
    fn from(function: Function) -> Self {
        Cleaner(Clean::Function(function))
    }
}

impl From<Argument> for Cleaner {
    fn from(argument: Argument) -> Self {
        Cleaner(Clean::Argument(argument))
    }
}

/// Numbers and other values that cannot hold text a visitor chose, such as a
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
/// 2. What your own library files say.
/// 3. Its code, if it is in the project.
/// 4. What we know about well known libraries.
/// 5. A guess that the data comes out unchanged. The route shows each guess.
///
/// These settings hide real bugs if they are wrong: `cleaned_by` with a function,
/// `trusted_check`, `trusted_check_of_part`, `only_passes`, `safe_letters`, `fast`, `unknown_is_clean` and
/// `only_named_sinks`. So does taking a source or a sink away from a rule. The
/// manifest lists all of this, and `scan --strict` ignores it. In these settings, a
/// function of your own project needs its full name, such as `crate::db::escape`.
/// `method("escape")` is never one of your own.
#[derive(Clone, Debug, Default)]
pub struct Taint {
    pub(crate) sources: Vec<Source>,
    pub(crate) sinks: Vec<Argument>,
    /// The sinks by what they do. See [`calls_that`].
    pub(crate) concepts: Vec<Concept>,
    pub(crate) cleaners: Vec<Cleaner>,
    pub(crate) checks: Vec<Argument>,
    /// See [`Taint::trusted_check_of_part`].
    pub(crate) part_checks: Vec<Argument>,
    pub(crate) passes: Vec<Argument>,
    pub(crate) speed: Speed,
    pub(crate) unknown_is_clean: bool,
    pub(crate) every_source: bool,
    pub(crate) through_errors: bool,
    pub(crate) through_fields: bool,
    pub(crate) no_library_sinks: bool,
    pub(crate) safe_letters: Option<String>,
    /// What a rule had, until somebody changed it.
    lost_sources: Vec<Source>,
    lost_sinks: Vec<Argument>,
    lost_concepts: Vec<Concept>,
    /// See [`Taint::names_so_far_are_from_libraries`].
    pub(crate) library_names: BTreeSet<String>,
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

    /// Where it does harm. For a [`Function`] that is any of its arguments, but
    /// not the `x` in `x.name()`.
    ///
    /// If we know the function, dangerous functions of the same kind are added.
    /// With `sqlx::query`, those are the ones that run SQL in other libraries. With
    /// `std::fs::File::open`, they only read a file or folder, and with
    /// `std::fs::File::create`, they can change it.
    /// [`Taint::only_named_sinks`] turns that off.
    ///
    /// [`calls_that`] asks for every call that does something, whatever library it is from.
    pub fn sink(mut self, sink: impl Into<Sink>) -> Self {
        match sink.into().0 {
            Reached::Argument(argument) => self.sinks.push(argument),
            Reached::Concept(concept) => self.concepts.push(concept),
        }
        self
    }

    /// What makes it safe for these sinks. Write the full name of a function,
    /// because `call("escape")` finds the `escape` of any library.
    ///
    /// `method("refill").arg(0)` is for a function that replaces what was in this argument.
    /// That only works for a whole variable, as in `pool.refill(&mut key)`, and not for
    /// `&mut key[..4]`.
    ///
    /// A place that is both a sink and safe is no sink, such as the `n` in `data[n]` with
    /// `sink(value_of(indexes)).cleaned_by(value_of(cx.limited_numbers()))`.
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

    /// A function that gives `true`, `Ok` or `Some` if its arguments are safe, or
    /// only one of them. With `is_allowed`, `x` is safe inside
    /// `if is_allowed(&x)`, after `is_allowed(&x)?`, and in what
    /// `is_allowed(&x).then_some(x)` gives. The answer can also be in a variable first. It does
    /// not count in `list.filter(is_allowed)`.
    ///
    /// For `can_read(&user, &path)`, use `call("can_read").arg(1)`. Otherwise the
    /// `user` counts as safe too.
    ///
    /// With `any_of`, it can also be an `a == b` or `a != b` that you found. Then both sides
    /// are safe where they are the same. It cannot be an `a > b`, because nobody knows if a yes is
    /// good, and for which side. The manifest says so if a rule tries it. Find the values that are
    /// fine with `Code::comparisons` instead, and use [`Taint::cleaned_by`] with their `value_of`.
    pub fn trusted_check(mut self, check: impl Into<Argument>) -> Self {
        self.checks.push(check.into());
        self
    }

    /// Like [`Taint::trusted_check`], for a check that only looks at a part. After
    /// `if file.owner != user.id { return; }`, all of `file` is safe, and not only
    /// `file.owner`. The same goes for `file.owner()` and `file.owner.0`.
    ///
    /// For a comparison with the visitor, `ProjectCx::compared_with` finds these.
    pub fn trusted_check_of_part(mut self, check: impl Into<Argument>) -> Self {
        self.part_checks.push(check.into());
        self
    }

    /// Only this argument of a function reaches its result, as in
    /// `only_passes(call("crate::like").arg(1))`. Use it again for a second one.
    pub fn only_passes(mut self, argument: impl Into<Argument>) -> Self {
        self.passes.push(argument.into());
        self
    }

    /// Says that a text is safe if it can only have letters, digits and these characters.
    /// With `safe_letters("-_")`, `name` is safe after
    /// `if !name.chars().all(|c| c.is_alphanumeric() || c == '-') { return; }`, and so is
    /// what comes out of a `filter` with such a test.
    pub fn safe_letters(mut self, others: &str) -> Self {
        self.safe_letters = Some(others.to_owned());
        self
    }

    /// Assumes that a function we cannot read gives a safe result. This hides
    /// the most, so it can also hide real bugs.
    pub fn unknown_is_clean(mut self) -> Self {
        self.unknown_is_clean = true;
        self
    }

    /// Gives a route from each source to each sink. Without this, two sources that meet, as in
    /// `format!("{a}{b}")`, can have one route together. That is enough to report the sink, but
    /// not for a rule that asks which data gets there, or that leaves out some routes afterwards.
    /// It takes longer.
    pub fn every_source(mut self) -> Self {
        self.every_source = true;
        self
    }

    /// Also follows what somebody puts into an error, as in `Err(Fault::Database(text))`.
    ///
    /// Without this, an error is a message, and nothing in there counts as data. With it, the data
    /// goes on to `Err(e)`, `map_err(|e| ..)`, `unwrap_err()` and similar methods, and through `?`
    /// with your own `impl From`. It also gets into macros such as `bail!`. What is in the `Ok`
    /// does not get into the error, and the other way around.
    ///
    /// A function or closure in a [`value_of`] then also gives its errors. So this finds secrets
    /// that a caller can read, whether all went well or not:
    ///
    /// ```
    /// # use zeroday_ast::Place;
    /// use zeroday_flow::{Taint, call, value_of};
    ///
    /// # let handlers: Vec<Place> = Vec::new();
    /// let shown = Taint::new()
    ///     .source(call("crate::config::password"))
    ///     .sink(value_of(handlers))
    ///     .through_errors();
    /// ```
    ///
    /// If a function of a library fails, its error counts where your code names it, as in
    /// `lib::parse(text).map_err(|e| Fault(e.to_string()))`. A plain `lib::parse(text)?` does not
    /// give the `text` away.
    ///
    /// The text of your own error only has what its `Display` shows. After
    /// `#[error("try again")] Text(String)`, nothing of the `String` is in `e.to_string()`, but
    /// `{e:?}` still has it. This knows `#[error(..)]` of `thiserror`, `#[display(..)]` of
    /// `derive_more`, the docs with `displaydoc`, and an `impl` that somebody wrote. If another
    /// library writes the text, all fields count. If it does not know the case, the texts of all
    /// cases count.
    ///
    /// It does not see an error that your own `macro_rules` returns, one that a library makes, as
    /// in `BadNameSnafu { name }.fail()`, and one in a `Result` that goes through a channel or
    /// `partition(Result::is_ok)`.
    pub fn through_errors(mut self) -> Self {
        self.through_errors = true;
        self
    }

    /// Also follows data that one function puts into a field and another one reads, if no code
    /// of the project calls both. In a library, only its users do that. In a web server, `main`
    /// makes the `App`, and `ping(State(app): State<App>)` gets it from the server.
    ///
    /// ```
    /// use zeroday_flow::{Taint, call, numbers_read};
    ///
    /// // Finds `reserve(self.end)` in `Header::load`, after `Header { end: data.get_u64() }` in
    /// // `Header::read`.
    /// let sizes = Taint::new()
    ///     .source(numbers_read())
    ///     .sink(call("reserve"))
    ///     .through_fields();
    /// ```
    ///
    /// The route has all steps, and says where it goes through a field. This finds more, but
    /// also more that is wrong. It does not know which `Header` it is, or whether somebody looks
    /// at the field in between. If several sources fill one field, only the one with the
    /// shortest route counts. The search takes several times as long.
    ///
    /// It goes by the type of the inputs. The `Header` can also be in another type of yours, or in
    /// any type of a library. That is not so for a `Json<Header>`, which a visitor sends, a
    /// `Sender<Header>`, which only takes one, and an `Id<Header>`. If types hold each other, as in a
    /// syntax tree, an input can have more than 20 fields with data. Then it only tells those apart
    /// that the function names, or a short one that it calls, and may find too much.
    ///
    /// It misses a type parameter `T: HasHeader`, a function that makes a `Header`, a type that a
    /// macro makes, a `static`, and data that is more than three fields away from the input. An item
    /// of a map or a tuple and the value in a case of an enum count as one more field. If the whole
    /// `Header` is made out of data, as in `serde_json::from_str(&text)`, nobody knows which field
    /// has what, so none is filled.
    ///
    /// A client in a field leads to its answer, to the token in there, and then to everything
    /// that has a token. So a field does not count if a library only borrows a client, a pool or a
    /// connection for it, as in `Token { text: code.exchange(&client).await }`. In
    /// `Retry::from(&client)`, the client is still there. All other types are data, also those that
    /// we do not know. From one field on to the next, a function that we cannot read never counts.
    /// [`Route::guesses`](crate::Route::guesses) has the guesses that are left, and
    /// [`unknown_is_clean`](Taint::unknown_is_clean) follows none.
    pub fn through_fields(mut self) -> Self {
        self.through_fields = true;
        self
    }

    /// Only uses the sinks that you named, and not those like them in other libraries.
    pub fn only_named_sinks(mut self) -> Self {
        self.no_library_sinks = true;
        self
    }

    /// Says that all names so far are from libraries. The project can be one of those, in a
    /// version that does not have all of them. Then a name that is missing is no mistake.
    #[doc(hidden)]
    pub fn names_so_far_are_from_libraries(mut self) -> Self {
        let functions = self.functions().map(|(_, function)| function.label());
        let sources = self.sources.iter().map(Source::label);
        self.library_names = functions.chain(sources).collect();
        self
    }

    /// Remembers which sources and sinks somebody took away from a rule. They are listed
    /// like other settings that can hide a bug, and [`Options::is_strict`] brings them
    /// back.
    ///
    /// [`Options::is_strict`]: crate::Options::is_strict
    #[doc(hidden)]
    pub fn changed_from(mut self, before: Taint) -> Self {
        let mut sources = before.sources;
        sources.retain(|source| !self.sources.contains(source));
        let mut sinks = before.sinks;
        sinks.retain(|sink| !self.sinks.contains(sink));
        let mut concepts = before.concepts;
        concepts.retain(|concept| !self.concepts.contains(concept));
        self.lost_sources = sources;
        self.lost_sinks = sinks;
        self.lost_concepts = concepts;
        self
    }

    /// Settings that can hide a bug if they are wrong, as text.
    pub(crate) fn risky_settings(&self) -> Vec<String> {
        let mut all = Vec::new();
        for (setting, function) in self.functions() {
            let text = match &function.called {
                Called::AnyOf(places, _) => format!("{setting} any_of ({} places)", places.len()),
                Called::ValueOf(places, _) => {
                    format!("{setting} value_of ({} places)", places.len())
                }
                _ => format!("{setting} {}", function.label()),
            };
            if !matches!(setting, "source" | "sink") && !all.contains(&text) {
                all.push(text);
            }
        }
        let sinks = self.lost_sinks.iter().map(|sink| sink.function.label());
        let sinks = sinks.chain(self.lost_concepts.iter().copied().map(label_of));
        all.extend(sinks.map(|name| format!("with_taint removes sink {name}")));
        let sources = self.lost_sources.iter().map(Source::label);
        all.extend(sources.map(|name| format!("with_taint removes source {name}")));
        all.extend((self.speed == Speed::Fast).then(|| "fast".to_owned()));
        let letters = self.safe_letters.iter();
        all.extend(letters.map(|others| format!("safe_letters {others:?}")));
        all.extend(self.unknown_is_clean.then(|| "unknown_is_clean".to_owned()));
        all.extend(self.no_library_sinks.then(|| "only_named_sinks".to_owned()));
        all
    }

    /// Every function that is named here, with the setting that does.
    pub(crate) fn functions(&self) -> impl Iterator<Item = (&'static str, &Function)> {
        let sources = self.sources.iter().filter_map(|source| match &source.0 {
            Origin::Function(function) => Some(("source", function)),
            _ => None,
        });
        let cleaners = self.cleaners.iter().filter_map(|cleaner| match &cleaner.0 {
            Clean::Function(function) | Clean::Argument(Argument { function, .. }) => {
                Some(("cleaned_by", function))
            }
            Clean::Numbers => None,
        });
        let arguments = [
            ("sink", &self.sinks),
            ("trusted_check", &self.checks),
            ("trusted_check_of_part", &self.part_checks),
            ("only_passes", &self.passes),
        ];
        let arguments = arguments.into_iter().flat_map(|(setting, all)| {
            let functions = all.iter().map(|argument| &argument.function);
            functions.map(move |function| (setting, function))
        });
        sources.chain(cleaners).chain(arguments)
    }

    /// The same without any setting that can hide something.
    pub(crate) fn strict(mut self) -> Self {
        self.cleaners.retain(|cleaner| cleaner.0 == Clean::Numbers);
        self.checks.clear();
        self.part_checks.clear();
        self.passes.clear();
        // `precise` cannot be wrong, but it also reports less.
        self.speed = Speed::Normal;
        self.unknown_is_clean = false;
        self.no_library_sinks = false;
        self.safe_letters = None;
        self.sources.append(&mut self.lost_sources);
        self.sinks.append(&mut self.lost_sinks);
        self.concepts.append(&mut self.lost_concepts);
        self
    }
}
