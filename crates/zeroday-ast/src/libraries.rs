//! What the calls of libraries do, for whatever zeroday cannot read in the code of a project.
//!
//! The engine only asks here. Our own library files are in the crate `zeroday-libraries`, one for
//! each library.

use crate::facts::{CallFact, InMap, OfResult, PackageFact, Passes, TypeFact};

mod all;

pub use all::Libraries;

/// Something that a call does and that rules care about, whatever library it is from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Concept(&'static str);

impl Concept {
    /// A concept with a name of its own, such as `spend-money`.
    pub const fn new(name: &'static str) -> Self {
        Concept(name)
    }

    /// Its name.
    pub const fn name(self) -> &'static str {
        self.0
    }
}

/// Runs a command in a database.
pub const RUN_SQL: Concept = Concept::new("run-sql");
/// Opens a file or folder, and only to read it.
pub const READ_FILE: Concept = Concept::new("read-file");
/// Opens a file or folder, and can change or delete it.
pub const WRITE_FILE: Concept = Concept::new("write-file");
/// Starts a program.
pub const RUN_PROGRAM: Concept = Concept::new("run-program");
/// Talks to another server. The argument is its address.
pub const SEND_DATA: Concept = Concept::new("send-data");

/// What one call does. For a method, argument 0 is the value before the dot.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Effect {
    /// Which arguments are in the result. `None` if nobody knows.
    pub passes: Option<Passes>,
    /// What it does with an argument that rules care about.
    pub does: Vec<(Concept, usize)>,
    /// The type that comes out, if the name of the call does not say it.
    pub makes: Option<&'static str>,
    /// What it does if the value before the dot is a map.
    pub in_map: Option<InMap>,
    /// What it does if the value before the dot is a `Result` or an `Option`.
    pub of_result: Option<OfResult>,
    /// Everything else.
    pub facts: Vec<CallFact>,
    /// See [`Effect::also_without_a_type`].
    pub without_a_type: &'static [&'static str],
    /// See [`Effect::also_after_a_dot`].
    pub after_a_dot: bool,
}

/// A call that does something with one of its arguments.
pub fn does(concept: Concept, argument: usize) -> Effect {
    Effect {
        does: vec![(concept, argument)],
        ..Effect::default()
    }
}

/// A call that makes a value of this type.
pub fn makes(ty: &'static str) -> Effect {
    Effect {
        makes: Some(ty),
        ..Effect::default()
    }
}

/// A call that has these arguments in its result.
pub fn passes(passes: Passes) -> Effect {
    Effect {
        passes: Some(passes),
        ..Effect::default()
    }
}

/// A call of which we only know single facts.
pub fn is(facts: &[CallFact]) -> Effect {
    Effect {
        facts: facts.to_vec(),
        ..Effect::default()
    }
}

/// What a method of a map does.
pub fn in_map(does: InMap) -> Effect {
    Effect {
        in_map: Some(does),
        ..Effect::default()
    }
}

/// What a method of a `Result` does.
pub fn of_result(does: OfResult) -> Effect {
    Effect {
        of_result: Some(does),
        ..Effect::default()
    }
}

impl Effect {
    /// Whether this is so for it.
    pub fn is(&self, fact: CallFact) -> bool {
        self.facts.contains(&fact)
    }

    /// Whether one of these is so for it.
    pub fn is_any(&self, facts: &[CallFact]) -> bool {
        facts.iter().any(|&fact| self.is(fact))
    }

    /// All of this, and what the other one says. If both say what comes out, the first one counts.
    pub fn and(mut self, other: Effect) -> Self {
        self.join(&other);
        self
    }

    /// The name of the method is enough if nobody knows the type of the value, in a project that
    /// uses a library with one of these words in its name. Most connections to a database come out
    /// of a pool, and then nobody writes down their type.
    pub fn also_without_a_type(mut self, libraries: &'static [&'static str]) -> Self {
        self.without_a_type = libraries;
        self
    }

    /// For a function of a type, such as `File::open(path)`. What the type makes can have a method
    /// with the same name, as in `File::options().open(path)`, and that does the same.
    pub fn also_after_a_dot(mut self) -> Self {
        self.after_a_dot = true;
        self
    }

    /// Adds what somebody else said about the same call.
    fn join(&mut self, other: &Effect) {
        self.passes = self.passes.or(other.passes);
        self.makes = self.makes.or(other.makes);
        self.in_map = self.in_map.or(other.in_map);
        self.of_result = self.of_result.or(other.of_result);
        self.does.extend(&other.does);
        self.facts.extend(&other.facts);
    }
}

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

/// A library file: what the calls of one library do.
///
/// The names of types and modules can be written in four ways. `dashmap::DashMap` is only that one,
/// and `kube::..::Api` is the `Api` of `kube`, wherever it is in there. `..::Next` is the one of any
/// package. For [`Library::types`], a name without a package such as `DashMap` is for every type
/// with that name, and `*HashMap` also is for a `FxHashMap`.
#[derive(Clone, Debug)]
pub struct Library {
    /// The name of the library, or of the best known one in the file.
    pub name: &'static str,
    entries: Vec<Entry>,
    types: Vec<(&'static str, TypeFact)>,
    /// A type and the field or method that gives what is in it.
    insides: Vec<(&'static str, &'static str)>,
    packages: Vec<(&'static str, PackageFact)>,
}

impl Library {
    /// An empty one, for a library of Rust.
    pub fn rust(name: &'static str) -> Self {
        Library {
            name,
            entries: Vec::new(),
            types: Vec::new(),
            insides: Vec::new(),
            packages: Vec::new(),
        }
    }

    /// A function that is not called with a dot, such as `std::fs::read` or `std::fs::File::open`.
    pub fn call(self, function: &'static str, effect: Effect) -> Self {
        let (owner, name) = function.rsplit_once("::").unwrap_or(("", function));
        self.calls(&[owner], &[name], effect)
    }

    /// A method, such as `reqwest::Client::get`. It can also be called as `Type::name(value)`.
    pub fn method(self, method: &'static str, effect: Effect) -> Self {
        let (ty, name) = method.rsplit_once("::").unwrap_or(("", method));
        self.methods(&[ty], &[name], effect)
    }

    /// Many functions that are not called with a dot, such as the `open` and `create` of
    /// `std::fs::File`. Every owner has every name.
    pub fn calls(self, owners: &[&'static str], names: &[&'static str], effect: Effect) -> Self {
        let owners: Vec<_> = owners.iter().copied().map(Some).collect();
        self.with(&owners, names, None, false, &effect)
    }

    /// Many methods at once. Every type has every name.
    pub fn methods(self, types: &[&'static str], names: &[&'static str], effect: Effect) -> Self {
        let types: Vec<_> = types.iter().copied().map(Some).collect();
        self.with(&types, names, None, true, &effect)
    }

    /// Everything with one of these last names, whatever type or module has it. Only for names that mean
    /// the same almost everywhere, or that only one library has.
    pub fn named(self, names: &[&'static str], effect: Effect) -> Self {
        self.with(&[None], names, None, true, &effect)
    }

    /// The same, but only with so many arguments. The value before the dot is one of them.
    pub fn named_with(self, inputs: usize, names: &[&'static str], effect: Effect) -> Self {
        self.with(&[None], names, Some(inputs), true, &effect)
    }

    /// Types or modules for which this is so.
    pub fn types(mut self, names: &[&'static str], fact: TypeFact) -> Self {
        self.types.extend(names.iter().map(|&name| (name, fact)));
        self
    }

    /// Types that hold a value, which comes out with each of these fields and methods as it was.
    pub fn opened_by(mut self, types: &[&'static str], ways: &[&'static str]) -> Self {
        for &ty in types {
            self.insides.extend(ways.iter().map(|&way| (ty, way)));
        }
        self
    }

    /// Packages for which this is so. With a `*` at the end, also all that start like this, and
    /// `ring::digest` is only one module.
    pub fn packages(mut self, names: &[&'static str], about: PackageFact) -> Self {
        self.packages
            .extend(names.iter().map(|&name| (name, about)));
        self
    }

    fn with(
        mut self,
        owners: &[Option<&'static str>],
        names: &[&'static str],
        inputs: Option<usize>,
        is_method: bool,
        effect: &Effect,
    ) -> Self {
        for &owner in owners {
            self.entries.extend(names.iter().map(|&name| Entry {
                owner,
                name,
                inputs,
                is_method,
                effect: effect.clone(),
            }));
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bank() -> Libraries {
        let bank = Library::rust("bank")
            .call("bank::connect", does(SEND_DATA, 0).and(does(RUN_SQL, 1)))
            .call(
                "bank::..::start",
                passes(Passes::Nothing).and(is(&[CallFact::StartsQuery])),
            )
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
                does(READ_FILE, 0).also_after_a_dot(),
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
        assert_eq!(does("bank::connect"), [&(SEND_DATA, 0), &(RUN_SQL, 1)]);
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
        let start = Library::rust("bank").call("bank::..::start", is(&[CallFact::StartsQuery]));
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
}
