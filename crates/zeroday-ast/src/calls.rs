//! Which function calls which.
//!
//! Rules only get the calls we are sure about. For `other.f()` that means the
//! type of `other` is written down. Guessing by name would be worse, because a
//! `clone` often calls `clone` on something inside. Following data needs the
//! unsure ones too, and [`Calls::targets_of`] can give every method with the name
//! that is in a package that the caller can use.
//!
//! A function that is passed on, as in `list.map(f)`, counts as called. A constant or `static`
//! counts as a function without inputs, and each use of it as a call.

mod around;
mod inputs;
mod leads;
mod macros;

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::OnceLock;

use rayon::prelude::*;

use crate::circles::groups;
use crate::project::{File, FileId, Place, Project};
use crate::ty::{LIST, TUPLE};
use crate::{Kind, NodeId, Tree, std_methods};

use macros::Macros;

pub use leads::{Leads, Walk};

/// One call in a function.
#[derive(Clone, Debug)]
struct Call {
    node: NodeId,
    found: Found,
    /// For a method of an unknown type, where [`Calls::same_name`] has all with
    /// its name.
    same_name: Option<usize>,
    /// Whether there are too many of those to list.
    is_too_common: bool,
}

/// How many functions one call can go to. Real calls have a few at most.
pub const MAX_TARGETS: usize = 16;

/// In place of the name of a type.
const ANY: &str = "";

/// The project's own functions that a call can go to.
#[derive(Clone, Debug, Default)]
struct Found {
    functions: Vec<usize>,
    /// Whether we could not tell which one it is.
    is_unsure: bool,
    /// Whether there are more.
    is_cut: bool,
}

impl Found {
    /// The functions, if it is sure that the call goes to one of them.
    fn sure(&self) -> &[usize] {
        match self.is_unsure {
            true => &[],
            false => &self.functions,
        }
    }

    fn add(&mut self, other: Found) {
        self.functions.extend(other.functions);
        self.functions.sort_unstable();
        self.functions.dedup();
        self.is_cut |= other.is_cut || self.functions.len() > MAX_TARGETS;
        self.is_unsure |= other.is_unsure || self.is_cut;
        self.functions.truncate(MAX_TARGETS);
    }

    fn is_empty(&self) -> bool {
        self.functions.is_empty()
    }

    fn certainty(&self) -> Certainty {
        match (self.is_empty(), self.is_unsure) {
            (true, _) => Certainty::SameName,
            (false, true) => Certainty::OneOfFew,
            (false, false) => Certainty::Sure,
        }
    }
}

/// How sure it is that a call goes to a function of the project.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Certainty {
    /// Nobody wrote down what `x` is in `x.save()`, and the function is a `save` that can be
    /// used there. So many of these are wrong.
    SameName,
    /// To this function or to a few others, such as the `save` of each type with the trait
    /// `Store` if `x` is a `&dyn Store`.
    OneOfFew,
    /// Always to this function. With a `#[cfg]`, there can be several versions of it.
    Sure,
}

/// A call that can go to a function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caller {
    /// The call.
    pub call: Place,
    /// Whether it goes there for sure.
    pub certainty: Certainty,
}

/// A call, and the project's own functions it can go to.
#[derive(Clone, Debug)]
pub struct Targets {
    /// The call.
    pub node: NodeId,
    /// The functions. Often there is one, but `X::from(a)` can go to several.
    pub functions: Vec<Place>,
    /// Whether some are left out, because there are far too many.
    pub is_cut: bool,
    /// How sure it is that the call goes to them.
    pub certainty: Certainty,
}

impl Targets {
    /// Whether the call goes to one of them for sure, and nowhere else.
    pub fn is_sure(&self) -> bool {
        self.certainty == Certainty::Sure
    }
}

/// One function of the project, or a constant.
#[derive(Debug)]
struct Function {
    place: Place,
    calls: Vec<Call>,
    is_constant: bool,
}

impl Function {
    /// Where its calls are, and the functions each one goes to for sure.
    fn places(&self) -> impl Iterator<Item = (Place, &[usize])> {
        self.calls.iter().map(|call| {
            let place = Place {
                node: call.node,
                ..self.place
            };
            (place, call.found.sure())
        })
    }
}

/// Whether something is not always there in its file, such as the methods in a
/// `#[cfg(windows)] impl User`.
fn is_conditional(tree: &Tree, node: NodeId) -> bool {
    let mut nodes = std::iter::once(node).chain(tree.around(node));
    nodes.any(|id| tree.is_conditional(id))
}

/// The `impl` or `trait` with a method, if the project adds this method to types of others, as
/// in `impl Users for PgPool`. A trait can have its code too. Also has the names of the type
/// or the trait.
fn added_by<'a>(
    project: &'a Project,
    file: &'a File,
    method: NodeId,
) -> Option<(NodeId, &'a [String])> {
    let mut around = file.tree.around(method);
    around.find_map(|id| match file.tree.kind(id) {
        Kind::Impl { target, .. } => {
            let names = file.names.globals(*target);
            let is_own = |names: &[String]| names.iter().any(|name| project.is_own(name));
            if !is_own(names) {
                return Some((id, names));
            }
            // `type Db = Pool<Postgres>` is not a type of its own.
            let [name] = names else {
                return None;
            };
            let [at] = project.defined(name)[..] else {
                return None;
            };
            let file = project.file(at.file);
            let Kind::TypeAlias { ty, .. } = file.tree.kind(at.node) else {
                return None;
            };
            let real = file.names.globals(*ty);
            (!real.is_empty() && !is_own(real)).then_some((id, real))
        }
        Kind::Interface { .. } => Some((id, file.names.globals(id))),
        _ => None,
    })
}

/// Whether a method is in the `impl` of a trait that is not from the project, as `call` is in
/// `impl Service<Request> for App`.
fn is_of_another_trait(project: &Project, file: &File, method: NodeId) -> bool {
    let mut around = file.tree.around(method);
    around.any(|id| match file.tree.kind(id) {
        Kind::Impl {
            interface: Some(interface),
            ..
        } => {
            let names = file.names.globals(*interface);
            !names.iter().any(|name| project.is_own(name))
        }
        _ => false,
    })
}

fn last_of(name: &str) -> String {
    let last = name.rsplit("::").next().unwrap_or(name);
    real_name(last).to_owned()
}

/// Some libraries have a second name for a type, such as sqlx with `type PgPool = Pool<Postgres>`.
fn real_name(last: &str) -> &str {
    match last {
        "AnyPool" | "MySqlPool" | "PgPool" | "SqlitePool" => "Pool",
        _ => last,
    }
}

/// Whether a type is a standard text or list, by its full name. It also has the methods of a
/// `str` or a `[u8]`.
pub fn is_text_or_list(ty: &str) -> bool {
    matches!(ty, "String" | "Vec" | "str" | LIST)
}

/// Whether nobody says where a type comes from. A macro may have made it, or it is from a
/// `use web::*`.
fn is_of_nobody(ty: &str) -> bool {
    let is_std = matches!(
        ty,
        "BTreeMap"
            | "BTreeSet"
            | "Box"
            | "HashMap"
            | "HashSet"
            | "Option"
            | "Result"
            | "String"
            | "Vec"
    );
    ty.starts_with(char::is_uppercase) && !ty.contains("::") && !is_std
}

/// Where a method is, and its trait. Code can also get one from a package that it
/// knows nothing about, if it knows the trait.
fn homes<'a>(project: &'a Project, file: &'a File, method: NodeId) -> Homes<'a> {
    const ANYWHERE: &[Option<usize>] = &[None];

    let mut homes = vec![&file.packages[..]];
    for id in file.tree.around(method) {
        let Kind::Impl {
            interface: Some(interface),
            ..
        } = file.tree.kind(id)
        else {
            continue;
        };
        for name in file.names.globals(*interface) {
            let traits = project.defined(name).iter();
            homes.extend(traits.map(|at| &project.file(at.file).packages[..]));
            // It is not ours, or a macro made it.
            if project.defined(name).is_empty() {
                homes.push(ANYWHERE);
            }
        }
    }
    homes.sort_unstable();
    homes.dedup();
    homes
}

/// The last name of the trait that a method is from.
fn trait_of(file: &File, method: NodeId) -> Option<&str> {
    let tree = &file.tree;
    let name = match tree.kind(tree.node(method).parent?) {
        Kind::Impl { interface, .. } => tree.kind((*interface)?).name(),
        kind @ Kind::Interface { .. } => kind.name(),
        _ => None,
    };
    name.map(|name| tree.text(name))
}

/// The traits that the code in a file can use. A method of any other trait cannot be called
/// there if the type is known.
#[derive(Default)]
struct Visible<'a> {
    /// The last names of all imports and of the traits in the file.
    names: HashSet<&'a str>,
    /// Whether it has a `use a::*` for a module of the project in another file.
    is_open: bool,
}

impl<'a> Visible<'a> {
    fn of(project: &'a Project, file: &'a File) -> Self {
        let tree = &file.tree;
        let mut visible = Visible::default();
        for id in tree.nodes() {
            match tree.kind(id) {
                Kind::Interface { name, .. } => {
                    visible.names.insert(tree.text(*name));
                }
                Kind::Import { star: true, .. } => {
                    let modules = file.names.globals(id);
                    let is_here = |name: &String| {
                        let mut inner = file.names.module_names();
                        file.modules.contains(name) || inner.any(|inner| inner == name)
                    };
                    let mut others = modules.iter().filter(|name| !is_here(name));
                    let is_own = |module: &String| project.is_own(&format!("{module}::*"));
                    visible.is_open |= modules.is_empty() || others.any(is_own);
                }
                Kind::Import { path, .. } => {
                    visible
                        .names
                        .extend(path.last().map(|&name| tree.text(name)));
                }
                _ => {}
            }
        }
        visible
    }

    fn has(&self, name: &str) -> bool {
        self.is_open || self.names.contains(name)
    }
}

/// The packages of one or more files. Code that can use one of them can also use what
/// is in them.
type Homes<'a> = Vec<&'a [Option<usize>]>;

/// How many inputs a method has without `self`, or a call. `None` if a `#[cfg]` can
/// change that.
type Count = Option<usize>;

/// Counts the inputs of a method or the arguments of a call.
fn count(file: &File, items: &[NodeId]) -> Count {
    let is_plain = items.iter().all(|&item| file.tree.extra(item).is_empty());
    is_plain.then_some(items.len())
}

/// Which methods of the project a call can go to if nobody says its type.
#[derive(Clone, Debug, PartialEq)]
pub enum Guess {
    /// None of them.
    Nothing,
    /// Only those that the project adds to types of others, as with `impl Users for PgPool`.
    /// Has the type if we know it.
    Added(Option<String>),
    /// Those that are not from a trait of others, as `call` in `impl Service<R> for App` is.
    Own,
    /// Those in an `impl UserBuilder`, for the last name of the type that it builds.
    Builder(String),
    /// All with its name.
    Any,
}

/// The project's own methods, by number.
#[derive(Default)]
struct Methods<'a> {
    /// By their name, and by where they are and how many inputs they have.
    by_name: HashMap<&'a str, HashMap<(Homes<'a>, Count), Vec<usize>>>,
}

/// Where a call can go if no method of the project has the type in its name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Others {
    /// Nowhere. It is a method of a library.
    Nothing,
    /// To those that the project adds to these types or to all types, if a trait that the file
    /// knows has them.
    Added(Vec<String>, FileId),
    /// To all with its name.
    Any,
}

/// Which one is meant if a type has several methods with one name.
#[derive(Clone, Copy)]
enum Whose<'a> {
    /// The one of the type itself comes before those from traits.
    Itself,
    /// Only the one from this trait.
    Trait(&'a str),
}

/// The map of all calls between the project's functions.
#[derive(Debug, Default)]
pub struct Calls {
    functions: Vec<Function>,
    numbers: HashMap<Place, usize>,
    /// The traits each type has.
    traits: HashMap<String, Vec<String>>,
    /// The types that have each trait.
    types: HashMap<String, Vec<String>>,
    /// The methods in `impl Trait for ..`, by the last name of the trait and their own.
    /// This also has those for a type without a name, such as `[u8]`.
    implemented: HashMap<(String, String), Vec<usize>>,
    /// The same by the full name of the method in the trait, for types without a name such
    /// as `[u8]`.
    of_unnamed: HashMap<String, Vec<usize>>,
    /// The methods with the same name that a package can use, for all names that
    /// are not too common there.
    same_name: Vec<Vec<usize>>,
    /// The names of the methods that the project adds to types of others, with the last
    /// names of these types. That is `ANY` if it can be all types.
    added: HashMap<String, HashSet<String>>,
    /// The same for each of these methods, by its number.
    added_to: HashMap<usize, HashSet<String>>,
    /// For each method in an `impl UserBuilder`, the name of the builder.
    builders: HashMap<usize, String>,
    /// The methods that are not from a trait of others, by number.
    own: HashSet<usize>,
    own_names: HashSet<String>,
    /// All functions and methods by their name.
    by_name: HashMap<String, Vec<Place>>,
    /// The names of those that a trait has without code.
    declared: HashSet<String>,
    /// For each function, every call that can go to it.
    callers: OnceLock<Vec<Vec<Caller>>>,
    macros: OnceLock<Macros>,
    /// The names in calls that can go to too many functions.
    too_common: HashSet<String>,
    /// The same for calls where the types say that they go to one of very many.
    cut: HashSet<String>,
}

impl Calls {
    /// Whether the project adds a method with this name to a type that is not its
    /// own.
    pub fn is_added(&self, method: &str) -> bool {
        self.added.contains_key(method)
    }

    /// Whether the project has a method with this name that is not from a trait of others.
    pub fn has_own(&self, method: &str) -> bool {
        self.own_names.contains(method)
    }

    /// Whether all functions with this name are methods that are not from a trait of others.
    pub fn has_only_own(&self, method: &str) -> bool {
        let is_own = |place: &Place| {
            let number = self.numbers.get(place);
            number.is_some_and(|number| self.own.contains(number))
        };
        let all = self.by_name.get(method);
        all.is_some_and(|all| all.iter().all(is_own))
    }

    /// The same as [`Calls::is_added`] for one type, by its full name.
    pub fn is_added_to(&self, method: &str, ty: &str) -> bool {
        let types = self.added.get(method);
        types.is_some_and(|types| Self::is_one_of(types, ty))
    }

    /// Whether a type of others, by its full name, is one of these last names.
    fn is_one_of(types: &HashSet<String>, ty: &str) -> bool {
        let last = real_name(ty.rsplit("::").next().unwrap_or(ty));
        // It has the methods of what is in it too.
        let inner = match last {
            "String" => "str",
            "PathBuf" => "Path",
            "OsString" => "OsStr",
            "Arc" | "Box" | "Cow" | "Rc" => return true,
            _ => last,
        };
        [ANY, last, inner].iter().any(|&name| types.contains(name))
    }

    /// Whether a trait of the project has a method with this name, but no code for it.
    pub fn is_declared(&self, method: &str) -> bool {
        self.declared.contains(method)
    }

    /// Every function and method of the project that has code and this last name.
    pub fn with_last_name(&self, name: &str) -> &[Place] {
        self.by_name.get(name).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn of(project: &Project) -> Self {
        let mut calls = Calls::default();
        let methods = calls.read_definitions(project);
        let functions = calls.functions.par_iter();
        let found: Vec<_> = functions
            .map(|function| calls.calls_of(project, &methods, function.place))
            .collect();
        // By their name, the packages of the file that calls them, the number of arguments and
        // the types that they can be for.
        type Key<'a> = (&'a str, &'a [Option<usize>], Count, Others);
        let mut lists: HashMap<Key, Option<usize>> = HashMap::new();
        let mut visible: HashMap<FileId, Visible> = HashMap::new();
        for (number, found) in found.into_iter().enumerate() {
            let file = project.file(calls.functions[number].place.file);
            let mut all = Vec::new();
            for (mut call, others) in found {
                if let Kind::MethodCall { method, args, .. } = file.tree.kind(call.node)
                    && others != Others::Nothing
                {
                    let key = (
                        file.tree.text(*method),
                        &file.packages[..],
                        count(file, args),
                        others,
                    );
                    call.same_name = match lists.get(&key) {
                        Some(&list) => list,
                        None => {
                            let can_use = |name: &str| match key.3 {
                                Others::Added(_, id) => visible
                                    .entry(id)
                                    .or_insert_with(|| Visible::of(project, file))
                                    .has(name),
                                _ => true,
                            };
                            let same = calls.with_same_name(project, &methods, &key, can_use);
                            let list = same.map(|same| {
                                calls.same_name.push(same);
                                calls.same_name.len() - 1
                            });
                            lists.insert(key, list);
                            list
                        }
                    };
                    call.is_too_common = call.same_name.is_none();
                }
                let is_common = call.is_too_common && call.found.is_empty();
                if call.found.is_cut || is_common {
                    let name = file.tree.kind(file.tree.name_node(call.node)).name();
                    let name = name.map(|name| file.tree.text(name).to_owned());
                    match call.found.is_cut {
                        true => calls.cut.extend(name),
                        false => calls.too_common.extend(name),
                    }
                }
                all.push(call);
            }
            calls.functions[number].calls = all;
        }
        calls
    }

    /// The methods with a name that a call can go to, or `None` if there are too many.
    /// `can_use` says if the caller can use a trait with some last name.
    fn with_same_name(
        &self,
        project: &Project,
        methods: &Methods,
        (name, packages, args, others): &(&str, &[Option<usize>], Count, Others),
        mut can_use: impl FnMut(&str) -> bool,
    ) -> Option<Vec<usize>> {
        let is_open = |homes: &Homes| homes.iter().any(|to| project.reach.is_open(packages, to));
        let has_count = |other: Count| args.is_none() || other.is_none() || other == *args;
        let same = methods.by_name.get(name).into_iter().flatten();
        let same = same.filter(|((homes, count), _)| is_open(homes) && has_count(*count));
        let same = same.flat_map(|(_, same)| same).copied();
        let same = same.filter(|&method| match others {
            Others::Nothing => false,
            Others::Any => true,
            Others::Added(types, _) => self
                .trait_for(project, method, types)
                .is_some_and(&mut can_use),
        });
        let mut same: Vec<usize> = same.take(MAX_TARGETS + 1).collect();
        same.sort_unstable();
        (same.len() <= MAX_TARGETS).then_some(same)
    }

    /// The last name of the trait that a method is from, if one of these types can have it.
    fn trait_for<'p>(
        &self,
        project: &'p Project,
        method: usize,
        types: &[String],
    ) -> Option<&'p str> {
        let place = self.functions[method].place;
        let name = trait_of(project.file(place.file), place.node)?;
        let is_for = |added: &HashSet<String>| types.iter().any(|ty| Self::is_one_of(added, ty));
        // A macro can write an `impl` that nobody sees.
        let is_it = self.added_to.get(&method).is_some_and(is_for) || project.is_in_a_macro(name);
        is_it.then_some(name)
    }

    /// Finds all functions, and the types that have each trait.
    fn read_definitions<'a>(&mut self, project: &'a Project) -> Methods<'a> {
        let calls = self;
        let mut methods = Methods::default();
        let mut added = Vec::new();
        for (id, file) in project.files() {
            for &node in file.names.impls() {
                if let Kind::Impl {
                    target,
                    interface: Some(interface),
                    ..
                } = file.tree.kind(node)
                {
                    let interfaces = file.names.globals(*interface);
                    let targets = file.names.globals(*target);
                    for ty in targets {
                        let traits = calls.traits.entry(ty.clone()).or_default();
                        traits.extend_from_slice(interfaces);
                    }
                    for interface in interfaces {
                        let types = calls.types.entry(interface.clone()).or_default();
                        types.extend_from_slice(targets);
                    }
                }
            }
            for &node in file.names.definitions() {
                let place = Place { file: id, node };
                if let Kind::Function {
                    body: None, name, ..
                } = file.tree.kind(node)
                {
                    calls.declared.insert(file.tree.text(*name).to_owned());
                }
                if let Kind::Global { value: Some(_), .. } = file.tree.kind(node) {
                    calls.add_function(place, true);
                }
                if let Kind::Function {
                    body: Some(_),
                    params,
                    name,
                    ..
                } = file.tree.kind(node)
                {
                    let number = calls.add_function(place, false);
                    let parent = file.tree.node(node).parent;
                    if let Some(Kind::Impl {
                        target,
                        interface: Some(interface),
                        ..
                    }) = parent.map(|parent| file.tree.kind(parent))
                    {
                        let has_name = !file.names.globals(*target).is_empty();
                        let name = file.tree.text(*name);
                        for interface in file.names.globals(*interface) {
                            let key = (last_of(interface), name.to_owned());
                            let same = calls.implemented.entry(key).or_default();
                            same.push(number);
                            if !has_name {
                                let key = format!("{interface}::{name}");
                                calls.of_unnamed.entry(key).or_default().push(number);
                            }
                        }
                    }
                    let name = file.tree.text(*name);
                    let same = calls.by_name.entry(name.to_owned()).or_default();
                    same.push(place);
                    if file.tree.is_method(node) {
                        if let Some(Kind::Impl { target, .. }) = parent.map(|id| file.tree.kind(id))
                            && let builder = file.tree.text(file.tree.node(*target).span)
                            && builder.contains("Builder")
                        {
                            calls.builders.insert(number, last_of(builder));
                        }
                        let same = methods.by_name.entry(name).or_default();
                        let key = (homes(project, file, node), count(file, &params[1..]));
                        same.entry(key).or_default().push(number);
                        if let Some((by, names)) = added_by(project, file, node) {
                            added.push((name, number, file.tree.kind(by), names));
                        }
                        if !is_of_another_trait(project, file, node) {
                            calls.own_names.insert(name.to_owned());
                            calls.own.insert(number);
                        }
                    }
                }
            }
        }
        calls.read_added(added);
        methods
    }

    fn add_function(&mut self, place: Place, is_constant: bool) -> usize {
        let number = self.functions.len();
        self.numbers.insert(place, number);
        self.functions.push(Function {
            place,
            calls: Vec::new(),
            is_constant,
        });
        number
    }

    /// Remembers which types get which methods, see [`Calls::added`].
    fn read_added(&mut self, added: Vec<(&str, usize, &Kind, &[String])>) {
        for (method, number, by, names) in added {
            let types = names.iter();
            let types: Vec<&String> = match by {
                Kind::Interface { .. } => {
                    let types = types.filter_map(|name| self.types.get(name));
                    types.flatten().collect()
                }
                _ => types.collect(),
            };
            // A type without a name is something like `[u8]`, and `<T>` can be all types.
            let last = types.iter().map(|ty| match ty.starts_with('<') {
                true => ANY.to_owned(),
                false => last_of(ty),
            });
            let mut last: HashSet<String> = last.collect();
            if last.is_empty() {
                last.insert(ANY.to_owned());
            }
            let all = self.added.entry(method.to_owned()).or_default();
            all.extend(last.iter().cloned());
            self.added_to.insert(number, last);
        }
    }

    /// The calls in a function, and which other methods with its name each one can go to.
    fn calls_of(
        &self,
        project: &Project,
        methods: &Methods,
        function: Place,
    ) -> Vec<(Call, Others)> {
        let file = project.file(function.file);
        let call = |node| {
            let place = Place { node, ..function };
            let names = project.full_names(place);
            let found = self.targets(project, place, &names);
            let others = match file.tree.kind(node) {
                Kind::MethodCall { method, .. }
                    if found.is_empty()
                        && methods.by_name.contains_key(file.tree.text(*method))
                        && project.known_method(place).is_none() =>
                {
                    others(project, place, &names)
                }
                _ => Others::Nothing,
            };
            let call = Call {
                node,
                found,
                same_name: None,
                is_too_common: false,
            };
            (call, others)
        };
        let nodes = calls_in(file, function.node).into_iter();
        nodes.map(call).collect()
    }

    /// The functions a call can go to. What another program knows never replaces what is
    /// written, because it only sees the code for one computer.
    fn targets(&self, project: &Project, call: Place, names: &[String]) -> Found {
        let mut found = self.by_name(project, call, names);
        if found.sure().is_empty() {
            for &known in project.known_method(call).unwrap_or_default() {
                let known = self.of_known(project, known);
                known.into_iter().for_each(|function| {
                    found.is_unsure |= !found.is_empty();
                    found.add(function);
                });
            }
        }
        found
    }

    /// The functions that a method can be that another program found. For one that a
    /// trait asks for, that is the one of every type with the trait.
    fn of_known(&self, project: &Project, known: Place) -> Vec<Found> {
        let file = project.file(known.file);
        let tree = &file.tree;
        let one = |&number: &usize| Found {
            functions: vec![number],
            ..Found::default()
        };
        let mut all: Vec<Found> = self.numbers.get(&known).iter().map(|n| one(n)).collect();
        let parent = tree.node(known.node).parent;
        let method = tree
            .kind(known.node)
            .name()
            .map_or("", |name| tree.text(name));
        if let Some(Kind::Interface { name, .. }) = parent.map(|id| tree.kind(id)) {
            let key = (tree.text(*name).to_owned(), method.to_owned());
            let same = self.implemented.get(&key);
            all.extend(same.into_iter().flatten().map(one));
        } else {
            // There can be another one for `#[cfg(windows)]`.
            let names = file.names.globals(known.node).iter();
            let twins = names.flat_map(|name| project.defined(name));
            let twins = twins.filter(|&&at| {
                let file = project.file(at.file);
                at != known && (file.is_conditional || is_conditional(&file.tree, at.node))
            });
            all.extend(twins.filter_map(|place| self.numbers.get(place)).map(one));
        }
        all
    }

    /// The functions a call can go to, as far as we can tell from what is written. `names` are
    /// its full names.
    fn by_name(&self, project: &Project, call: Place, names: &[String]) -> Found {
        let found = self.through_type(project, call);
        if !found.is_empty() {
            return found;
        }
        // A type hides what it points to, so the first name that fits is it.
        let kind = project.file(call.file).tree.kind(call.node);
        let mut targets = names.iter().map(|name| self.named(project, name));
        match *kind {
            Kind::MethodCall { receiver, .. } => {
                let found = targets.find(|found| !found.is_empty());
                let found = found.unwrap_or_else(|| self.of_last_part(project, call, receiver));
                // With so many types that are a `W`, any could be the `T` of `T: W`. A guess
                // about what the method does hides nothing.
                let is_open = || {
                    let ty = project.type_of(Place {
                        node: receiver,
                        ..call
                    });
                    ty.is_some_and(|ty| ty.with_target().any(|ty| ty.parameter().is_some()))
                };
                match found.is_cut && is_open() {
                    true => Found::default(),
                    false => found,
                }
            }
            _ => {
                let mut all = Found::default();
                targets.for_each(|found| all.add(found));
                all
            }
        }
    }

    /// The `into_response` of a library for `(StatusCode::OK, page)` runs that of `page`. Other
    /// traits of others do the same for tuples.
    fn of_last_part(&self, project: &Project, call: Place, receiver: NodeId) -> Found {
        let tree = &project.file(call.file).tree;
        let node = receiver;
        let ty = project.type_of(Place { node, ..call });
        let (Kind::MethodCall { method, .. }, Some(ty)) = (tree.kind(call.node), ty) else {
            return Found::default();
        };
        let Some(last) = ty.args.last().filter(|_| ty.name == TUPLE) else {
            return Found::default();
        };
        let found = self.named(project, &format!("{}::{}", last.name, tree.text(*method)));
        let is_of_others = |number: &usize| !self.own.contains(number);
        match found.functions.iter().all(is_of_others) {
            true => found,
            false => Found::default(),
        }
    }

    /// For `<Cache as Show>::show(x)`, the `show` that `Cache` has.
    fn through_type(&self, project: &Project, call: Place) -> Found {
        let file = project.file(call.file);
        let tree = &file.tree;
        let name = tree.name_node(call.node);
        let Kind::Path { segments, types } = tree.kind(name) else {
            return Found::default();
        };
        let (Some(&method), Some(&ty)) = (segments.last(), types.last()) else {
            return Found::default();
        };
        if segments.len() < 2 || !tree.text(tree.node(name).span).starts_with('<') {
            return Found::default();
        }
        let method = tree.text(method);
        // Without an `as Show`, this is the type once more.
        let traits = file.names.globals(name).iter();
        let traits = traits.filter_map(|name| Some(name.rsplit_once("::")?.0));
        let traits: Vec<&str> = traits.collect();
        let owners = file.names.globals(ty).iter();
        let mut found = owners.map(|owner| {
            let full = format!("{owner}::{method}");
            let of_traits = traits.iter().filter(|&&name| name != owner);
            let mut of_traits =
                of_traits.map(|name| self.with_name(project, &full, Whose::Trait(name)));
            let of_trait = of_traits.find(|found| !found.is_empty());
            of_trait.unwrap_or_else(|| self.named(project, &full))
        });
        found.find(|found| !found.is_empty()).unwrap_or_default()
    }

    /// Where the functions are that a call goes to for sure. Only the project's
    /// own, and no constants.
    pub fn definitions(&self, project: &Project, call: Place) -> Vec<Place> {
        let found = self.targets(project, call, &project.full_names(call));
        let functions = found.sure().iter().map(|&number| &self.functions[number]);
        let functions = functions.filter(|function| !function.is_constant);
        functions.map(|function| function.place).collect()
    }

    /// Whether one of the project's own types always has a method, itself or from a trait.
    /// If a whole file is not always there, nobody else can tell either, so that counts.
    pub fn has_method(&self, project: &Project, ty: &str, method: &str) -> bool {
        let found = self.named(project, &format!("{ty}::{method}"));
        found.functions.iter().any(|&number| {
            let place = self.functions[number].place;
            let file = project.file(place.file);
            !file.is_test(place.node) && !is_conditional(&file.tree, place.node)
        })
    }

    /// The functions a name can be. A method that a type does not have itself
    /// can be in one of its traits.
    fn named(&self, project: &Project, name: &str) -> Found {
        let Some((owner, method)) = name.rsplit_once("::") else {
            return self.with_name(project, name, Whose::Itself);
        };
        if !project.defined(name).is_empty() {
            return self.of_all_types(project, owner, method);
        }
        let mut all = Found::default();
        for name in self.traits.get(owner).into_iter().flatten() {
            let found = self.with_name(project, &format!("{name}::{method}"), Whose::Itself);
            // One trait can have two names, see `Project::only_name`.
            let is_same = all.functions == found.functions;
            all.is_unsure |= !all.is_empty() && !found.is_empty() && !is_same;
            all.add(found);
        }
        // What is a `dyn Store` also has the methods of a trait that `Store` needs.
        if project.is_trait(owner) {
            for name in project.with_supertraits(vec![owner.to_owned()]) {
                if !project.defined(&format!("{name}::{method}")).is_empty() {
                    all.add(self.of_all_types(project, &name, method));
                }
            }
        }
        all
    }

    /// The functions that one name can be. The method of a trait can be that of any type with
    /// the trait.
    fn of_all_types(&self, project: &Project, owner: &str, method: &str) -> Found {
        let name = format!("{owner}::{method}");
        let mut all = self.with_name(project, &name, Whose::Itself);
        for ty in self.types.get(owner).into_iter().flatten() {
            let of_type = format!("{ty}::{method}");
            all.add(self.with_name(project, &of_type, Whose::Trait(owner)));
            all.is_unsure = true;
            if all.is_cut {
                break;
            }
        }
        if let Some(functions) = self.of_unnamed.get(&name) {
            all.add(Found {
                functions: functions.clone(),
                is_unsure: true,
                is_cut: false,
            });
        }
        all
    }

    /// The functions with exactly this name. A type can have several methods
    /// with one name, such as `from` for `From<A>` and `From<B>`. Then we cannot
    /// tell which one it is. With `#[cfg]` there can also be a few versions.
    fn with_name(&self, project: &Project, name: &str, whose: Whose) -> Found {
        let places = pick(project, project.defined(name), whose);
        let owner = |place: &Place| {
            let tree = &project.file(place.file).tree;
            let parent = tree.node(place.node).parent?;
            let text = |id: NodeId| tree.signature(tree.node(id).span);
            match tree.kind(parent) {
                Kind::Impl {
                    target, interface, ..
                } => Some((text(*target), interface.map(text))),
                _ => None,
            }
        };
        let is_cut = places.len() > MAX_TARGETS;
        let places = &places[..places.len().min(MAX_TARGETS)];
        let mut owners = places.iter().map(owner);
        let first = owners.next();
        let numbers = places.iter().filter_map(|place| self.numbers.get(place));
        Found {
            functions: numbers.copied().collect(),
            is_unsure: is_cut || owners.any(|other| Some(other) != first),
            is_cut,
        }
    }

    /// Circles of functions that call each other. Each group of functions that
    /// can reach one another gives one circle, as the calls that make it.
    ///
    /// It starts in the function with the lowest `rank`. A group without any
    /// rank is left out.
    pub fn loops<R: Ord>(&self, rank: impl Fn(Place) -> Option<R>) -> Vec<Vec<Place>> {
        // `static ALL: &[Rule] = &[check]` does not run `check`.
        let is_run = |&to: &usize| !self.functions[to].is_constant;
        let mut groups = self.groups(|_, call| match call.found.sure() {
            sure if sure.iter().all(is_run) => Cow::Borrowed(sure),
            sure => Cow::Owned(sure.iter().copied().filter(is_run).collect()),
        });
        groups.iter_mut().for_each(|group| group.sort_unstable());
        groups.sort();
        let circle = |group: &Vec<usize>| {
            let is_member = |other: usize| group.binary_search(&other).is_ok();
            let ranked = |&member: &usize| Some((rank(self.functions[member].place)?, member));
            let (_, start) = group.iter().filter_map(ranked).min()?;
            self.circle(start, is_member)
        };
        groups.iter().filter_map(circle).collect()
    }

    /// Every function with a body, in groups that can reach each other. A group
    /// comes after all others it can call. `can_guess` is for
    /// [`Calls::targets_of`].
    pub fn in_order(&self, can_guess: impl Fn(Place) -> Guess) -> Vec<Vec<Place>> {
        let place = |number: usize| self.functions[number].place;
        let groups = self.groups(|function, call| {
            let node = call.node;
            self.functions_of(call, || can_guess(Place { node, ..function }))
        });
        let groups = groups.into_iter();
        groups
            .map(|group| group.into_iter().map(place).collect())
            .collect()
    }

    /// The functions a call can go to. If the type of a method is unknown and we
    /// may guess, those are the methods with its name that the caller can use.
    fn functions_of<'c>(
        &'c self,
        call: &'c Call,
        can_guess: impl Fn() -> Guess,
    ) -> Cow<'c, [usize]> {
        let same = call.same_name.filter(|_| call.found.is_empty());
        let Some(same) = same.map(|same| &self.same_name[same]) else {
            return Cow::Borrowed(&call.found.functions);
        };
        match can_guess() {
            Guess::Any => Cow::Borrowed(same),
            Guess::Nothing => Cow::Borrowed(&[]),
            guess => {
                let same = same.iter().copied();
                Cow::Owned(same.filter(|&one| self.can_mean(&guess, one)).collect())
            }
        }
    }

    fn can_mean(&self, guess: &Guess, method: usize) -> bool {
        let types = || self.added_to.get(&method);
        match guess {
            Guess::Nothing => false,
            Guess::Any => true,
            Guess::Added(None) => types().is_some(),
            Guess::Own => self.own.contains(&method),
            Guess::Builder(ty) => {
                let builder = self.builders.get(&method);
                builder.is_some_and(|builder| builder.starts_with(ty.as_str()))
            }
            Guess::Added(Some(ty)) => types().is_some_and(|types| Self::is_one_of(types, ty)),
        }
    }

    /// Whether one method is among those that a call can go to.
    pub fn is_among(&self, guess: &Guess, method: Place) -> bool {
        let number = self.numbers.get(&method);
        number.is_some_and(|&number| self.can_mean(guess, number))
    }

    /// The calls in a function, each with the functions it can go to. A function
    /// that is passed on counts as called, and so does a constant that is used.
    ///
    /// `can_guess` says which methods with its name to give for one of an unknown type.
    /// That is none for a name like `clone`, which most types have. If there are too many,
    /// it gives none of them, and the call is cut.
    pub fn targets_of(
        &self,
        function: Place,
        can_guess: impl Fn(Place) -> Guess,
    ) -> impl Iterator<Item = Targets> {
        let number = self.numbers.get(&function);
        let calls = number.into_iter().flat_map(|&n| &self.functions[n].calls);
        calls.map(move |call| {
            let node = call.node;
            self.all_targets(call, || can_guess(Place { node, ..function }))
        })
    }

    fn all_targets(&self, call: &Call, can_guess: impl Fn() -> Guess) -> Targets {
        let functions = self.functions_of(call, &can_guess);
        let functions = functions.iter();
        let is_left_out = || call.is_too_common && call.found.is_empty();
        Targets {
            node: call.node,
            functions: functions.map(|&to| self.functions[to].place).collect(),
            is_cut: call.found.is_cut || is_left_out() && can_guess() != Guess::Nothing,
            certainty: call.found.certainty(),
        }
    }

    /// Whether some calls with this name can go to so many functions that
    /// [`Calls::callers`] does not have them, for somebody who wants calls that are this sure.
    pub fn is_too_common(&self, name: &str, least: Certainty) -> bool {
        least <= Certainty::SameName && self.too_common.contains(name)
            || least <= Certainty::OneOfFew && self.cut.contains(name)
    }

    /// Every call that can go to a function, with all that [`Calls::targets_of`] can guess.
    /// Those of one caller are in the order of the code.
    pub fn callers(&self, function: Place) -> &[Caller] {
        let callers = self.callers.get_or_init(|| {
            let mut callers = vec![Vec::new(); self.functions.len()];
            for from in &self.functions {
                for call in &from.calls {
                    let caller = Caller {
                        call: Place {
                            node: call.node,
                            ..from.place
                        },
                        certainty: call.found.certainty(),
                    };
                    for &to in &*self.functions_of(call, || Guess::Any) {
                        callers[to].push(caller);
                    }
                }
            }
            callers
        });
        let number = self.numbers.get(&function);
        number.map_or(&[], |&number| &callers[number])
    }

    fn macros(&self, project: &Project) -> &Macros {
        self.macros.get_or_init(|| Macros::of(self, project))
    }

    /// Every function that one call can go to, the other way around from [`Calls::callers`].
    /// Outside of functions, as in a `static`, that is only what is clear from the types.
    pub fn targets_of_call(&self, project: &Project, call: Place) -> Targets {
        let tree = &project.file(call.file).tree;
        let is_function = |id: &NodeId| matches!(tree.kind(*id), Kind::Function { .. });
        let node = tree.around(call.node).find(is_function);
        let function = node.map(|node| Place { node, ..call });
        let known = function.and_then(|function| {
            let calls = &self.functions[*self.numbers.get(&function)?].calls;
            let span = tree.node(call.node).span;
            let first = calls.partition_point(|other| tree.node(other.node).span < span);
            let mut same = calls[first..]
                .iter()
                .take_while(|other| tree.node(other.node).span == span);
            same.find(|other| other.node == call.node)
        });
        match known {
            Some(known) => self.all_targets(known, || Guess::Any),
            None => {
                let found = self.targets(project, call, &project.full_names(call));
                self.all_targets(
                    &Call {
                        node: call.node,
                        found,
                        same_name: None,
                        is_too_common: false,
                    },
                    || Guess::Nothing,
                )
            }
        }
    }

    /// Every call that can go to one of these functions, and whether it is sure that it
    /// goes nowhere else.
    /// `can_guess` is for [`Calls::targets_of`].
    pub fn callers_of(
        &self,
        functions: &HashSet<Place>,
        can_guess: impl Fn(Place) -> Guess,
    ) -> Vec<(Place, bool)> {
        let is_wanted = |to: &usize| functions.contains(&self.functions[*to].place);
        let mut found = Vec::new();
        for from in &self.functions {
            for call in &from.calls {
                let place = Place {
                    node: call.node,
                    ..from.place
                };
                let sure = call.found.sure();
                let is_sure = !sure.is_empty() && sure.iter().all(is_wanted);
                let all = || self.functions_of(call, || can_guess(place));
                if is_sure || all().iter().any(is_wanted) {
                    found.push((place, is_sure));
                }
            }
        }
        found
    }

    /// The functions that others call by themselves, and that nobody passes on as in
    /// `router.get(f)`. Has the calls for each. One of a function to itself does not
    /// count. `is_wanted` says which callers do. If a call can go to several, each of
    /// them is in here.
    pub fn called_directly(
        &self,
        project: &Project,
        is_wanted: impl Fn(Place) -> bool,
    ) -> HashMap<Place, Vec<Place>> {
        let callers = self.functions.iter().filter(|from| is_wanted(from.place));
        let mut called: HashMap<Place, Vec<Place>> = HashMap::new();
        let mut passed_on = HashSet::new();
        for from in callers {
            let tree = &project.file(from.place.file).tree;
            for call in &from.calls {
                let node = call.node;
                let places = call.found.functions.iter();
                let places = places.map(|&to| self.functions[to].place);
                for to in places.filter(|&to| to != from.place) {
                    if let Kind::Path { .. } = tree.kind(node) {
                        passed_on.insert(to);
                        continue;
                    }
                    let calls = called.entry(to).or_default();
                    calls.push(Place { node, ..from.place });
                }
            }
        }
        called.retain(|place, _| !passed_on.contains(place));
        called
    }

    /// The shortest circle of calls through `start`. `follow` says which
    /// functions may be on the way.
    fn circle(&self, start: usize, follow: impl Fn(usize) -> bool) -> Option<Vec<Place>> {
        // For each function, who called it first and from where.
        let mut callers: HashMap<usize, (usize, Place)> = HashMap::new();
        let mut todo = VecDeque::from([start]);
        while let Some(function) = todo.pop_front() {
            for (place, targets) in self.functions[function].places() {
                if targets.contains(&start) {
                    let back = std::iter::successors(callers.get(&function), |(caller, _)| {
                        callers.get(caller)
                    });
                    let mut route: Vec<Place> = back.map(|&(_, place)| place).collect();
                    route.reverse();
                    route.push(place);
                    return Some(route);
                }
                for &target in targets {
                    if follow(target) && !callers.contains_key(&target) {
                        callers.insert(target, (function, place));
                        todo.push_back(target);
                    }
                }
            }
        }
        None
    }

    /// Puts functions that can reach each other in one group. See [`groups`].
    fn groups<'c>(
        &'c self,
        follow: impl Fn(Place, &'c Call) -> Cow<'c, [usize]>,
    ) -> Vec<Vec<usize>> {
        let functions = self.functions.iter();
        let targets = functions.map(|f| {
            let mut targets = Vec::new();
            for call in &f.calls {
                targets.extend_from_slice(&follow(f.place, call));
            }
            targets
        });
        groups(&targets.collect::<Vec<_>>())
    }
}

/// Where a method call can go if the project has no method with one of its full names.
fn others(project: &Project, call: Place, names: &[String]) -> Others {
    let split: Vec<(&str, &str)> = names.iter().filter_map(|n| n.rsplit_once("::")).collect();
    let Some(&(last, method)) = split.last() else {
        return Others::Any;
    };
    let of_library =
        |ty: &str| !project.is_own(ty) && !is_of_nobody(ty) && std_methods::has(ty, method);
    let is_list = leads_to_a_list(project, last);
    if split.iter().any(|&(ty, _)| of_library(ty)) || is_list && std_methods::has("Vec", method) {
        return Others::Nothing;
    }
    if is_of_nobody(last) || has_unknown_methods(project, last) && !is_list {
        return Others::Any;
    }
    if let Kind::MethodCall { receiver, .. } = project.file(call.file).tree.kind(call.node) {
        let node = *receiver;
        let ty = project.type_of(Place { node, ..call });
        // The `T` in `Arc<T>` can be anything.
        if ty.is_some_and(|ty| ty.with_target().any(|ty| ty.parameter().is_some())) {
            return Others::Any;
        }
    }
    let types = split.iter().map(|&(ty, _)| ty.to_owned());
    Others::Added(types.collect(), call.file)
}

/// The functions among those with the same full name that a call means.
fn pick<'p>(project: &Project, places: &'p [Place], whose: Whose) -> Cow<'p, [Place]> {
    /// More than that is not looked at again for each call.
    const MAX: usize = 200;

    if places.len() < 2 && matches!(whose, Whose::Itself) || places.len() > MAX {
        return Cow::Borrowed(places);
    }
    // The trait of the `impl` that it is in, or `None` for a function that is in no `impl`.
    let interface = |at: &Place| {
        let tree = &project.file(at.file).tree;
        match tree.kind(tree.node(at.node).parent?) {
            Kind::Impl { interface, .. } => Some(*interface),
            _ => None,
        }
    };
    let picked: Vec<Place> = match whose {
        Whose::Trait(wanted) => {
            let is_of_trait = |at: &&Place| {
                let interface = interface(at).flatten();
                interface.is_some_and(|id| {
                    let names = project.file(at.file).names.globals(id);
                    names.iter().any(|name| name == wanted)
                })
            };
            places.iter().filter(is_of_trait).copied().collect()
        }
        Whose::Itself => {
            let is_own = |at: &&Place| interface(at) == Some(None);
            let own: Vec<Place> = places.iter().filter(is_own).copied().collect();
            // Without this version, the call goes to the one of the trait.
            let is_there = |at: &Place| {
                let file = project.file(at.file);
                !file.is_conditional && !is_conditional(&file.tree, at.node)
            };
            let takes_value = |at: &Place| takes_self_by_value(project, *at);
            // For `x.go()`, a `go(self)` comes before a `go(&self)`.
            let is_first = own.iter().all(takes_value) || !places.iter().any(takes_value);
            match own.iter().any(is_there) && is_first {
                true => own,
                false => return Cow::Borrowed(places),
            }
        }
    };
    Cow::Owned(picked)
}

/// Whether a method has a plain `self`, without a `&`.
fn takes_self_by_value(project: &Project, method: Place) -> bool {
    let tree = &project.file(method.file).tree;
    let Kind::Function { params, .. } = tree.kind(method.node) else {
        return false;
    };
    let first = params
        .first()
        .map(|&param| tree.text(tree.node(param).span));
    matches!(first, Some("self" | "mut self"))
}

/// Whether one of the project's own types can have methods that we do not see. Then a macro
/// makes the type or something for it, or nobody can tell where its `Deref` leads. What is in
/// a `dyn Store` can have those of a trait from a library.
fn has_unknown_methods(project: &Project, ty: &str) -> bool {
    let is_type = |at: &Place| {
        let kind = project.file(at.file).tree.kind(at.node);
        matches!(kind, Kind::TypeDef { .. })
    };
    project.is_own(ty)
        && (!project.defined(ty).iter().any(is_type)
            || project.derefs.has(ty)
            || project.is_in_a_macro(ty))
}

/// Whether the `Deref` of a type gives something like `[u8]`.
fn leads_to_a_list(project: &Project, ty: &str) -> bool {
    let target = project.derefs.of(ty);
    target.is_some_and(|target| {
        let kind = project.file(target.ty.file).tree.kind(target.ty.node);
        matches!(
            kind,
            Kind::Other {
                name: "array_type",
                ..
            }
        )
    })
}

/// The calls in a function, without those in functions and constants defined inside it.
fn calls_in(file: &File, function: NodeId) -> Vec<NodeId> {
    let tree = &file.tree;
    let mut found = Vec::new();
    let mut todo = vec![function];
    while let Some(id) = todo.pop() {
        // The name in a call, a macro or a pattern is not a function that is
        // passed on.
        let name = match tree.kind(id) {
            Kind::Function { .. } | Kind::Global { .. } if id != function => continue,
            Kind::Call { callee, .. } => {
                found.push(id);
                Some(*callee)
            }
            Kind::MethodCall { .. } => {
                found.push(id);
                None
            }
            Kind::Path { .. } if is_function_name(file, id) || is_constant(file, id) => {
                found.push(id);
                None
            }
            Kind::Macro { path, .. } | Kind::Attribute { path, .. } => Some(*path),
            Kind::Pattern { path, .. } => *path,
            _ => None,
        };
        let is_path = |id: NodeId| matches!(tree.kind(id), Kind::Path { .. });
        tree.each_child(id, &mut |child| {
            if name != Some(child) || !is_path(child) {
                todo.push(child);
            }
        });
    }
    found.sort_by_key(|&id| tree.node(id).span);
    found
}

/// Whether a name looks like a constant or a `static`, such as `MAX_SIZE`.
fn is_constant(file: &File, id: NodeId) -> bool {
    let name = file.tree.kind(id).name().map(|name| file.tree.text(name));
    let is_large = |name: &str| !name.contains(char::is_lowercase);
    name.is_some_and(is_large) && !file.names.globals(id).is_empty()
}

/// Whether a name looks like a function. Types and constants start with a
/// capital.
fn is_function_name(file: &File, id: NodeId) -> bool {
    let name = file.tree.kind(id).name().map(|name| file.tree.text(name));
    let is_small =
        name.is_some_and(|name| name.starts_with(|c: char| c.is_lowercase() || c == '_'));
    is_small && !file.names.globals(id).is_empty()
}
