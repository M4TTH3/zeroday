//! All files of a project together.
//!
//! Some names can only be understood with the whole project in view, such as
//! `crate::db::query` when `db` has the line `pub use sqlx::query`.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use rayon::prelude::*;

use crate::calls::Calls;
use crate::condition::NOTHING_KNOWN;
use crate::derefs::Derefs;
use crate::exports::{self, Part};
use crate::facts::{CallFact, TypeFact};
use crate::for_others::Exported;
use crate::hidden::Hidden;
use crate::imported::Imported;
use crate::kept::Kept;
use crate::known::{KnownMethods, NameAt};
use crate::leaving::LeavingMacros;
use crate::libraries::{Effect, Libraries};
use crate::macro_inputs::{AllMacroInputs, MacroInputs};
use crate::made::Made;
use crate::modules::{self, Above, Home, NO_PACKAGE, Package};
use crate::names::{MAX_LENGTH, Names, Surroundings};
use crate::orders::Orders;
use crate::passed_on::PassedOn;
use crate::passing_macros::PassingMacros;
use crate::reach::Reach;
use crate::std_methods::has_method;
use crate::together::Builds;
use crate::ty::Type;
use crate::types::Interfaces;
use crate::{Kind, NodeId, Order, Span, Tree, Unread, Why, std_names, unseen};

/// The number of a file in its [`Project`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileId(u32);

impl FileId {
    pub(crate) fn new(index: usize) -> Self {
        FileId(index as u32)
    }

    /// Its place in the list of files.
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// One file.
#[derive(Debug)]
pub struct File {
    /// Relative to the project, with `/` between folders.
    pub path: String,
    /// Its code.
    pub tree: Tree,
    /// What the names in it refer to.
    pub names: Names,
    /// What could not be found or looked up in it.
    pub unread: Vec<Unread>,
    /// What `crate` can mean in it.
    roots: Vec<String>,
    /// The modules it is, such as `my_app::db`.
    pub(crate) modules: Vec<String>,
    /// The numbers of the packages it is in, or `None` for no package.
    pub(crate) packages: Vec<Option<usize>>,
    /// Whether the whole file is only compiled for tests.
    is_test: bool,
    /// Whether it is an example, which also counts as a test.
    is_example: bool,
    /// Whether a `#[cfg]` decides if it is compiled.
    pub(crate) is_conditional: bool,
    /// The lines such as `mod name;` that lead to it.
    pub(crate) above: Above,
    /// Whether other packages can use what is in it.
    pub(crate) is_library: bool,
    /// The edition of Rust that it is written in. If we do not know, the newest one.
    pub edition: u16,
}

impl File {
    /// Whether some code is only compiled for tests.
    pub fn is_test(&self, id: NodeId) -> bool {
        self.is_test_at(self.tree.node(id).span)
    }

    /// The same, but an example counts as real code. It shows how others call a
    /// library.
    pub fn is_only_a_test(&self, id: NodeId) -> bool {
        self.is_test && !self.is_example || self.tree.is_test(id)
    }

    /// Whether both are part of one program or library. One package can have several.
    pub(crate) fn is_in_one_crate_with(&self, other: &File) -> bool {
        self.roots.iter().any(|root| other.roots.contains(root))
    }

    /// The same as [`File::is_test`] for a piece of the text.
    pub fn is_test_at(&self, span: Span) -> bool {
        self.is_test || self.tree.is_test_at(span)
    }
}

/// A place in the project.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Place {
    /// The file.
    pub file: FileId,
    /// The node in that file.
    pub node: NodeId,
}

/// Every file, with names looked up across all of them.
#[derive(Debug)]
pub struct Project {
    files: Vec<File>,
    paths: HashMap<String, FileId>,
    /// What `crate` can mean.
    roots: HashSet<String>,
    packages: Vec<Package>,
    libraries: Arc<Libraries>,
    /// What the packages in the `Cargo.toml` files need.
    dependencies: HashSet<String>,
    definitions: HashMap<String, Vec<Place>>,
    /// The cases of every enum, such as `my_app::Shape::Circle`.
    cases: HashMap<String, Vec<Place>>,
    /// Every `macro_rules`, by its name.
    macros: HashMap<String, Vec<Place>>,
    /// The other names of things after a `pub use`. Only rules that start a name with
    /// `crate` need them.
    passed_on: OnceLock<PassedOn>,
    /// See [`Project::is_exactly`].
    one_meaning: Kept<String, bool>,
    /// Which packages can call which.
    pub(crate) reach: Reach,
    /// The functions that a method is, for those that we were told about.
    known: HashMap<Place, Vec<Place>>,
    made: Made,
    calls: Calls,
    hidden: OnceLock<Hidden>,
    orders: Orders,
    pub(crate) exported: OnceLock<Exported>,
    pub(crate) passing_macros: OnceLock<PassingMacros>,
    leaving_macros: OnceLock<LeavingMacros>,
    macro_inputs: OnceLock<AllMacroInputs>,
    /// See [`Project::is_in_a_macro`]. Not in a `OnceLock`, because whoever fills one with
    /// `par_iter` can get work that waits for the same lock, and then a scan never ends.
    in_macros: HashSet<String>,
    /// See [`Project::is_in_a_trait`].
    in_traits: HashSet<String>,
    pub(crate) derefs: Derefs,
    pub(crate) builds: Builds,
    pub(crate) interfaces: Interfaces,
    /// The answers of [`Project::outer_type_of`], because many ask about the same code. A search
    /// that is not at its end never puts anything in here, or a type that needs itself would
    /// depend on who asked first.
    pub(crate) types: Kept<Place, Option<Type>>,
    pub(crate) imported: Imported,
}

/// What the names in each file mean. A file can be several modules.
fn look_up(
    sources: &[(String, Tree)],
    packages: &[Package],
    homes: &[(usize, &Home)],
) -> Vec<Option<Names>> {
    let one = |&(file, home): &(usize, _)| {
        let tree: &Tree = &sources[file].1;
        let home: &Home = home;
        let package = home.package.map(|package| &packages[package]);
        let (names, modules) = Names::of(tree, Surroundings { home, package });
        (Part { tree, home, names }, modules)
    };
    let (mut parts, modules): (Vec<Part>, Vec<_>) = homes.par_iter().map(one).unzip();
    exports::follow(&mut parts, modules);

    let mut names: Vec<Option<Names>> = sources.iter().map(|_| None).collect();
    let found = parts.into_iter().map(|part| part.names);
    for ((file, _), more) in homes.iter().zip(found) {
        match &mut names[*file] {
            Some(names) => names.add(more),
            empty => *empty = Some(more),
        }
    }
    names
}

/// Whether a module is in a folder called `examples`, or in a package that is.
fn is_example(home: &Home, packages: &[Package]) -> bool {
    let package = home.package.map(|number| &packages[number]);
    package.is_some_and(|package| package.folder.split('/').any(|part| part == "examples"))
        || home.root.split("::").nth(1) == Some("examples")
}

/// The edition of the package that a file is in.
fn edition(homes: &[Home], packages: &[Package]) -> u16 {
    let packages = homes.iter().filter_map(|home| packages.get(home.package?));
    let editions = packages.filter_map(|package| package.edition);
    editions.min().unwrap_or(2024)
}

/// Every package that these use, by the name in the code and by its real name.
fn used_by(packages: &[Package]) -> HashSet<String> {
    let names = packages
        .iter()
        .flat_map(|package| package.dependencies.iter().chain(package.others.values()));
    names.cloned().collect()
}

/// Everything with a name in some files.
#[derive(Default)]
struct Named {
    definitions: HashMap<String, Vec<Place>>,
    /// The cases of enums, such as `app::Shape::Circle`.
    cases: HashMap<String, Vec<Place>>,
    macros: HashMap<String, Vec<Place>>,
}

impl Named {
    fn add(&mut self, id: FileId, file: &mut File) {
        if file.names.too_many {
            file.unread.push(Unread {
                span: file.tree.node(file.tree.root()).span,
                why: Why::TooManyNames,
            });
        }
        let at = |node| Place { file: id, node };
        for &node in file.names.macros() {
            // It starts with `macro_rules! name`.
            let tokens = file.tree.tokens(file.tree.node(node).span).iter();
            let mut words = tokens.map(|&token| file.tree.text(token));
            if let Some(name) =
                words.find(|word| !matches!(*word, "macro_rules!" | "macro_rules" | "!"))
            {
                self.macros
                    .entry(name.to_owned())
                    .or_default()
                    .push(at(node));
            }
        }
        let mut is_too_long = false;
        for &node in file.names.definitions() {
            let place = at(node);
            for name in file.names.globals(node) {
                self.definitions
                    .entry(name.clone())
                    .or_default()
                    .push(place);
                let Kind::TypeDef { parts, .. } = file.tree.kind(node) else {
                    continue;
                };
                for &part in parts {
                    if let Kind::Variant { name: case, .. } = file.tree.kind(part) {
                        let case = file.tree.text(*case);
                        if name.len() + case.len() >= MAX_LENGTH {
                            is_too_long = true;
                            continue;
                        }
                        let full = format!("{name}::{case}");
                        self.cases.entry(full).or_default().push(at(part));
                    }
                }
            }
        }
        if is_too_long && !file.names.too_many {
            file.unread.push(Unread {
                span: file.tree.node(file.tree.root()).span,
                why: Why::TooManyNames,
            });
        }
    }
}

impl Project {
    /// Connects the files of a project.
    pub fn new(
        sources: Vec<(String, Tree)>,
        packages: Vec<Package>,
        libraries: Arc<Libraries>,
    ) -> Self {
        Self::with_known(sources, packages, KnownMethods::default(), libraries)
    }

    /// The same, for a project where another program can say what some methods are.
    pub fn with_known(
        sources: Vec<(String, Tree)>,
        packages: Vec<Package>,
        known: KnownMethods,
        libraries: Arc<Libraries>,
    ) -> Self {
        let found = modules::find(&sources, &packages);
        let homes: Vec<(usize, &Home)> = found
            .homes
            .iter()
            .enumerate()
            .flat_map(|(file, homes)| homes.iter().map(move |home| (file, home)))
            .collect();
        let names = look_up(&sources, &packages, &homes);
        let homes = found.homes.iter().zip(found.above);
        let files = sources.into_iter().zip(names).zip(homes);
        let mut files: Vec<File> = files
            .map(|(((path, tree), names), (homes, above))| File {
                names: names.unwrap_or_default(),
                is_test: homes.iter().all(|home| home.is_test),
                is_example: homes.iter().any(|home| is_example(home, &packages)),
                is_library: homes.iter().any(|home| home.is_library),
                is_conditional: homes.iter().any(|home| home.is_conditional),
                above,
                roots: homes.iter().map(|home| home.root.clone()).collect(),
                modules: homes.iter().map(|home| home.module.clone()).collect(),
                packages: homes.iter().map(|home| home.package).collect(),
                edition: edition(homes, &packages),
                unread: tree.unread().to_vec(),
                path,
                tree,
            })
            .collect();
        for (file, span) in found.missing {
            let why = Why::NotFound;
            files[file].unread.push(Unread { span, why });
        }
        for file in found.in_too_many {
            let file = &mut files[file];
            file.unread.push(Unread {
                span: file.tree.node(file.tree.root()).span,
                why: Why::TooManyModules,
            });
        }

        let mut named = Named::default();
        let mut derefs = Derefs::default();
        for (index, file) in files.iter_mut().enumerate() {
            named.add(FileId::new(index), file);
            derefs.add(FileId::new(index), file);
        }
        let paths = files.iter().map(|file| file.path.clone());
        let mut project = Project {
            libraries,
            dependencies: used_by(&packages),
            paths: paths.zip((0..).map(FileId::new)).collect(),
            roots: files.iter().flat_map(|file| file.roots.clone()).collect(),
            in_macros: files.par_iter().flat_map_iter(names_in_macros).collect(),
            in_traits: files.par_iter().flat_map_iter(methods_of_traits).collect(),
            derefs,
            builds: Builds::default(),
            interfaces: Interfaces::default(),
            types: Kept::default(),
            imported: Imported::of(&files),
            files,
            definitions: named.definitions,
            cases: named.cases,
            macros: named.macros,
            passed_on: OnceLock::new(),
            one_meaning: Kept::default(),
            hidden: OnceLock::new(),
            orders: Orders::default(),
            exported: OnceLock::new(),
            passing_macros: OnceLock::new(),
            leaving_macros: OnceLock::new(),
            macro_inputs: OnceLock::new(),
            reach: Reach::of(&packages),
            packages,
            known: HashMap::new(),
            made: Made::default(),
            calls: Calls::default(),
        };
        project.known = project.places_of(known);
        project.made = Made::of(&project);
        project.add_made_types();
        // What we found out before did not know these types.
        project.interfaces = Interfaces::default();
        project.types = Kept::default();
        project.calls = Calls::of(&project);
        project
    }

    /// Adds the types that macros make to the others. The functions are not in there, because it
    /// is not always sure where one belongs to.
    fn add_made_types(&mut self) {
        let mut found = Vec::new();
        for (name, places) in self.made.all_defined() {
            let is_type = |at: &&Place| {
                let kind = self.file(at.file).tree.kind(at.node);
                matches!(kind, Kind::TypeDef { .. } | Kind::Interface { .. })
            };
            let types = places.iter().filter(is_type);
            found.extend(types.map(|&at| (name.to_owned(), at)));
        }
        for (name, at) in found {
            let places = self.definitions.entry(name).or_default();
            // The `User` in `make!(User)` only stands for it.
            let files = &self.files;
            let is_name = |at: &Place| {
                let kind = files[at.file.index()].tree.kind(at.node);
                matches!(kind, Kind::Path { .. })
            };
            places.retain(|at| !is_name(at));
            if !places.contains(&at) {
                places.push(at);
            }
        }
    }

    /// Finds the calls and functions with these names.
    fn places_of(&self, known: KnownMethods) -> HashMap<Place, Vec<Place>> {
        if known.is_empty() {
            return HashMap::new();
        }
        let mut functions = HashMap::new();
        let mut calls = HashMap::new();
        for (file, one) in self.files() {
            for node in one.tree.nodes() {
                let (name, found) = match one.tree.kind(node) {
                    Kind::Function { name, .. } => (name, &mut functions),
                    Kind::MethodCall { method, .. } => (method, &mut calls),
                    _ => continue,
                };
                let at = NameAt {
                    file: file.index(),
                    byte: name.start,
                };
                found.insert(at, Place { file, node });
            }
        }
        let is_test = |at: &Place| self.file(at.file).is_test(at.node);
        let unseen = unseen::methods(self, &known);
        let place = |(used, defined): (NameAt, Vec<NameAt>)| {
            let call = *calls.get(&used)?;
            let all = defined.iter().map(|at| functions.get(at).copied());
            // Without all of them, we do not know enough.
            let all = all.collect::<Option<Vec<Place>>>()?;
            // The other program can look at the code as it is for tests.
            let is_only_for_tests = !all.is_empty() && all.iter().all(is_test) && !is_test(&call);
            let method = self.file(call.file).tree.kind(call.node).name()?;
            let method = self.file(call.file).tree.text(method);
            let others = unseen.get(method).map_or(&[][..], Vec::as_slice);
            let has_seen_all = others.iter().all(|other| all.contains(other));
            // One of your macros can use its input for several types. It only saw one.
            let is_clear = has_seen_all && !is_only_for_tests && !self.is_in_own_macro(call);
            is_clear.then_some((call, all))
        };
        known.into_iter().filter_map(place).collect()
    }

    /// Whether some code is an input of a `macro_rules` of the project.
    fn is_in_own_macro(&self, at: Place) -> bool {
        let file = self.file(at.file);
        let mut around = file.tree.around(at.node);
        around.any(|id| {
            let Kind::Macro { path, .. } = file.tree.kind(id) else {
                return false;
            };
            let written = file.tree.kind(*path).name();
            let written = written.map(|name| file.tree.text(name));
            let names = file.names.globals(*path).iter();
            let names = names.filter_map(|name| name.rsplit("::").next());
            let mut names = names.chain(written);
            names.any(|name| !self.macros(name).is_empty())
        })
    }

    /// The project's own functions that a method can be, if another program told us.
    /// That is none for a method of a library. We only ask if we do not know it.
    pub fn known_method(&self, call: Place) -> Option<&[Place]> {
        self.known.get(&call).map(Vec::as_slice)
    }

    /// The file with this path.
    pub fn find(&self, path: &str) -> Option<FileId> {
        self.paths.get(path).copied()
    }

    /// Every file, sorted the way they were given.
    pub fn files(&self) -> impl Iterator<Item = (FileId, &File)> {
        (0..).map(FileId::new).zip(&self.files)
    }

    /// One file.
    pub fn file(&self, id: FileId) -> &File {
        &self.files[id.index()]
    }

    /// Which function calls which.
    pub fn calls(&self) -> &Calls {
        &self.calls
    }

    /// The own macros that make functions or types, where a call does not say which names they
    /// get. An example is a call in another macro, as in `make!($name)`.
    pub fn unclear_macros(&self) -> impl Iterator<Item = &str> {
        self.made.unclear()
    }

    /// What the project's own macros make.
    pub(crate) fn made(&self) -> &Made {
        &self.made
    }

    /// Everything defined with this full name. There can be several, for
    /// example one for each operating system.
    pub fn defined(&self, full_name: &str) -> &[Place] {
        self.definitions.get(full_name).map_or(&[], Vec::as_slice)
    }

    /// What `crate` can stand for.
    pub(crate) fn roots(&self) -> impl Iterator<Item = &str> {
        let roots = self.roots.iter().map(String::as_str);
        roots.chain([NO_PACKAGE])
    }

    /// Whether something in the project has this full name.
    pub(crate) fn is_defined(&self, full_name: &str) -> bool {
        self.definitions.contains_key(full_name)
            || self.cases.contains_key(full_name)
            || !self.made.defined(full_name).is_empty()
    }

    /// The full name of everything in the project that has one.
    pub(crate) fn defined_names(&self) -> impl Iterator<Item = &str> {
        self.definitions.keys().map(String::as_str)
    }

    /// Everything that is defined, with its full name.
    pub(crate) fn definitions(&self) -> impl Iterator<Item = (&str, Place)> {
        let all = self.definitions.iter();
        all.flat_map(|(name, places)| places.iter().map(|&at| (name.as_str(), at)))
    }

    /// Everything defined with a full name that ends with `wanted`, see
    /// [`Project::name_ends_with`].
    pub fn named(&self, wanted: &str) -> Vec<Place> {
        self.all_defined(|name| self.name_ends_with(name, wanted))
    }

    /// The same for [`Project::is_surely`].
    pub fn surely_named(&self, wanted: &str) -> Vec<Place> {
        self.all_defined(|name| self.is_surely(name, wanted))
    }

    /// Like [`Project::named`], for the cases of enums.
    pub fn named_cases(&self, wanted: &str) -> Vec<Place> {
        let cases = self.cases.iter();
        let found = cases.filter(|(name, _)| self.name_ends_with(name, wanted));
        found.flat_map(|(_, places)| places).copied().collect()
    }

    fn all_defined(&self, fits: impl Fn(&str) -> bool) -> Vec<Place> {
        let found = self.definitions.iter().filter(|(name, _)| fits(name));
        let made = self.made.all_defined().filter(|(name, _)| fits(name));
        let made = made.flat_map(|(_, places)| places);
        let found = found.flat_map(|(_, places)| places);
        found.chain(made).copied().collect()
    }

    /// The full names of the project's structs, enums and unions.
    pub fn own_types(&self) -> impl Iterator<Item = &str> {
        let is_type = |at: &Place| {
            let code = self.file(at.file).tree.kind(at.node);
            matches!(code, Kind::TypeDef { .. })
        };
        let all = self.definitions.iter();
        let types = all.filter(move |(_, places)| places.iter().any(is_type));
        types.map(|(name, _)| name.as_str())
    }

    /// Code that runs without a sign of it, see [`Hidden`].
    pub fn hidden(&self) -> &Hidden {
        self.hidden.get_or_init(|| Hidden::of(self))
    }

    /// Which macros can leave the function that uses them.
    pub(crate) fn leaving_macros(&self) -> &LeavingMacros {
        let find = || LeavingMacros::of(self);
        self.leaving_macros.get_or_init(find)
    }

    /// What a macro of the project does with its inputs. `call` is a use of it, such as
    /// `add!(x, y)`.
    pub fn macro_inputs(&self, call: Place) -> MacroInputs {
        let find = || AllMacroInputs::of(self);
        self.macro_inputs.get_or_init(find).at(self, call)
    }

    /// Whether some code is in a rule of a `macro_rules` that we could not fully read. Then a
    /// function can do more than what we see.
    pub fn is_in_unread_macro(&self, code: Place) -> bool {
        self.leaving_macros().is_in_unread(self, code)
    }

    /// In which order the code of a function, closure or `async` block runs. It remembers the
    /// last ones, so this is fast for one question after another.
    pub fn order_of(&self, root: Place) -> Arc<Order> {
        self.orders.get(self, root)
    }

    /// The name in a definition, such as `load` for `fn load() {}`.
    pub fn name_of(&self, definition: Place) -> Option<&str> {
        let tree = &self.file(definition.file).tree;
        tree.kind(definition.node)
            .name()
            .map(|name| tree.text(name))
    }

    /// Whether this is the definition of a constant or a `static`.
    pub fn is_constant(&self, place: Place) -> bool {
        let tree = &self.file(place.file).tree;
        matches!(tree.kind(place.node), Kind::Global { .. })
    }

    /// Whether this is a function with `self`.
    pub fn is_method(&self, function: Place) -> bool {
        let tree = &self.file(function.file).tree;
        let Kind::Function { params, .. } = tree.kind(function.node) else {
            return false;
        };
        let first = params.first().map(|&param| tree.kind(param));
        matches!(first, Some(Kind::Param { pattern, .. })
            if tree.kind(*pattern).name().is_some_and(|name| tree.text(name) == "self"))
    }

    /// Whether the project defines something with this name, also a macro or the case of an
    /// enum. See [`Project::name_ends_with`].
    pub fn has(&self, wanted: &str) -> bool {
        let last = wanted.rsplit("::").next().unwrap_or(wanted);
        let mut all = self.definitions.keys().chain(self.cases.keys());
        !self.macros(last.trim_end_matches('!')).is_empty() && last.ends_with('!')
            || all.any(|name| self.name_ends_with(name, wanted))
    }

    /// Whether a macro can write an `impl` for the trait with this name, where nobody sees it.
    /// So it is in `#[derive(Show)]` or `impl_it!(Page, Show)`, or an `impl Show for Page` has
    /// a macro in it. Only the last name counts.
    pub(crate) fn is_in_a_macro(&self, full_name: &str) -> bool {
        let last = full_name.rsplit("::").next().unwrap_or(full_name);
        self.in_macros.contains(last)
    }

    /// Every name that [`Project::is_in_a_macro`] says yes to.
    pub(crate) fn names_in_macros(&self) -> &HashSet<String> {
        &self.in_macros
    }

    /// Whether a trait of the project has a method with this name. It can be for every type.
    pub(crate) fn some_trait_has(&self, method: &str) -> bool {
        self.in_traits.contains(method)
    }

    /// Every case of an enum with this full name.
    pub fn cases(&self, full_name: &str) -> &[Place] {
        self.cases.get(full_name).map_or(&[], Vec::as_slice)
    }

    /// Whether this is a case of an enum with nothing in it, such as `Shape::Empty`. So it
    /// is a value, and not a function that makes one.
    pub fn is_empty_case(&self, full_name: &str) -> bool {
        let cases = self.cases(full_name);
        let is_empty = |at: &Place| {
            let code = self.file(at.file).tree.kind(at.node);
            matches!(code, Kind::Variant { parts, .. } if parts.is_empty())
        };
        !cases.is_empty() && cases.iter().all(is_empty)
    }

    /// Every `macro_rules` in the project with this name.
    pub fn macros(&self, name: &str) -> &[Place] {
        self.macros.get(name).map_or(&[], Vec::as_slice)
    }

    /// The `macro_rules` that a name stands for, such as the `fail` in `fail!(x)`. Empty for a
    /// macro of a library.
    pub fn macro_definitions(&self, name: Place) -> Vec<Place> {
        let file = self.file(name.file);
        let full = file.names.globals(name.node).iter();
        // Without an import, it can be from anywhere in the project.
        let own = full.filter(|name| !name.contains("::") || self.is_own(name));
        // It can have another name here.
        let mut last: Vec<&str> = own.filter_map(|name| name.rsplit("::").next()).collect();
        if file.names.globals(name.node).is_empty() {
            let tree = &file.tree;
            last.extend(tree.kind(name.node).name().map(|name| tree.text(name)));
        }
        last.sort_unstable();
        last.dedup();
        let places = last.into_iter().flat_map(|name| self.macros(name));
        places.copied().collect()
    }

    /// Every name of a `macro_rules` in the project, with where it is defined.
    pub fn all_macros(&self) -> impl Iterator<Item = (&str, &[Place])> {
        let macros = self.macros.iter();
        macros.map(|(name, places)| (name.as_str(), places.as_slice()))
    }

    /// What the calls of libraries do.
    pub fn libraries(&self) -> &Libraries {
        &self.libraries
    }

    /// What everything with this last name does, whatever type or module has it.
    pub fn effect_of(&self, name: &str) -> &Effect {
        self.libraries.named(name)
    }

    /// Whether this is so for one function or method of a library, by its full name.
    pub fn call_is(&self, name: &str, fact: CallFact) -> bool {
        self.libraries.call_is(name, fact)
    }

    /// Whether this is so for a type of a library, by its full name or only the last part of it.
    pub fn type_is(&self, name: &str, fact: TypeFact) -> bool {
        self.libraries.type_is(name, fact)
    }

    /// Every package, by folder.
    pub fn packages(&self) -> &[Package] {
        &self.packages
    }

    /// The package that a file is in. If there are several, that is the one with the closest folder
    /// above the file.
    pub fn package_of(&self, file: FileId) -> Option<&Package> {
        let file = self.file(file);
        let is_above = |folder: &str| match file.path.strip_prefix(folder) {
            Some(rest) => folder.is_empty() || rest.starts_with('/'),
            None => false,
        };
        let numbers = file.packages.iter().flatten();
        let number = numbers.min_by_key(|&&number| {
            let folder = &self.packages[number].folder;
            (Reverse(is_above(folder).then_some(folder.len())), number)
        })?;
        self.packages.get(*number)
    }

    /// The functions and methods that other packages can call, see [`Project::is_exported`].
    pub fn exported_functions(&self) -> Vec<Place> {
        let all = self.files().flat_map(|(file, File { tree, names, .. })| {
            let definitions = names.definitions().iter();
            let functions =
                definitions.filter(|&&node| matches!(tree.kind(node), Kind::Function { .. }));
            functions.map(move |&node| Place { file, node })
        });
        all.filter(|&place| self.is_exported(place)).collect()
    }

    /// Whether the code can use a package. Without any in a `Cargo.toml`, such as in an
    /// example, nobody knows, so it can be each one.
    pub fn can_use(&self, package: &str) -> bool {
        self.dependencies.is_empty() || self.dependencies.contains(package)
    }

    /// Whether a full name is for something in one of the project's own packages.
    pub fn is_own(&self, full_name: &str) -> bool {
        let ends = full_name.match_indices("::").map(|(end, _)| end);
        // `my_app::bin::tool` is the longest one there is.
        let mut packages = ends.take(3).map(|end| &full_name[..end]);
        packages.any(|name| self.is_root(name))
    }

    /// Whether this is what `crate` means somewhere, and not something in it.
    pub(crate) fn is_root(&self, full_name: &str) -> bool {
        full_name == NO_PACKAGE || self.roots.contains(full_name)
    }

    /// The same for the name of a value or a macro, such as `is_safe` or `ensure!`. Also
    /// if nobody says where it comes from. A macro may have made it, it is from a
    /// `use checks::*`, or it belongs to a type parameter.
    pub fn can_be_own(&self, full_name: &str) -> bool {
        let first = full_name.split("::").next().unwrap_or(full_name);
        let is_of_nobody =
            first == full_name || first.starts_with(|c: char| c == '<' || c.is_uppercase());
        self.is_own(full_name) || is_of_nobody && !std_names::is_always_there(first)
    }

    /// Whether some code is in a module such as `crate::db`, or in one inside it.
    pub fn is_in(&self, at: Place, module: &str) -> bool {
        let file = self.file(at.file);
        let inner = file.names.module_at(&file.tree, at.node);
        let inner = inner.map(|index| file.names.module_name(index));
        let mut all = file.modules.iter().map(String::as_str).chain(inner);
        all.any(|own| self.name_starts_with(own, module))
    }

    /// Whether some code is part of every build, so there is no `#[cfg(windows)]` around it,
    /// and it is not in a test or in a macro.
    pub fn is_always_there(&self, at: Place) -> bool {
        let file = self.file(at.file);
        let tree = &file.tree;
        let is_macro = |id: NodeId| match tree.kind(id) {
            Kind::Macro { .. } => true,
            Kind::Other { name, .. } => *name == "macro_rules",
            _ => false,
        };
        let mut around = std::iter::once(at.node).chain(tree.around(at.node));
        !file.is_test(at.node)
            && !around.any(is_macro)
            && self.is_built(at, NOTHING_KNOWN) == Some(true)
    }

    /// The full names a call, macro, definition or name may have, such as
    /// `sqlx::query`. Empty for `x.f()` and `x.name` if the type of `x` is not known.
    ///
    /// A `$name` in an own macro has the names of everything that the calls of the macro give.
    pub fn full_names(&self, at: Place) -> Vec<String> {
        let mut names = self.names_as_written(at);
        for name in &mut names {
            if let Some(full) = self.made.name_from_here(self, at, name) {
                *name = full;
            }
        }
        self.made.full_names(self, at, &names).unwrap_or(names)
    }

    fn names_as_written(&self, at: Place) -> Vec<String> {
        let file = self.file(at.file);
        match file.tree.kind(at.node) {
            Kind::MethodCall { .. } => self.method_names(at),
            Kind::Field { .. } | Kind::FieldDef { .. } => self.field_name(at).into_iter().collect(),
            Kind::Variant { .. } => self.case_name(at).into_iter().collect(),
            Kind::Named { .. } if self.is_named_field(at) => {
                self.field_name(at).into_iter().collect()
            }
            _ => {
                let name = file.tree.name_node(at.node);
                // A `$name` in a macro, also in `$name(x)`.
                if matches!(file.tree.kind(name), Kind::Other { name, .. } if *name == "metavariable")
                {
                    return vec![file.tree.text(file.tree.node(name).span).to_owned()];
                }
                let names = file.names.globals(name);
                match self.of_parameter(at, names) {
                    needed if needed.is_empty() => names.to_vec(),
                    needed => needed,
                }
            }
        }
    }

    /// Whether this is the `id` in `User { id: 1 }` or `User { id, .. }`, and not the one of an
    /// attribute or a macro.
    fn is_named_field(&self, at: Place) -> bool {
        let tree = &self.file(at.file).tree;
        let around = tree.node(at.node).parent.map(|id| tree.kind(id));
        matches!(
            around,
            Some(Kind::New { .. } | Kind::Pattern { path: Some(_), .. })
        )
    }

    /// For `T::save(x)` in `fn f<T: Store>()`, the name `crate::Store::save`.
    fn of_parameter(&self, at: Place, names: &[String]) -> Vec<String> {
        let parts = names.iter().filter_map(|name| {
            let (owner, method) = name.rsplit_once("::")?;
            let is_it = owner.starts_with('<');
            is_it.then(|| self.needed_methods(at, owner, method))
        });
        parts.flatten().collect()
    }

    /// Whether one of the full names ends with `wanted`. The name in the code
    /// counts too, if a `pub use` leads from there to the real one.
    ///
    /// For a method on something that a library made, this can be a guess, as with the `nest` in
    /// `Router::new().route(..).nest(..)`. [`Project::is_surely_named`] never guesses.
    pub fn is_named(&self, at: Place, wanted: &str) -> bool {
        let fits = |name: &str| self.name_ends_with(name, wanted);
        self.has_name(at, wanted, fits) || self.may_have_name(at, wanted, fits)
    }

    fn may_have_name(&self, at: Place, wanted: &str, fits: impl Fn(&str) -> bool) -> bool {
        let tree = &self.file(at.file).tree;
        let Kind::MethodCall { method, .. } = *tree.kind(at.node) else {
            return false;
        };
        // The name is the fastest to check. Without a `::`, it says nothing about the type.
        wanted.contains("::")
            && wanted.ends_with(tree.text(method))
            && self.method_names(at).is_empty()
            && self.guessed_names(at).iter().any(|name| fits(name))
    }

    /// The same for [`Project::is_surely`].
    pub fn is_surely_named(&self, at: Place, wanted: &str) -> bool {
        self.has_name(at, wanted, |name| self.is_surely(name, wanted))
    }

    /// Like [`Project::is_surely_named`], for what the library files of a user say. That counts in
    /// every rule and hides the code of the function, so it is stricter. The whole name has to be
    /// equal, and the code cannot have another one, as it has with two imports after a `#[cfg]`.
    pub fn is_exactly_named(&self, at: Place, wanted: &str) -> bool {
        let file = self.file(at.file);
        let is_it = |name: &str| self.is_exactly(name, wanted);
        if let Kind::MethodCall { method, .. } = file.tree.kind(at.node) {
            return wanted.ends_with(file.tree.text(*method)) && {
                let names = self.full_names(at);
                let first = names.iter().position(|name| is_it(name));
                // The `Arc` of an `Arc<Client>` has methods too, and those win.
                let is_other = |name: &String| {
                    let (ty, method) = name.rsplit_once("::").unwrap_or(("", name));
                    has_method(ty, method)
                };
                first.is_some_and(|first| !names[..first].iter().any(is_other))
            };
        }
        let mut names = self.full_names(at);
        // After one `use billing::*;`, we only know that a `quote` is in there if nothing else here
        // has that name.
        if let [one, other] = &names[..] {
            let short = [one, other].into_iter().find(|name| !name.contains("::"));
            if let Some(short) = short.cloned() {
                names.retain(|name| *name != short);
            }
        }
        let all = |names: &[&str]| !names.is_empty() && names.iter().all(|name| is_it(name));
        let written = file.names.written(file.tree.name_node(at.node));
        let written: Vec<&str> = written.map(|written| written.name).collect();
        all(&names.iter().map(String::as_str).collect::<Vec<_>>())
            || !self.is_named_by_a_call(at) && all(&written)
    }

    /// The same for a full name. In a workspace, `crate::db` can be in several packages, and then
    /// nobody knows which one somebody means.
    pub fn is_exactly(&self, full_name: &str, wanted: &str) -> bool {
        let wanted = &*std_names::without_core(wanted);
        match self.own_name(full_name, wanted) {
            Some((name, wanted)) => {
                let is_it =
                    name == wanted || self.all_passed_on().is_surely_same(self, full_name, wanted);
                is_it && self.has_one_meaning(wanted)
            }
            None if wanted.starts_with("std::") => std_names::is_same(full_name, wanted),
            None => full_name == wanted,
        }
    }

    /// Everything in the project that has exactly this name.
    pub fn exactly_named(&self, wanted: &str) -> Vec<Place> {
        self.all_defined(|name| self.is_exactly(name, wanted))
    }

    /// Whether several packages have a `crate::db::load` of their own, for a name such as this one.
    pub fn is_in_several_packages(&self, name: &str) -> bool {
        let name = name.strip_prefix("crate::");
        name.is_some_and(|name| !self.has_one_meaning(name))
    }

    /// Whether a name is for the same thing in every package that has it. It has no `crate::` in
    /// front.
    fn has_one_meaning(&self, wanted: &str) -> bool {
        self.one_meaning.get(wanted.to_owned(), || {
            let here = self.roots().map(|root| format!("{root}::{wanted}"));
            let mut names: HashSet<String> = here.collect();
            names.extend(self.all_passed_on().names_of(self, wanted));
            let places = names.iter().map(|name| {
                let places = self.defined(name).iter().chain(self.made.defined(name));
                places.copied().collect::<HashSet<Place>>()
            });
            let mut places = places.filter(|places| !places.is_empty());
            let first = places.next().unwrap_or_default();
            // A library and a program can both use one file.
            places.all(|other| !other.is_disjoint(&first))
        })
    }

    fn all_passed_on(&self) -> &PassedOn {
        self.passed_on.get_or_init(|| PassedOn::of(self))
    }

    /// The full names of the `macro_rules` with this last name, by the module it is in. With
    /// `#[macro_export]`, it is at the top of its package.
    pub fn names_of_macro(&self, name: &str, definition: Place) -> Vec<String> {
        let file = self.file(definition.file);
        let tree = &file.tree;
        let is_exported = tree.extra(definition.node).iter().any(|&id| {
            matches!(tree.kind(id), Kind::Attribute { path, .. }
                if tree.text(tree.node(*path).span) == "macro_export")
        });
        let inner = file.names.module_at(tree, definition.node);
        let modules: Vec<&str> = match inner {
            _ if is_exported => file.roots.iter().map(String::as_str).collect(),
            Some(index) => vec![file.names.module_name(index)],
            None => file.modules.iter().map(String::as_str).collect(),
        };
        let names = modules.iter().map(|module| format!("{module}::{name}"));
        names.collect()
    }

    /// The files where the programs and libraries start that a file is a part of.
    pub fn starts_of(&self, file: FileId) -> Vec<FileId> {
        let mut starts = Vec::new();
        let mut seen = HashSet::from([file]);
        let mut todo = vec![file];
        while let Some(next) = todo.pop() {
            let above = &self.file(next).above;
            if above.is_start {
                starts.push(next);
            }
            let more = above.lines.iter().map(|line| line.at.file);
            todo.extend(more.filter(|&file| seen.insert(file)));
        }
        starts
    }

    fn has_name(&self, at: Place, wanted: &str, fits: impl Fn(&str) -> bool) -> bool {
        let file = self.file(at.file);
        if self.is_named_by_a_call(at) {
            return self.full_names(at).iter().any(|name| fits(name));
        }
        // The type of a field can be from a macro too.
        let made = |name: &str| self.made.name_from_here(self, at, name);
        let fits = |name: &str| fits(name) || made(name).is_some_and(|name| fits(&name));
        match file.tree.kind(at.node) {
            // Finding the type takes longer than comparing the name.
            Kind::MethodCall { method, .. } => {
                wanted.ends_with(file.tree.text(*method))
                    && self.method_names(at).iter().any(|name| fits(name))
            }
            kind @ (Kind::Field { .. } | Kind::FieldDef { .. } | Kind::Named { .. })
                if !matches!(kind, Kind::Named { .. }) || self.is_named_field(at) =>
            {
                let name = kind.name().map(|name| file.tree.text(name));
                name.is_none_or(|name| wanted.ends_with(name))
                    && self.field_name(at).is_some_and(|name| fits(&name))
            }
            Kind::Variant { .. } => self.case_name(at).is_some_and(|name| fits(&name)),
            _ => {
                let node = file.tree.name_node(at.node);
                let names = file.names.globals(node);
                // For the `T::save` of a `T: Store`, that is `Store::save`.
                let is_it = |name: &str| {
                    name.starts_with('<')
                        && name
                            .rsplit("::")
                            .next()
                            .is_some_and(|last| wanted.ends_with(last))
                };
                let needed = || self.of_parameter(at, names).iter().any(|name| fits(name));
                names.iter().any(|name| fits(name))
                    || file.names.written(node).any(|written| fits(written.name))
                    || names.iter().any(|name| is_it(name)) && needed()
            }
        }
    }

    /// Whether this has its name from the call of a macro, as with `fn $name()` or `$name::new()`,
    /// or as the `Key` after a `make!(Key)`.
    fn is_named_by_a_call(&self, at: Place) -> bool {
        if !self.made.can_name(at) {
            return false;
        }
        let file = self.file(at.file);
        let tree = &file.tree;
        let own = tree.kind(at.node).name().map(|name| tree.text(name));
        let mut names = file.names.globals(tree.name_node(at.node)).iter();
        matches!(tree.kind(at.node), Kind::Other { name, .. } if *name == "metavariable")
            || own.is_some_and(|name| name.starts_with('$'))
            || names.any(|name| name.contains('$') || self.made.is_from_here(name))
    }

    /// Whether a full name ends with `wanted`, so `sqlx::query` is found by
    /// `query` and `sqlx::query`. A `wanted` that starts with `crate` has to
    /// match a whole name in one of the project's own packages, or the one that a
    /// `pub use` gives it. And `std` is always the real one, also if it is called `core`.
    pub fn name_ends_with(&self, full_name: &str, wanted: &str) -> bool {
        self.ends_with(full_name, wanted, PassedOn::is_same)
    }

    /// Like [`Project::name_ends_with`], for a name that makes code safe. If a `pub use`
    /// gives something that name, it has to be the only thing with it, and it has to be
    /// there always. So nobody can add another one by accident, or to get around a rule.
    pub fn is_surely(&self, full_name: &str, wanted: &str) -> bool {
        self.ends_with(full_name, wanted, PassedOn::is_surely_same)
    }

    fn ends_with(
        &self,
        full_name: &str,
        wanted: &str,
        is_passed_on: fn(&PassedOn, &Project, &str, &str) -> bool,
    ) -> bool {
        let wanted = &*std_names::without_core(wanted);
        match self.own_name(full_name, wanted) {
            Some((name, wanted)) => {
                name == wanted || is_passed_on(self.all_passed_on(), self, full_name, wanted)
            }
            None if wanted.starts_with("std::") => std_names::is_same(full_name, wanted),
            None => match full_name.strip_suffix(wanted) {
                // A package can be called `folder/name`, see below.
                Some(before) => {
                    before.is_empty() || before.ends_with("::") || before.ends_with('/')
                }
                None => false,
            },
        }
    }

    /// Whether a full name is `wanted` or something in it, so `stripe` finds
    /// `stripe::Charge`. `crate` finds everything in the project.
    ///
    /// If the project has a package with the same name as one from outside, it is
    /// called `folder/name`. Then both count.
    pub fn name_starts_with(&self, full_name: &str, wanted: &str) -> bool {
        let wanted = &*std_names::without_core(wanted);
        if wanted == "crate" {
            return self.roots.contains(full_name) || self.is_own(full_name);
        }
        let is_in = |name: &str, wanted: &str| match name.strip_prefix(wanted) {
            Some(after) => after.is_empty() || after.starts_with("::"),
            None => false,
        };
        match self.own_name(full_name, wanted) {
            Some((name, wanted)) => is_in(name, wanted),
            None if wanted.starts_with("std::") => is_in(&std_names::usual(full_name), wanted),
            None => is_in(full_name, wanted) || is_in(without_folder(full_name), wanted),
        }
    }

    /// For a `wanted` such as `crate::db`, removes what `crate` stands for from
    /// both names.
    fn own_name<'a, 'w>(&self, full_name: &'a str, wanted: &'w str) -> Option<(&'a str, &'w str)> {
        let wanted = wanted.strip_prefix("crate::")?;
        Some((self.without_root(full_name).unwrap_or_default(), wanted))
    }

    /// A name without what `crate` stands for. `None` if it is not from here.
    pub(crate) fn without_root<'a>(&self, full_name: &'a str) -> Option<&'a str> {
        let ends = full_name.match_indices("::").map(|(end, _)| end);
        // `my_app::bin::tool` is the longest one there is.
        let ends: Vec<usize> = ends.take(3).collect();
        let root = ends
            .iter()
            .rev()
            .find(|&&end| self.roots.contains(&full_name[..end]));
        let is_loose = |end: &&usize| &full_name[..**end] == NO_PACKAGE;
        let root = root.or(ends.first().filter(is_loose))?;
        Some(&full_name[root + 2..])
    }

    /// The start of a full name, up to what is directly inside `parent`. For
    /// `crate`, `my_app::db::users::load` gives `my_app::db`.
    pub(crate) fn directly_in<'a>(&self, parent: &str, full_name: &'a str) -> Option<&'a str> {
        let inside = |name: &'a str, parent: &str| name.strip_prefix(parent)?.strip_prefix("::");
        let rest = match (parent, self.own_name(full_name, parent)) {
            ("crate", _) => self.without_root(full_name),
            (_, Some((name, _))) => inside(name, parent.strip_prefix("crate::")?),
            _ => inside(full_name, parent).or_else(|| inside(without_folder(full_name), parent)),
        };
        let rest = rest?;
        let length = rest.find("::").unwrap_or(rest.len());
        Some(&full_name[..full_name.len() - rest.len() + length])
    }
}

/// A name without the folder that tells it apart from a package outside, as in
/// `folder/name::load`.
fn without_folder(full_name: &str) -> &str {
    let package = full_name.split("::").next().unwrap_or(full_name);
    let folder = package.rfind('/').map_or(0, |end| end + 1);
    &full_name[folder..]
}

/// The names of all methods in the traits of a file.
fn methods_of_traits(file: &File) -> impl Iterator<Item = String> {
    let tree = &file.tree;
    let traits = file.names.definitions().iter();
    let items = traits.flat_map(|&id| match tree.kind(id) {
        Kind::Interface { items, .. } => &items[..],
        _ => &[],
    });
    items.filter_map(|&item| match tree.kind(item) {
        Kind::Function { name, .. } => Some(tree.text(*name).to_owned()),
        _ => None,
    })
}

/// The names of traits and types in the macros of a file, see [`Project::is_in_a_macro`].
fn names_in_macros(file: &File) -> impl Iterator<Item = String> {
    let tree = &file.tree;
    let is_macro = |id: NodeId| matches!(tree.kind(id), Kind::Macro { .. });
    let spans = tree.nodes().filter_map(move |id| match tree.kind(id) {
        Kind::Attribute { .. } => Some(tree.node(id).span),
        Kind::Impl {
            interface: Some(interface),
            items,
            ..
        } => {
            let has_macro = items.iter().any(|&id| is_macro(id));
            has_macro.then(|| tree.node(*interface).span)
        }
        Kind::Macro { .. } => {
            let mut around = tree.around(id);
            let is_code = around.any(|id| matches!(tree.kind(id), Kind::Function { .. }));
            (!is_code).then(|| tree.node(id).span)
        }
        _ => None,
    });
    let words = spans.flat_map(|span| tree.tokens(span));
    let words = words.map(|&word| tree.text(word));
    let names = words.filter(|word| word.starts_with(char::is_uppercase));
    names.map(str::to_owned)
}
