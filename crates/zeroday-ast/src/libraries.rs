//! What the calls of libraries do, for whatever zeroday cannot read in the code of a project.
//!
//! The engine only asks here. Our own library files are in the crate `zeroday-libraries`, one for
//! each library. Users can add theirs, which count before ours.

use std::sync::Arc;

use crate::facts::{CallFact, PackageFact, TypeFact};
use crate::framework::Framework;
use crate::name::problem_of;
use crate::steps::{self, Difference};

mod all;
mod effect;
mod means;
mod pattern;
mod reader;
mod results;
mod signature;
mod text;

pub use all::Libraries;
pub use effect::{
    Adds, Concept, Effect, READ_FILE, RUN_PROGRAM, RUN_SQL, SEND_REQUEST, WRITE_FILE, adds,
    also_after_a_dot, does, does_not, empties, gives_itself, in_map, is, makes, of_result, passes,
    passes_nothing_on, passes_on, returns, safe_for, safe_in_url_query, sends_to,
};
pub use means::{Fits, MacroMeaning, PlainCode, PlainPattern, PlainQuestion, can_be_several};
pub(crate) use signature::Call;

/// Which calls an [`Effect`] is about.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// The type or module that has it, such as `reqwest::Client`. `None` for everything with this
    /// name, whatever has it.
    pub owner: Option<&'static str>,
    /// Its last name, such as `get`.
    pub name: &'static str,
    /// How many arguments it has, if that matters. For a method, the value before the dot is one.
    pub inputs: Option<usize>,
    /// Whether it is called with a dot.
    pub is_method: bool,
    /// What it does.
    pub effect: Effect,
}

/// What somebody wrote about one call.
#[derive(Clone, Debug, PartialEq)]
#[doc(hidden)]
pub struct Described {
    /// Its full name, such as `reqwest::Client::get`.
    pub name: &'static str,
    /// Whether it is called with a dot.
    pub is_method: bool,
    /// What it does.
    pub effect: Effect,
}

/// The languages that a library can be for. What the names in its file mean depends on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Language {
    Rust,
}

impl Described {
    /// The full names of the types that come out of it, without those that Rust always knows. The
    /// error in a `Result` is not in there, because most code never names it.
    #[doc(hidden)]
    pub fn types_that_matter(&self) -> Vec<String> {
        let entry = self.entry();
        let text = entry.effect.returns.unwrap_or_default();
        let mut all = results::types_in(text, entry.owner);
        let is_std = |package: &str| matches!(package, "alloc" | "core" | "std");
        all.retain(|ty| ty.split_once("::").is_some_and(|(one, _)| !is_std(one)));
        all
    }

    fn entry(&self) -> Entry {
        let (owner, name) = self.name.rsplit_once("::").unwrap_or(("", self.name));
        Entry {
            owner: Some(owner),
            name,
            inputs: None,
            is_method: self.is_method,
            effect: self.effect.clone(),
        }
    }
}

/// A library file: what the calls of one library do.
///
/// Arguments count from 0, and the value before a dot counts too. So in `client.fetch(url)`, the
/// `client` is 0 and the `url` is 1.
///
/// ```
/// use zeroday_ast::{Concept, Library, SEND_REQUEST, does, passes_on, safe_for, sends_to};
///
/// const SPEND_MONEY: Concept = Concept::new("spend-money");
///
/// let billing = Library::rust("billing")
///     .method("billing::Client::fetch", sends_to(1))
///     .call("billing::clean_url", passes_on(0).and(safe_for(SEND_REQUEST)))
///     .call("billing::charge", does(SPEND_MONEY, 1));
/// ```
#[derive(Clone, Debug)]
pub struct Library {
    /// The name of the library, or of the best known one in the file. It is only for messages.
    #[doc(hidden)]
    pub name: &'static str,
    language: Language,
    /// Why one of its names cannot be right.
    problem: Option<String>,
    calls: Vec<Described>,
    /// See [`Library::macro_means`].
    macros: Vec<Arc<MacroMeaning>>,
    /// See [`Facts::macro_anywhere`].
    macros_anywhere: Vec<(Arc<MacroMeaning>, Option<Difference>)>,
    /// What [`Facts`] adds.
    entries: Vec<Entry>,
    types: Vec<(&'static str, TypeFact)>,
    /// A type and the field or method that gives what is in it.
    insides: Vec<(&'static str, &'static str)>,
    packages: Vec<(&'static str, PackageFact)>,
    frameworks: Vec<&'static dyn Framework>,
    /// A name of a type, and what it means.
    aliases: Vec<(&'static str, &'static str)>,
    /// A name in a prelude, and the usual one.
    preludes: Vec<(&'static str, &'static str)>,
}

impl Library {
    /// An empty one, for a library of Rust. The name is only for messages, and the calls still need
    /// their full names.
    pub fn rust(name: &'static str) -> Self {
        Library {
            name,
            language: Language::Rust,
            problem: None,
            calls: Vec::new(),
            macros: Vec::new(),
            macros_anywhere: Vec::new(),
            entries: Vec::new(),
            types: Vec::new(),
            insides: Vec::new(),
            packages: Vec::new(),
            frameworks: Vec::new(),
            aliases: Vec::new(),
            preludes: Vec::new(),
        }
    }

    /// A function that is not called with a dot, such as `std::fs::read` or `std::fs::File::open`. A
    /// macro has a `!` at the end. Its first argument is number 0.
    ///
    /// The name is the one that a `use` in your repo has, without an `as`. A scan stops if it is no
    /// full name.
    pub fn call(self, function: &'static str, effect: Effect) -> Self {
        self.describe(function, false, effect)
    }

    /// A method, such as `reqwest::Client::get`. Argument 0 is the value before the dot, so the
    /// address is argument 1. That is also so if somebody writes `Client::get(&client, address)`.
    pub fn method(self, method: &'static str, effect: Effect) -> Self {
        self.describe(method, true, effect)
    }

    fn describe(mut self, name: &'static str, is_method: bool, effect: Effect) -> Self {
        self.check(name, name.strip_suffix('!').unwrap_or(name));
        if !is_method && effect.is(CallFact::GivesItself) && self.problem.is_none() {
            self.problem = Some(format!(
                "{name} is no method, so it cannot have gives_itself(). Write returns(\"(T) -> T\")"
            ));
        }
        self.calls.push(Described {
            name,
            is_method,
            effect,
        });
        self
    }

    /// What a macro stands for, as Rust code. zeroday never runs a macro, so without this it does not
    /// know that one can leave the function, or that it checks something.
    ///
    /// ```
    /// use zeroday_ast::Library;
    ///
    /// let billing = Library::rust("billing")
    ///     .macro_means("billing::check!($ok, $message..)", "if !$ok { return Err($message); }")
    ///     .macro_means(
    ///         "billing::wait!($x)",
    ///         "match $x { Poll::Ready(value) => value, Poll::Pending => return Poll::Pending }",
    ///     );
    /// ```
    ///
    /// Each `$name` is one input. Only the last one can have a `..` after it, and then it is for all
    /// that are left, also if there are none. An input that the code does not need is called `$_`.
    ///
    /// The code can have the inputs, `if`, `else`, `match`, `return`, `panic!`, `==`, `!=`, `!`, `Ok`,
    /// `Err`, `Some`, `None`, blocks and names such as `Poll::Pending`. An `if` can also ask
    /// `cfg!(..)`, and `==` only compares inputs. A scan stops if there is anything else in it. For
    /// any error, write `Err($message)`, whatever the macro makes of it.
    pub fn macro_means(mut self, call: &'static str, code: &'static str) -> Self {
        match MacroMeaning::with_full_name(call, code) {
            Ok(meaning) => self.macros.push(Arc::new(meaning)),
            Err(problem) => {
                self.problem.get_or_insert(problem);
            }
        }
        self
    }

    /// Types that cannot hold anything that does harm, such as a number, a date or an ID. These can
    /// also be types of your own project, such as `crate::Id`. One with a type in its brackets is
    /// only harmless if that one is too.
    pub fn harmless_types(mut self, names: &[&'static str]) -> Self {
        for &name in names {
            self.check(name, name);
            self.types.push((name, TypeFact::NoText));
        }
        self
    }

    /// Remembers the first name that cannot be right. `plain` is the same without a `!`.
    fn check(&mut self, name: &str, plain: &str) {
        let is_short = || (!name.contains("::")).then(|| can_be_of_any(name));
        if self.problem.is_none() {
            self.problem = problem_of(plain).or_else(is_short);
        }
    }

    /// Why nobody can read what one of its macros stands for, if there is one like that.
    #[doc(hidden)]
    pub fn wrong_code(&self, language: &dyn steps::Language) -> Option<String> {
        let anywhere = self.macros_anywhere.iter().map(|(meaning, _)| meaning);
        let all = self.macros.iter().chain(anywhere);
        let mut codes = all.map(|meaning| meaning.code(language));
        let problem = codes.find_map(Result::err)?;
        Some(format!("in the library file {}, {problem}", self.name))
    }

    /// Why one of its names cannot be right, if there is one like that.
    fn wrong_name(&self) -> Option<String> {
        let problem = self.problem.as_ref()?;
        Some(format!("in the library file {}, {problem}", self.name))
    }

    /// What its calls do.
    #[doc(hidden)]
    pub fn described(&self) -> &[Described] {
        &self.calls
    }

    /// What its macros stand for.
    #[doc(hidden)]
    pub fn macros(&self) -> &[Arc<MacroMeaning>] {
        &self.macros
    }

    /// The types that cannot hold anything that does harm.
    #[doc(hidden)]
    pub fn harmless(&self) -> impl Iterator<Item = &'static str> {
        let types = self.types.iter();
        let types = types.filter(|(_, fact)| *fact == TypeFact::NoText);
        types.map(|&(name, _)| name)
    }

    /// Everything in it that can hide a bug if it is wrong, as text.
    #[doc(hidden)]
    pub fn risky(&self) -> Vec<String> {
        let calls = self.calls.iter();
        let calls = calls.map(|call| (call.name, call.effect.risky()));
        let calls = calls.filter(|(_, what)| !what.is_empty());
        let calls = calls.map(|(name, what)| format!("{name} {}", what.join(" ")));
        let macros = self.macros.iter();
        let macros = macros.map(|one| format!("{} macro_means({})", one.call, one.text));
        let types = self.types.iter();
        let types = types.map(|(name, _)| format!("{name} harmless_types()"));
        calls.chain(macros).chain(types).collect()
    }

    /// Only what adds issues, and hides none.
    #[doc(hidden)]
    pub fn strict(self) -> Self {
        let calls = self.calls.into_iter().map(|call| Described {
            effect: call.effect.strict(),
            ..call
        });
        Library {
            calls: calls.collect(),
            language: self.language,
            problem: self.problem,
            ..Library::rust(self.name)
        }
    }
}

/// What is wrong with a name without a library.
fn can_be_of_any(name: &str) -> String {
    format!("{name:?} can be of any library. Write its full name, such as billing::{name}")
}

/// What only our own library files say. These are the questions that the engine asks about Rust,
/// and they change together with it.
///
/// The names of types and modules can be written in four ways here. `dashmap::DashMap` is only that
/// one, and `kube::..::Api` is the `Api` of `kube`, wherever it is in there. `..::Depot` is the one of
/// any package, also if nobody knows which. With `..::*::Next`, it has to be known. For
/// [`Facts::types`], a name without a package such as `DashMap` is for every type with that name, and
/// `*HashMap` also is for a `FxHashMap`. For a call that [`returns`] a type, `open*` is every name
/// that starts like this.
pub trait Facts: Sized {
    /// The same as [`Library::macro_means`] for a macro with this last name, whatever library has it,
    /// such as `ensure!($ok, $message..)`. With a [`Difference`], it is a call for everybody who does
    /// not see that.
    fn macro_anywhere(
        self,
        call: &'static str,
        code: &'static str,
        seen: Option<Difference>,
    ) -> Self;

    /// Many functions that are not called with a dot, such as the `open` and `create` of
    /// `std::fs::File`. Every owner has every name.
    fn calls(self, owners: &[&'static str], names: &[&'static str], effect: Effect) -> Self;

    /// Many methods at once. Every type has every name.
    fn methods(self, types: &[&'static str], names: &[&'static str], effect: Effect) -> Self;

    /// Everything with one of these last names, whatever type or module has it. Only for names that
    /// mean the same almost everywhere, or that only one library has. A macro has a `!` at the end.
    fn named(self, names: &[&'static str], effect: Effect) -> Self;

    /// The same, but only with so many arguments. The value before the dot is one of them.
    fn named_with(self, inputs: usize, names: &[&'static str], effect: Effect) -> Self;

    /// Types or modules for which this is so.
    fn types(self, names: &[&'static str], fact: TypeFact) -> Self;

    /// Types that hold a value, which comes out with each of these fields and methods as it was.
    fn opened_by(self, types: &[&'static str], ways: &[&'static str]) -> Self;

    /// Packages for which this is so. With a `*` at the end, also all that start like this, and
    /// `ring::digest` is only one module.
    fn packages(self, names: &[&'static str], about: PackageFact) -> Self;

    /// Code that knows how a web framework finds the functions of a project.
    fn framework(self, framework: &'static dyn Framework) -> Self;

    /// A name of a type that means another one, such as `rusqlite::Result` with
    /// `Self<T> -> Result<T, rusqlite::Error>`. See [`returns`] for the text. If there are several
    /// for one name, the first one that fits counts.
    fn alias(self, name: &'static str, means: &'static str) -> Self;

    /// Something that a module brings together with much else, such as
    /// `diesel::prelude::QueryResult`, and its usual name. If a file has several `use a::*`, it is
    /// surely this one.
    fn prelude(self, name: &'static str, usual: &'static str) -> Self;
}

impl Facts for Library {
    fn macro_anywhere(
        mut self,
        call: &'static str,
        code: &'static str,
        seen: Option<Difference>,
    ) -> Self {
        match MacroMeaning::new(call, code) {
            Ok(meaning) => self.macros_anywhere.push((Arc::new(meaning), seen)),
            Err(problem) => {
                self.problem.get_or_insert(problem);
            }
        }
        self
    }

    fn calls(mut self, owners: &[&'static str], names: &[&'static str], effect: Effect) -> Self {
        self.add(owners, names, false, &effect);
        self
    }

    fn methods(mut self, types: &[&'static str], names: &[&'static str], effect: Effect) -> Self {
        self.add(types, names, true, &effect);
        self
    }

    fn named(mut self, names: &[&'static str], effect: Effect) -> Self {
        self.add_named(names, None, &effect);
        self
    }

    fn named_with(mut self, inputs: usize, names: &[&'static str], effect: Effect) -> Self {
        self.add_named(names, Some(inputs), &effect);
        self
    }

    fn types(mut self, names: &[&'static str], fact: TypeFact) -> Self {
        self.types.extend(names.iter().map(|&name| (name, fact)));
        self
    }

    fn opened_by(mut self, types: &[&'static str], ways: &[&'static str]) -> Self {
        for &ty in types {
            self.insides.extend(ways.iter().map(|&way| (ty, way)));
        }
        self
    }

    fn packages(mut self, names: &[&'static str], about: PackageFact) -> Self {
        let new = names.iter().map(|&name| (name, about));
        self.packages.extend(new);
        self
    }

    fn framework(mut self, framework: &'static dyn Framework) -> Self {
        self.frameworks.push(framework);
        self
    }

    fn alias(mut self, name: &'static str, means: &'static str) -> Self {
        self.aliases.push((name, means));
        self
    }

    fn prelude(mut self, name: &'static str, usual: &'static str) -> Self {
        self.preludes.push((name, usual));
        self
    }
}

impl Library {
    fn add(
        &mut self,
        owners: &[&'static str],
        names: &[&'static str],
        is_method: bool,
        effect: &Effect,
    ) {
        for &owner in owners {
            self.entries.extend(names.iter().map(|&name| Entry {
                owner: Some(owner),
                name,
                inputs: None,
                is_method,
                effect: effect.clone(),
            }));
        }
    }

    fn add_named(&mut self, names: &[&'static str], inputs: Option<usize>, effect: &Effect) {
        self.entries.extend(names.iter().map(|&name| Entry {
            owner: None,
            name,
            inputs,
            is_method: true,
            effect: effect.clone(),
        }));
    }
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use super::*;
    use crate::facts::{CallFact, InMap, Inputs, OfResult, Passes};

    fn bank() -> Libraries {
        let bank = Library::rust("bank")
            .call("bank::connect", does(SEND_REQUEST, 0).and(does(RUN_SQL, 1)))
            .calls(&["bank::.."], &["start"], is(&[CallFact::StartsQuery]))
            .method(
                "bank::Client::query",
                does(RUN_SQL, 1).also_without_a_type(&["bank", "coins"]),
            )
            .named(&["new_page"], makes("bank::Page"))
            .types(&["bank::..::Client"], TypeFact::Client)
            .types(&["Account", "*Map", "..::lists::..::Page"], TypeFact::List)
            .types(&["web::.."], TypeFact::OfHttp)
            .types(&["bank::Coins"], TypeFact::NoText)
            .opened_by(&["Safe"], &["0", "open"])
            .packages(&["bank_pool*"], PackageFact::Pool)
            .packages(&["bank", "money::digest"], PackageFact::Hashes);
        let files = Library::rust("files")
            .calls(
                &["files", "files::File"],
                &["open", "query"],
                also_after_a_dot(does(READ_FILE, 0)),
            )
            .named(&["insert"], passes(Passes::All))
            .named_with(3, &["insert"], is(&[CallFact::OldOne]));
        Libraries::new([bank, files])
    }

    #[test]
    fn every_owner_has_every_name() {
        let all = bank();
        let owners = |name| -> Vec<_> { all.entries_with(name).map(|entry| entry.owner).collect() };
        assert_eq!(owners("open"), [Some("files"), Some("files::File")]);
        assert_eq!(
            owners("query"),
            [Some("bank::Client"), Some("files"), Some("files::File")]
        );
        assert_eq!(owners("new_page"), [None]);
        assert!(owners("close").is_empty());
    }

    #[test]
    fn a_full_name_has_its_own_effect() {
        let all = bank();
        let does = |name| -> Vec<_> { all.of_call(name).flat_map(|one| &one.does).collect() };
        assert_eq!(does("bank::connect"), [&(SEND_REQUEST, 0), &(RUN_SQL, 1)]);
        assert_eq!(does("files::File::open"), [&(READ_FILE, 0)]);
        // That is only known by its last name.
        assert_eq!(all.of_call("bank::new_page").count(), 0);
        // Any module of the package, but no other package.
        for (name, expected) in [
            ("bank::start", true),
            ("bank::a::b::start", true),
            ("banks::start", false),
            ("start", false),
            ("bank::end", false),
        ] {
            let is_it = all.call_is(name, CallFact::StartsQuery);
            assert_eq!(is_it, expected, "{name}");
        }
        // What is so for a part of a library adds to what is so for one call.
        let more = Library::rust("more").call("bank::start", is(&[CallFact::Asks]));
        let start =
            Library::rust("bank").calls(&["bank::.."], &["start"], is(&[CallFact::StartsQuery]));
        let all = Libraries::new([more, start]);
        assert!(all.call_is("bank::start", CallFact::Asks));
        assert!(all.call_is("bank::start", CallFact::StartsQuery));
        assert!(!all.call_is("bank::a::start", CallFact::Asks));
    }

    #[test]
    fn a_number_of_arguments_adds_to_the_name() {
        let all = bank();
        assert!(!all.named("insert").is(CallFact::OldOne));
        assert!(!all.named_with("insert", 2).is(CallFact::OldOne));
        let insert = all.named_with("insert", 3);
        assert!(insert.is(CallFact::OldOne));
        assert_eq!(insert.passes, Some(Passes::All));
        assert_eq!(all.named("new_page").makes, Some("bank::Page"));
        assert_eq!(all.named_with("open", 1), &Effect::default());
    }

    #[test]
    fn types_fit_by_each_way_to_write_them() {
        let all = bank();
        for (name, fact, expected) in [
            ("bank::a::Client", TypeFact::Client, true),
            ("bank::Client", TypeFact::Client, true),
            ("other::Client", TypeFact::Client, false),
            ("Client", TypeFact::Client, false),
            ("Account", TypeFact::List, true),
            ("a::b::Account", TypeFact::List, true),
            ("FxMap", TypeFact::List, true),
            ("Maps", TypeFact::List, false),
            ("bank::Coins", TypeFact::NoText, true),
            ("a::Coins", TypeFact::NoText, false),
            ("Account", TypeFact::NoText, false),
            ("lists::Page", TypeFact::List, true),
            ("a::b::lists::c::d::Page", TypeFact::List, true),
            ("a::b::Page", TypeFact::List, false),
            ("lists::Page::Inner", TypeFact::List, false),
            ("web::a::B", TypeFact::OfHttp, true),
            ("web", TypeFact::OfHttp, true),
            ("webs::A", TypeFact::OfHttp, false),
        ] {
            assert_eq!(all.type_is(name, fact), expected, "{name} {fact:?}");
        }
        assert_eq!(all.opened_by("open"), Some(&["Safe"][..]));
        assert_eq!(all.opened_by("1"), None);
    }

    #[test]
    fn packages_fit_as_a_whole_or_by_their_start() {
        let all = bank();
        for (name, about, expected) in [
            ("bank_pool_sync::Pool", PackageFact::Pool, true),
            ("bank_pool", PackageFact::Pool, true),
            ("bank_pool", PackageFact::OtherClient, false),
            ("bank", PackageFact::Pool, false),
            ("bank::a::B", PackageFact::Hashes, true),
            ("banks", PackageFact::Hashes, false),
            ("money::digest::Sha", PackageFact::Hashes, true),
            ("money::digest", PackageFact::Hashes, true),
            ("money::other::digest", PackageFact::Hashes, false),
            ("money", PackageFact::Hashes, false),
        ] {
            assert_eq!(all.package_is(name, about), expected, "{name} {about:?}");
        }
        // Only of those that run SQL.
        assert_eq!(all.databases(), ["bank", "coins"]);
        assert!(Libraries::none().databases().is_empty());
    }

    #[test]
    fn a_star_is_exactly_one_part() {
        let next = ["..::*::Next"];
        let any = ["..::Depot"];
        let library = Library::rust("web").methods(&next, &["run"], is(&[CallFact::Asks]));
        let all = Libraries::new([library.methods(&any, &["run"], is(&[CallFact::Asks]))]);
        for (name, expected) in [
            ("Next::run", false),
            ("axum::Next::run", true),
            ("axum::middleware::Next::run", true),
            ("axum::Next::new", false),
            ("Depot::run", true),
            ("salvo::Depot::run", true),
        ] {
            assert_eq!(all.call_is(name, CallFact::Asks), expected, "{name}");
        }
    }

    #[test]
    fn two_arguments_can_come_out() {
        let effect = passes_on(0).and(passes_on(2)).and(safe_for(RUN_SQL));
        assert_eq!(
            effect.passes,
            Some(Passes::Only(Inputs::one(0).and(Inputs::one(2))))
        );
        let expected = ["passes_on(0)", "passes_on(2)", "safe_for(run-sql)"];
        assert_eq!(effect.risky(), expected);
        let twice = passes_nothing_on().and(passes_nothing_on());
        assert_eq!(twice.passes, Some(Passes::Nothing));
    }

    #[test]
    fn two_effects_lose_nothing() {
        let more = also_after_a_dot(sends_to(1)).also_without_a_type(&["billing"]);
        let both = does(RUN_SQL, 2).and(more);
        assert_eq!(both.does, [(RUN_SQL, 2), (SEND_REQUEST, 1)]);
        assert_eq!(both.without_a_type, ["billing"]);
        assert!(both.after_a_dot);
        let both = safe_for(RUN_SQL).and(adds(1).to(0)).and(empties(2));
        let both = both.and(does_not(READ_FILE)).and(safe_in_url_query());
        let expected = [
            "safe_for(run-sql)",
            "does_not(read-file)",
            "empties(2)",
            "adds(1).to(0)",
            "safe_in_url_query()",
        ];
        assert_eq!(both.risky(), expected);
    }

    /// Who reads `a.and(b)` must not have to know which of them counts.
    #[test]
    fn two_effects_cannot_contradict_each_other() {
        let text = |one: Effect, other: Effect| -> String {
            let both = || one.clone().and(other.clone());
            let error = catch_unwind(AssertUnwindSafe(both));
            *error.unwrap_err().downcast::<String>().unwrap()
        };
        for (one, other, expected) in [
            (
                passes_nothing_on(),
                passes_on(1),
                "passes_nothing_on() and passes_on(1)",
            ),
            (
                passes_on(1).and(passes_on(2)),
                passes_nothing_on(),
                "passes_on(1) passes_on(2) and passes_nothing_on()",
            ),
            (
                sends_to(1),
                does_not(SEND_REQUEST),
                "does(send-request, 1) and does_not(send-request)",
            ),
            (
                does_not(RUN_SQL),
                sends_to(1).and(does(RUN_SQL, 0)),
                "does(run-sql, 0) and does_not(run-sql)",
            ),
            (
                makes("bank::Page"),
                makes("bank::Client"),
                "makes(\"bank::Page\") and makes(\"bank::Client\")",
            ),
            (
                returns("bank::Page"),
                returns("u32"),
                "returns(\"bank::Page\") and returns(\"u32\")",
            ),
            (
                in_map(InMap::Keys),
                in_map(InMap::Pair),
                "in_map(Keys) and in_map(Pair)",
            ),
            (
                of_result(OfResult::Data),
                of_result(OfResult::Error),
                "of_result(Data) and of_result(Error)",
            ),
        ] {
            let expected = format!("{expected} contradict each other. Only write what is so");
            assert_eq!(text(one, other), expected);
        }
    }

    fn billing() -> Library {
        Library::rust("billing")
            .method("billing::Client::fetch", sends_to(1))
            .call("billing::quote", passes_on(0).and(safe_for(RUN_SQL)))
            .call(
                "billing::link",
                safe_in_url_query().and(does_not(SEND_REQUEST)),
            )
            .method("billing::List::put", adds(1).to(0).and(does(RUN_SQL, 2)))
            .method("billing::List::reset", empties(0))
            .harmless_types(&["billing::Id"])
    }

    #[test]
    fn everything_that_can_hide_a_bug_is_listed() {
        let expected = [
            "billing::quote passes_on(0) safe_for(run-sql)",
            "billing::link does_not(send-request) safe_in_url_query()",
            "billing::List::put adds(1).to(0)",
            "billing::List::reset empties(0)",
            "billing::Id harmless_types()",
        ];
        assert_eq!(billing().risky(), expected);
        let strict = billing().strict();
        assert_eq!(strict.risky(), [""; 0]);
        let does = strict.described().iter().flat_map(|call| &call.effect.does);
        let does: Vec<_> = does.copied().collect();
        assert_eq!(does, [(SEND_REQUEST, 1), (RUN_SQL, 2)]);
    }

    /// So nothing that `--strict` leaves out is missing in the manifest.
    #[test]
    fn what_is_not_listed_stays_with_strict() {
        for (effect, is_risky) in [
            (does(RUN_SQL, 1), false),
            (also_after_a_dot(sends_to(0)), false),
            (sends_to(1).also_without_a_type(&["billing"]), false),
            (passes_on(0), true),
            (passes(Passes::All), true),
            (passes_nothing_on(), true),
            (safe_for(RUN_SQL), true),
            (safe_in_url_query(), true),
            (gives_itself(), true),
            (does_not(RUN_SQL), true),
            (empties(0), true),
            (adds(1).to(0), true),
            (makes("bank::Page"), true),
            (returns("u32"), true),
            (in_map(InMap::Keys), true),
            (of_result(OfResult::Data), true),
            (is(&[CallFact::Asks]), true),
        ] {
            let text = effect.risky();
            assert_eq!(!text.is_empty(), is_risky, "{effect:?}");
            assert_eq!(effect.clone().strict() != effect, is_risky, "{effect:?}");
        }
    }

    #[test]
    fn the_files_of_a_user_are_a_layer_of_their_own() {
        let all = bank().with_yours(vec![billing()]).unwrap();
        assert_eq!(all.yours().len(), 1);
        // Who asks for what we know does not get what the user says by accident.
        assert_eq!(all.of_call("billing::quote").count(), 0);
        assert_eq!(all.entries_with("fetch").count(), 0);
        assert!(!all.type_is("billing::Id", TypeFact::NoText));
        assert!(all.is_harmless_for_you("billing::Id"));
        assert!(!all.is_harmless_for_you("Id"));
    }

    /// The engine does not ask for these, so an entry with one would do nothing.
    #[test]
    fn our_files_only_say_what_the_engine_reads() {
        for (effect, name) in [
            (safe_for(RUN_SQL), "safe_for"),
            (does(RUN_SQL, 0).and(does_not(READ_FILE)), "does_not"),
            (empties(0), "empties"),
            (adds(1).to(0), "adds"),
            (passes_nothing_on(), "passes"),
        ] {
            let file = Library::rust("bank").call("bank::f", effect);
            let all = catch_unwind(AssertUnwindSafe(|| Libraries::new([file])));
            let text = *all.unwrap_err().downcast::<String>().unwrap();
            let expected = format!(
                "zeroday does not read {name} in its own library files yet, so bank::f would do \
                 nothing"
            );
            assert_eq!(text, expected);
        }
        let method = Library::rust("bank").method("bank::Client::f", passes_on(0));
        assert_eq!(Libraries::new([method]).entries().len(), 1);
    }

    #[test]
    fn one_call_cannot_have_two_meanings() {
        let twice = |files| Libraries::none().with_yours(files).unwrap_err();
        let again = Library::rust("pay").call("billing::quote", passes_nothing_on());
        assert_eq!(
            twice(vec![billing(), again.clone()]),
            "the library files billing and pay both describe billing::quote. Write all of it in one \
             place, and connect the parts with `and`"
        );
        assert_eq!(
            twice(vec![again.call("billing::quote", empties(0))]),
            "the library file pay describes billing::quote twice. Write all of it in one place, and \
             connect the parts with `and`"
        );
    }

    #[test]
    fn a_wrong_name_is_a_mistake() {
        let file = || Library::rust("billing");
        for (file, expected) in [
            (
                file().call("quote", passes_on(0)),
                "\"quote\" can be of any library. Write its full name, such as billing::quote",
            ),
            (
                file()
                    .method("my-lib::A::b", passes_on(0))
                    .call("quote", passes_on(0)),
                "nothing in Rust can have the name \"my-lib::A::b\". Write my_lib for a library \
                 called my-lib",
            ),
            (
                file().call("billing::same", gives_itself()),
                "billing::same is no method, so it cannot have gives_itself(). Write \
                 returns(\"(T) -> T\")",
            ),
            (
                file().harmless_types(&["billing::Id", "Id"]),
                "\"Id\" can be of any library. Write its full name, such as billing::Id",
            ),
        ] {
            let error = Libraries::none().with_yours(vec![file]).unwrap_err();
            assert_eq!(error, format!("in the library file billing, {expected}"));
        }
    }

    #[test]
    #[should_panic(expected = "in the library file bank, \"open\" can be of any library")]
    fn so_is_one_of_ours() {
        let _ = Libraries::new([Library::rust("bank").call("open", does(READ_FILE, 0))]);
    }
}
