//! What the calls of libraries do, for whatever zeroday cannot read in the code of a project.
//!
//! The engine only asks here. Our own library files are in the crate `zeroday-libraries`, one for
//! each library.

use std::collections::HashMap;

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
    /// What it does with an argument that rules care about.
    pub does: Vec<(Concept, usize)>,
    /// The type that comes out, if the name of the call does not say it.
    pub makes: Option<&'static str>,
    /// See [`Effect::also_without_a_type`].
    pub without_a_type: &'static [&'static str],
    /// See [`Effect::also_after_a_dot`].
    pub after_a_dot: bool,
}

/// A call that does something with one of its arguments.
pub fn does(concept: Concept, argument: usize) -> Effect {
    Effect::default().and_does(concept, argument)
}

/// A call that makes a value of this type.
pub fn makes(ty: &'static str) -> Effect {
    Effect {
        makes: Some(ty),
        ..Effect::default()
    }
}

impl Effect {
    /// Whether it does this with one of its arguments.
    pub fn is(&self, concept: Concept) -> bool {
        self.does.iter().any(|(other, _)| *other == concept)
    }

    /// Also does this.
    pub fn and_does(mut self, concept: Concept, argument: usize) -> Self {
        self.does.push((concept, argument));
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
}

/// One call, and what it does.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// The type or module that has it, such as `reqwest::Client`. `None` for a method with this
    /// name, whatever type has it.
    pub owner: Option<&'static str>,
    /// Its last name, such as `get`.
    pub name: &'static str,
    /// Whether it is called with a dot.
    pub is_method: bool,
    /// What it does.
    pub effect: Effect,
}

/// What we know about a whole package.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum About {
    /// It lends out connections of other libraries.
    Pool,
    /// Its clients have a `query`, but that is not for a database.
    OtherClient,
}

/// A library file: what the calls of one library do.
#[derive(Clone, Debug)]
pub struct Library {
    /// The name of the library, or of the best known one in the file.
    pub name: &'static str,
    entries: Vec<Entry>,
    packages: Vec<(&'static str, About)>,
}

impl Library {
    /// An empty one, for a library of Rust.
    pub fn rust(name: &'static str) -> Self {
        Library {
            name,
            entries: Vec::new(),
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
        self.with(owners, names, false, effect)
    }

    /// Many methods at once. Every type has every name.
    pub fn methods(self, types: &[&'static str], names: &[&'static str], effect: Effect) -> Self {
        self.with(types, names, true, effect)
    }

    /// Every method with this name, if only one library has one.
    pub fn any_method(mut self, name: &'static str, effect: Effect) -> Self {
        self.entries.push(Entry {
            owner: None,
            name,
            is_method: true,
            effect,
        });
        self
    }

    /// All packages that start with this name.
    pub fn packages(mut self, start: &'static str, about: About) -> Self {
        self.packages.push((start, about));
        self
    }

    fn with(
        mut self,
        owners: &[&'static str],
        names: &[&'static str],
        is_method: bool,
        effect: Effect,
    ) -> Self {
        for &owner in owners {
            self.entries.extend(names.iter().map(|&name| Entry {
                owner: Some(owner),
                name,
                is_method,
                effect: effect.clone(),
            }));
        }
        self
    }
}

/// All library files of a scan.
#[derive(Debug, Default)]
pub struct Libraries {
    entries: Vec<Entry>,
    /// The entries with each last name.
    by_name: HashMap<&'static str, Vec<usize>>,
    packages: Vec<(&'static str, About)>,
    databases: Vec<&'static str>,
}

impl Libraries {
    /// Puts library files together.
    pub fn new(files: impl IntoIterator<Item = Library>) -> Self {
        let mut all = Libraries::default();
        for file in files {
            all.entries.extend(file.entries);
            all.packages.extend(file.packages);
        }
        for (number, entry) in all.entries.iter().enumerate() {
            all.by_name.entry(entry.name).or_default().push(number);
            if entry.effect.is(RUN_SQL) {
                all.databases.extend(entry.effect.without_a_type);
            }
        }
        all.databases.sort_unstable();
        all.databases.dedup();
        all
    }

    /// Nothing but Rust itself.
    pub fn none() -> Self {
        Self::default()
    }

    /// Every call that somebody described.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Those with this last name.
    pub fn named(&self, name: &str) -> impl Iterator<Item = &Entry> {
        let numbers = self.by_name.get(name).into_iter().flatten();
        numbers.map(|&number| &self.entries[number])
    }

    /// What the names of libraries for databases have in them, see
    /// [`Effect::also_without_a_type`].
    pub fn databases(&self) -> &[&'static str] {
        &self.databases
    }

    /// The type that a call makes, by its full name, if its library file says so. For a method of
    /// any type, `owner` is `None`.
    pub fn made_by(&self, owner: Option<&str>, name: &str) -> Option<&'static str> {
        let mut all = self.named(name).filter(|entry| entry.owner == owner);
        all.find_map(|entry| entry.effect.makes)
    }

    /// Whether a library file says this about a package.
    pub fn is(&self, package: &str, about: About) -> bool {
        let mut own = self.packages.iter().filter(|(_, other)| *other == about);
        own.any(|(start, _)| package.starts_with(start))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bank() -> Libraries {
        let bank = Library::rust("bank")
            .call("bank::connect", does(SEND_DATA, 0).and_does(RUN_SQL, 1))
            .method(
                "bank::Client::query",
                does(RUN_SQL, 1).also_without_a_type(&["bank", "coins"]),
            )
            .any_method("new_page", makes("bank::Page"))
            .packages("bank_pool", About::Pool);
        let files = Library::rust("files").calls(
            &["files", "files::File"],
            &["open", "query"],
            does(READ_FILE, 0).also_after_a_dot(),
        );
        Libraries::new([bank, files])
    }

    #[test]
    fn every_owner_has_every_name() {
        let all = bank();
        let owners = |name| -> Vec<_> { all.named(name).map(|entry| entry.owner).collect() };
        assert_eq!(owners("open"), [Some("files"), Some("files::File")]);
        assert_eq!(
            owners("query"),
            [Some("bank::Client"), Some("files"), Some("files::File")]
        );
        assert_eq!(owners("new_page"), [None]);
        assert!(owners("close").is_empty());
        assert_eq!(all.entries().len(), 7);
    }

    #[test]
    fn an_entry_says_what_its_arguments_are_for() {
        let all = bank();
        let connect = all.named("connect").next().unwrap();
        assert!(!connect.is_method);
        assert!(connect.effect.is(SEND_DATA) && connect.effect.is(RUN_SQL));
        assert!(!connect.effect.is(READ_FILE));
        assert!(all.named("query").next().unwrap().is_method);
    }

    #[test]
    fn a_type_comes_from_the_right_owner() {
        let all = bank();
        assert_eq!(all.made_by(None, "new_page"), Some("bank::Page"));
        assert_eq!(all.made_by(Some("files"), "new_page"), None);
        assert_eq!(all.made_by(Some("files"), "open"), None);
    }

    #[test]
    fn packages_fit_by_their_start() {
        let all = bank();
        assert!(all.is("bank_pool_sync", About::Pool));
        assert!(!all.is("bank_pool", About::OtherClient));
        assert!(!all.is("bank", About::Pool));
        // Only of those that run SQL.
        assert_eq!(all.databases(), ["bank", "coins"]);
        assert!(Libraries::none().databases().is_empty());
    }
}
