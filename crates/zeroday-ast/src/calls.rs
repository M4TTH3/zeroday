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
mod declared;
mod given;
mod having;
mod implicit;
mod inputs;
mod leads;
mod macros;
mod operators;
mod same_name;

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::OnceLock;

use rayon::prelude::*;

use crate::circles::groups;
use crate::project::{File, Place, Project};
use crate::ty::{LIST, TUPLE};
use crate::types::Fit;
use crate::{Kind, NodeId, Tree, std_methods};

use given::Through;
use having::{Asked, Having};
use macros::Macros;
pub(crate) use macros::has_one_rule;
use same_name::{Homes, Methods, Others, Question, SameName, count};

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

/// How many functions with one name each call looks at. Somebody can write thousands, and call each
/// of them.
pub(crate) const MAX_COMPARED: usize = 200;

/// In place of the name of a type.
const ANY: &str = "";

/// The project's own functions that a call can go to.
#[derive(Clone, Debug, Default)]
struct Found {
    functions: Vec<usize>,
    /// Whether we could not tell which one it is.
    is_unsure: bool,
    /// Whether it most likely goes to none of them, as a `String::from(x)` does if nobody wrote
    /// down what `x` is. Then it is unsure too.
    is_guess: bool,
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

    /// Adds others that it can go to. A guess says nothing next to one that is none.
    fn add(&mut self, other: Found) {
        if other.is_empty() || other.is_guess && !self.is_guess && !self.is_empty() {
            self.is_cut |= other.is_cut;
            return;
        }
        if self.is_guess && !other.is_guess {
            *self = Found::default();
        }
        self.is_guess = other.is_guess;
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
        match () {
            _ if self.is_empty() || self.is_guess => Certainty::SameName,
            _ if self.is_unsure => Certainty::OneOfFew,
            _ => Certainty::Sure,
        }
    }

    /// Says that it is no surer than this.
    fn limit(&mut self, certainty: Certainty) {
        self.is_unsure |= certainty < Certainty::Sure;
        self.is_guess |= certainty == Certainty::SameName;
    }
}

/// How sure it is that a call goes to a function of the project.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Certainty {
    /// Nobody wrote down what `x` is in `x.save()`, and the function is a `save` that can be
    /// used there. So many of these are wrong. It is the same for `String::from(x)` and the
    /// `from` of an own `impl From<Id> for String`.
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
    /// What it calls without a name for it, see [`Calls::of_implicit`]. Each has the number of
    /// `calls` that come before it.
    implicit: Vec<(usize, Call)>,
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

    /// All calls, with and without a name, in the order of the code.
    fn all_calls(&self) -> Vec<&Call> {
        let mut implicit = self.implicit.iter().peekable();
        let mut all = Vec::with_capacity(self.calls.len() + self.implicit.len());
        for (number, call) in self.calls.iter().enumerate() {
            while let Some((_, call)) = implicit.next_if(|(before, _)| *before <= number) {
                all.push(call);
            }
            all.push(call);
        }
        all.extend(implicit.map(|(_, call)| call));
        all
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

/// The full names of the `Shape` in `Box<dyn Shape>`, if it is one of the project. A method that
/// this type gets is none of a `Box<App>`.
fn own_type_inside<'a>(project: &Project, file: &'a File, ty: NodeId) -> Option<&'a [String]> {
    let Kind::NamedType { types, .. } = file.tree.kind(ty) else {
        return None;
    };
    let name = file.tree.kind(ty).name().map(|name| file.tree.text(name));
    let ([inside], Some("Arc" | "Box" | "Rc")) = (&types[..], name) else {
        return None;
    };
    // As in `dyn Shape + Send + Sync`.
    let mut inside = inside;
    while let Kind::Other {
        name: "bounded_type",
        children,
    } = file.tree.kind(*inside)
    {
        inside = children.first()?;
    }
    let inside = match file.tree.kind(*inside) {
        Kind::Other {
            name: "dyn",
            children,
        } => children.first()?,
        _ => inside,
    };
    let names = file.names.globals(*inside);
    (!names.is_empty() && names.iter().all(|name| project.is_own(name))).then_some(names)
}

/// Whether the project makes this type itself. A `type Db = Pool<Postgres>` is a type of others.
fn is_own_type(project: &Project, name: &str) -> bool {
    let places = project.defined(name);
    let is_type = |at: &Place| {
        let kind = project.file(at.file).tree.kind(at.node);
        matches!(kind, Kind::TypeDef { .. })
    };
    !places.is_empty() && places.iter().all(is_type)
}

/// The full names of all types that a `$ty` in a macro of the project can be, or [`ANY`].
fn given_to_macro(project: &Project, ty: Place) -> Vec<String> {
    let tree = &project.file(ty.file).tree;
    let name = tree.text(tree.node(ty.node).span);
    let (_, is_all) = project.made().values(project, ty, name);
    let names = project.full_names(ty);
    // A `type Db = Pool<Postgres>` of the project is a type of others.
    let is_type = |name: &String| {
        !name.contains('$') && (!project.is_own(name) || is_own_type(project, name))
    };
    match is_all && !names.is_empty() && names.iter().all(is_type) {
        true => names,
        false => vec![ANY.to_owned()],
    }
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

/// The types whose methods another one has too, all by their last names. A `String` has those of a
/// `str`.
pub fn also_has_those_of(ty: &str) -> &'static [&'static str] {
    match ty {
        "CString" => &["CStr"],
        "OsString" => &["OsStr"],
        "PathBuf" => &["Path"],
        "String" => &["str"],
        "Utf8PathBuf" => &["Utf8Path"],
        // Those of sqlx, which have a connection in them.
        "PoolConnection" | "Transaction" => &[
            "AnyConnection",
            "MySqlConnection",
            "PgConnection",
            "SqliteConnection",
        ],
        _ => &[],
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
    /// The last names of all traits in there.
    interfaces: HashSet<String>,
    /// The methods for operators that the project has, such as `add` for an `impl Add`.
    operators: HashSet<String>,
    /// The methods with the same name that a package can use, for all names that
    /// are not too common there.
    same_name: Vec<Vec<usize>>,
    /// The names of the methods that the project adds to types of others, with the last
    /// names of these types. That is `ANY` if it can be all types.
    added: HashMap<String, HashSet<String>>,
    /// The same with the full names of these types, and without those of the project that a macro
    /// gets. See [`Calls::adds_to`].
    added_by_trait: HashMap<String, HashSet<String>>,
    /// The same for each of these methods, by its number.
    added_to: HashMap<usize, HashSet<String>>,
    /// Those of them that a trait has itself, if only types of the project have this trait.
    only_for_own: HashSet<usize>,
    /// For each method in an `impl UserBuilder`, the name of the builder.
    builders: HashMap<usize, String>,
    /// The methods that are not from a trait of others, by number.
    own: HashSet<usize>,
    own_names: HashSet<String>,
    /// All functions and methods by their name.
    by_name: HashMap<String, Vec<Place>>,
    /// The names of those that a trait has without code.
    declared: HashMap<String, Vec<Place>>,
    /// The names of all functions in traits, also with a body. One that a macro names is a `$`.
    in_traits: HashSet<String>,
    /// Who can lead to the `from` of an `id.into()`.
    through: Through,
    /// For each function, every call that can go to it.
    callers: OnceLock<Vec<Vec<Caller>>>,
    macros: OnceLock<Macros>,
    /// Which types a type parameter can be.
    having: Having,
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

    /// Whether a trait of the project adds a method with this name to a type of others that is
    /// `wanted`, by its full name. Also if we cannot tell for which types the trait is.
    pub fn adds_to(&self, method: &str, wanted: impl Fn(&str) -> bool) -> bool {
        let types = self.added_by_trait.get(method).into_iter().flatten();
        types.into_iter().any(|ty| ty == ANY || wanted(ty))
    }

    /// Whether a type of others, by its full name, is one of these last names.
    fn is_one_of(types: &HashSet<String>, ty: &str) -> bool {
        let last = real_name(ty.rsplit("::").next().unwrap_or(ty));
        let is_it = |&name: &&str| types.contains(name);
        matches!(last, "Arc" | "Box" | "Cow" | "Rc")
            || is_it(&ANY)
            || is_it(&last)
            || also_has_those_of(last).iter().any(is_it)
    }

    /// Whether a trait of the project has a method with this name, but no code for it.
    pub fn is_declared(&self, method: &str) -> bool {
        self.declared.contains_key(method)
    }

    /// Every function and method of the project that has code and this last name.
    pub fn with_last_name(&self, name: &str) -> &[Place] {
        self.by_name.get(name).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn of(project: &Project) -> Self {
        let mut calls = Calls::default();
        let methods = calls.read_definitions(project);
        calls.having = Having::of(project);
        for (name, functions) in project.made().given_names() {
            let is_own = |place| {
                let number = calls.numbers.get(place);
                number.is_some_and(|number| calls.own.contains(number))
            };
            if functions.iter().any(is_own) {
                calls.own_names.insert(name.to_owned());
            }
            let same = calls.by_name.entry(name.to_owned()).or_default();
            same.extend(functions);
        }
        let functions = calls.functions.par_iter();
        let found: Vec<_> = functions
            .map(|function| calls.calls_of(project, &methods, function.place))
            .collect();
        let mut same_name = SameName::new(project, &methods);
        for (number, found) in found.into_iter().enumerate() {
            let at = calls.functions[number].place.file;
            let file = project.file(at);
            let mut all = Vec::new();
            for (mut call, others) in found {
                if let Kind::MethodCall { method, args, .. } = file.tree.kind(call.node)
                    && others != Others::Nothing
                {
                    let question = Question {
                        name: file.tree.text(*method),
                        packages: &file.packages,
                        args: count(file, args),
                        others,
                    };
                    call.same_name = same_name.list(&mut calls, question, at);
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
        let functions = calls.functions.par_iter();
        let implicit: Vec<_> = functions
            .map(|function| calls.implicit_in(project, function))
            .collect();
        for (function, implicit) in calls.functions.iter_mut().zip(implicit) {
            function.implicit = implicit;
        }
        calls.look_at_callers(project);
        calls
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
                if let Kind::Function { name, .. } = file.tree.kind(node)
                    && project.is_in_a_trait(place)
                {
                    let name = file.tree.text(*name);
                    let name = if name.starts_with('$') { "$" } else { name };
                    calls.in_traits.insert(name.to_owned());
                }
                if let Kind::Function {
                    body: None, name, ..
                } = file.tree.kind(node)
                {
                    let same = calls.declared.entry(file.tree.text(*name).to_owned());
                    same.or_default().push(place);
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
                            calls.note_operator(&key.0, name);
                            calls.interfaces.insert(key.0.clone());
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
                            added.push((name, number, Place { node: by, ..place }, names));
                        }
                        if !is_of_another_trait(project, file, node) {
                            calls.own_names.insert(name.to_owned());
                            calls.own.insert(number);
                        }
                    }
                }
            }
        }
        calls.read_added(project, added);
        methods
    }

    fn add_function(&mut self, place: Place, is_constant: bool) -> usize {
        let number = self.functions.len();
        self.numbers.insert(place, number);
        self.functions.push(Function {
            place,
            calls: Vec::new(),
            implicit: Vec::new(),
            is_constant,
        });
        number
    }

    /// Remembers which types get which methods, see [`Calls::added`].
    fn read_added(&mut self, project: &Project, added: Vec<(&str, usize, Place, &[String])>) {
        for (method, number, at, names) in added {
            let types = names.iter();
            let by = project.file(at.file).tree.kind(at.node);
            let types: Vec<&String> = match by {
                Kind::Interface { .. } => {
                    let types = types.filter_map(|name| self.types.get(name));
                    types.flatten().collect()
                }
                _ => types.collect(),
            };
            if !types.is_empty() && types.iter().all(|ty| is_own_type(project, ty)) {
                self.only_for_own.insert(number);
            }
            // A type without a name is something like `[u8]`, and `<T>` can be all types.
            let last = types.iter().map(|ty| match ty.starts_with('<') {
                true => ANY.to_owned(),
                false => last_of(ty),
            });
            let mut last: HashSet<String> = last.collect();
            if last.is_empty() {
                last.insert(ANY.to_owned());
            }
            let given = match by {
                // Only the types of the project can have methods without a trait.
                Kind::Impl {
                    interface: None, ..
                } if names.is_empty() => Vec::new(),
                Kind::Impl { target, .. } if names.is_empty() => given_to_macro(
                    project,
                    Place {
                        node: *target,
                        ..at
                    },
                ),
                _ if last.contains(ANY) => vec![ANY.to_owned()],
                Kind::Impl { target, .. }
                    if let Some(inside) =
                        own_type_inside(project, project.file(at.file), *target) =>
                {
                    inside.to_vec()
                }
                _ => types.into_iter().cloned().collect(),
            };
            let by_trait = self.added_by_trait.entry(method.to_owned());
            by_trait.or_default().extend(given);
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
        let mut all: Vec<(Call, Others)> = nodes.map(call).collect();
        let operators = self.operators_in(project, function).into_iter();
        all.extend(operators.map(|call| (call, Others::Nothing)));
        all.sort_by_key(|(call, _)| file.tree.node(call.node).span);
        all
    }

    /// The functions a call can go to in the builds that have the call.
    fn targets(&self, project: &Project, call: Place, names: &[String]) -> Found {
        let mut found = self.in_any_build(project, call, names);
        self.keep_together(project, call, &mut found);
        found
    }

    /// Leaves out what is never there together with the call, such as a `make` for Windows in
    /// code for Linux.
    fn keep_together(&self, project: &Project, call: Place, found: &mut Found) {
        let is_there = |&number: &usize| {
            let function = self.functions[number].place;
            project.can_mean(call, function)
        };
        found.functions.retain(is_there);
    }

    /// The same without a look at the builds. What another program knows never replaces what is
    /// written, because it only sees the code for one computer.
    fn in_any_build(&self, project: &Project, call: Place, names: &[String]) -> Found {
        if let Some(found) = self.of_operator(project, call) {
            return found;
        }
        let mut found = self.by_name(project, call, names);
        if found.sure().is_empty() {
            for &known in project.known_method(call).unwrap_or_default() {
                let known = self.of_known(project, call, known);
                known.into_iter().for_each(|function| {
                    let has_others = !found.is_empty() && !found.is_guess;
                    found.add(function);
                    found.is_unsure |= has_others;
                });
            }
        }
        if found.is_empty() {
            found = self.of_macro(project, call, names);
        }
        match found.is_empty() {
            true => self.of_extractor(project, call),
            false => found,
        }
    }

    /// The `from_request` of your own `User` for `request.guard::<User>()`, which is how rocket
    /// calls it.
    fn of_extractor(&self, project: &Project, call: Place) -> Found {
        let File { tree, names, .. } = project.file(call.file);
        let Kind::MethodCall {
            method,
            types,
            args,
            ..
        } = tree.kind(call.node)
        else {
            return Found::default();
        };
        let (&[ty], true) = (&types[..], args.is_empty()) else {
            return Found::default();
        };
        if tree.text(*method) != "guard" {
            return Found::default();
        }
        let types = names.globals(ty).iter();
        let mut found = types.map(|ty| self.named(project, &format!("{ty}::from_request"), None));
        found.find(|found| !found.is_empty()).unwrap_or_default()
    }

    /// The functions that a call can go to if a macro makes them.
    fn of_macro(&self, project: &Project, call: Place, names: &[String]) -> Found {
        let made = project.made().find(project, call, names);
        let mut found = self.of_places(project, &made.places);
        found.is_unsure |= made.is_unsure;
        found
    }

    /// The functions that a method can be that another program found. For one that a
    /// trait asks for, that is the one of every type with the trait, and with what else the call
    /// asks for.
    fn of_known(&self, project: &Project, call: Place, known: Place) -> Vec<Found> {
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
            let same = self.implemented.get(&key).map_or(&[][..], Vec::as_slice);
            let full_name = |at: Place| project.file(at.file).names.globals(at.node).first();
            let ty = |&number: &usize| {
                let name = full_name(self.functions[number].place)?;
                Some(name.rsplit_once("::")?.0.to_owned())
            };
            let of = tree.node(known.node).parent;
            let of = of.and_then(|node| full_name(Place { node, ..known }));
            let of = of.map_or("", String::as_str);
            let asked = Asked::new(self, project, call);
            let fits = |number: &&usize| ty(number).is_none_or(|ty| asked.can_be(of, &ty));
            let mut fitting: Vec<&usize> = same.iter().filter(fits).collect();
            if fitting.is_empty() {
                // There is something that we do not see.
                fitting.extend(same);
            }
            all.extend(fitting.into_iter().map(one));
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
        let asked = Asked::new(self, project, call);
        let fitting = |name: &String| self.fitting(project, call, name, &asked);
        let mut targets = names.iter().map(fitting);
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

    /// The functions that a name can be, for the type that a call uses it on. The method in an
    /// `impl Load for Vec<u8>` is not for every `Vec`.
    fn fitting(&self, project: &Project, call: Place, name: &str, asked: &Asked) -> Found {
        let mut found = self.named(project, name, Some(asked));
        let fit = |number: usize| project.fits_receiver(call, self.functions[number].place);
        let fits: Vec<Fit> = found.functions.iter().map(|&number| fit(number)).collect();
        // An `impl Page<Ready>` has nothing for a `Page<Draft>`, also if there is no other one.
        let can_fit = !fits.contains(&Fit::No);
        if !fits.iter().all(|&fit| fit == Fit::Yes) && !(can_fit && self.is_only_one(project, name))
        {
            let mut each = fits.iter();
            found.functions.retain(|_| each.next() != Some(&Fit::No));
            found.is_unsure |= fits.contains(&Fit::Maybe);
        }
        self.by_input(project, call, name, found)
    }

    /// Those of the functions that take what a call gives, such as one of many `from`.
    fn by_input(&self, project: &Project, call: Place, name: &str, mut found: Found) -> Found {
        let owner = name.rsplit_once("::").map_or("", |(owner, _)| owner);
        // The ones for a trait are those of many types.
        if found.is_empty() || project.is_trait(owner) {
            return found;
        }
        if found.is_cut {
            return self.out_of_many(project, call, name).unwrap_or(found);
        }
        let places = found.functions.iter();
        let places: Vec<Place> = places.map(|&number| self.functions[number].place).collect();
        let chosen = project.chosen(call, &places);
        let mut each = places.iter();
        found
            .functions
            .retain(|_| each.next().is_some_and(|place| chosen.ways.contains(place)));
        found.is_unsure &= chosen.ways.len() == places.len();
        found.limit(chosen.certainty);
        found
    }

    /// The same if there are too many to keep all of them. A type can have a hundred `from`, and
    /// what the call gives still fits only one.
    fn out_of_many(&self, project: &Project, call: Place, name: &str) -> Option<Found> {
        let all = project.defined(name);
        if all.len() > MAX_COMPARED {
            return None;
        }
        let mut all = pick(project, all, Whose::Itself).into_owned();
        all.retain(|&function| project.can_mean(call, function));
        let chosen = project.chosen(call, &all);
        let is_enough = !chosen.ways.is_empty() && chosen.ways.len() <= MAX_TARGETS;
        is_enough.then(|| {
            let mut found = self.of_places(project, &chosen.ways);
            found.limit(chosen.certainty);
            found
        })
    }

    /// Whether a type of the project has only one method with this name. Then a call can go to
    /// no other one, and it does not matter that we do not know the `S` of a `Builder<S>`.
    fn is_only_one(&self, project: &Project, name: &str) -> bool {
        let Some((owner, method)) = name.rsplit_once("::") else {
            return false;
        };
        let has_none = |of_trait: &String| {
            let name = format!("{of_trait}::{method}");
            self.with_name(project, &name, Whose::Itself).is_empty()
        };
        project.defined(name).len() == 1
            && project.is_own(owner)
            && !has_unknown_methods(project, owner)
            && self.traits.get(owner).into_iter().flatten().all(has_none)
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
        let found = self.named(
            project,
            &format!("{}::{}", last.name, tree.text(*method)),
            None,
        );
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
        let (Some(ty), Some(method)) = (tree.type_in_brackets(name), tree.kind(name).name()) else {
            return Found::default();
        };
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
            let found = of_trait.unwrap_or_else(|| self.named(project, &full, None));
            self.by_input(project, call, &full, found)
        });
        found.find(|found| !found.is_empty()).unwrap_or_default()
    }

    /// Where the functions are that a call goes to for sure, if the code names them or uses an
    /// operator such as `a + b`. Only the project's own, and no constants.
    ///
    /// This is for whoever follows data and already knows what an `into` gives.
    /// [`Calls::sure_targets`] also has the `from` that it calls.
    pub fn named_targets(&self, project: &Project, call: Place) -> Vec<Place> {
        let tree = &project.file(call.file).tree;
        let function = self.function_around(project, call);
        // Many rules ask about the same call, and working it out takes long.
        match function.and_then(|one| find_call(tree, &one.calls, |call| call, call.node)) {
            Some(known) => self.sure_functions(&known.found),
            None => self.sure_functions(&self.targets(project, call, &project.full_names(call))),
        }
    }

    /// The function that some code is in.
    fn function_around(&self, project: &Project, code: Place) -> Option<&Function> {
        let tree = &project.file(code.file).tree;
        let is_function = |id: &NodeId| matches!(tree.kind(*id), Kind::Function { .. });
        let node = tree.around(code.node).find(is_function)?;
        let number = self.numbers.get(&Place { node, ..code })?;
        Some(&self.functions[*number])
    }

    fn sure_functions(&self, found: &Found) -> Vec<Place> {
        let functions = found.sure().iter().map(|&number| &self.functions[number]);
        let functions = functions.filter(|function| !function.is_constant);
        functions.map(|function| function.place).collect()
    }

    /// Every constant or `static` of the project that a name can stand for. For the constant of
    /// a trait, that is the one of each type with the trait. `None` if there are too many.
    pub fn constants(&self, project: &Project, name: Place) -> Option<Vec<Place>> {
        let found = self.targets(project, name, &project.full_names(name));
        let functions = found
            .functions
            .iter()
            .map(|&number| &self.functions[number]);
        let constants = functions.filter(|function| function.is_constant);
        let constants = constants.map(|constant| constant.place).collect();
        (!found.is_cut).then_some(constants)
    }

    /// Whether one of the project's own types always has a method, itself or from a trait.
    /// If a whole file is not always there, nobody else can tell either, so that counts.
    pub fn has_method(&self, project: &Project, ty: &str, method: &str) -> bool {
        let found = self.named(project, &format!("{ty}::{method}"), None);
        found.functions.iter().any(|&number| {
            let place = self.functions[number].place;
            let file = project.file(place.file);
            !file.is_test(place.node) && !is_conditional(&file.tree, place.node)
        })
    }

    /// The functions a name can be. A method that a type does not have itself
    /// can be in one of its traits. If the name is for a type parameter, `asked` has what else
    /// its type needs.
    fn named(&self, project: &Project, name: &str, asked: Option<&Asked>) -> Found {
        let Some((owner, method)) = name.rsplit_once("::") else {
            return self.with_name(project, name, Whose::Itself);
        };
        if !project.defined(name).is_empty() {
            return self.of_all_types(project, owner, method, asked);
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
                    all.add(self.of_all_types(project, &name, method, asked));
                }
            }
        }
        all
    }

    /// The functions that one name can be. The method of a trait can be that of any type with
    /// the trait, and with all others that are asked for.
    fn of_all_types(
        &self,
        project: &Project,
        owner: &str,
        method: &str,
        asked: Option<&Asked>,
    ) -> Found {
        let name = format!("{owner}::{method}");
        let mut all = self.with_name(project, &name, Whose::Itself);
        let types = self.types.get(owner).map_or(&[][..], Vec::as_slice);
        let unnamed = self.of_unnamed.get(&name).map_or(&[][..], Vec::as_slice);
        let mut fitting: (Vec<&String>, Vec<usize>) = (types.iter().collect(), unnamed.to_vec());
        // If there is only one, it has to be that.
        if let Some(asked) = asked.filter(|_| types.len() + unnamed.len() > 1) {
            let types = asked.types(owner);
            let can_be = !unnamed.is_empty() && asked.can_be_unnamed(owner);
            let unnamed = unnamed.iter().copied();
            let unnamed = unnamed.filter(|&one| can_be || self.is_for_any(project, one));
            let unnamed: Vec<usize> = unnamed.collect();
            // If none of them fits, there is something that we do not see.
            if !types.is_empty() || !unnamed.is_empty() {
                fitting = (types, unnamed);
            }
        }
        let (types, unnamed) = fitting;
        for ty in types {
            let of_type = format!("{ty}::{method}");
            all.add(self.with_name(project, &of_type, Whose::Trait(owner)));
            all.is_unsure = true;
            if all.is_cut {
                break;
            }
        }
        if !unnamed.is_empty() {
            all.add(Found {
                functions: unnamed,
                is_unsure: true,
                ..Found::default()
            });
        }
        all
    }

    /// Whether a method is in the `impl Num for $ty` of a macro.
    fn is_for_any(&self, project: &Project, method: usize) -> bool {
        let place = self.functions[method].place;
        let tree = &project.file(place.file).tree;
        let around = tree.node(place.node).parent.map(|id| tree.kind(id));
        matches!(around, Some(Kind::Impl { target, .. })
            if tree.text(tree.node(*target).span).starts_with('$'))
    }

    /// The functions with exactly this name. A type can have several methods
    /// with one name, such as `from` for `From<A>` and `From<B>`. Then we cannot
    /// tell which one it is. With `#[cfg]` there can also be a few versions.
    fn with_name(&self, project: &Project, name: &str, whose: Whose) -> Found {
        self.of_places(project, &pick(project, project.defined(name), whose))
    }

    /// The same for the places of these functions.
    fn of_places(&self, project: &Project, places: &[Place]) -> Found {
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
            is_guess: false,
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
        self.in_order_with(can_guess, |_| false)
    }

    /// The same, but some of the calls without a name count too, see
    /// [`Calls::unnamed_targets_of`].
    pub fn in_order_with(
        &self,
        can_guess: impl Fn(Place) -> Guess,
        is_wanted: impl Fn(Place) -> bool,
    ) -> Vec<Vec<Place>> {
        let place = |number: usize| self.functions[number].place;
        let mut targets = self.targets_of_each(|function, call| {
            let node = call.node;
            self.functions_of(call, || can_guess(Place { node, ..function }))
        });
        for (function, targets) in self.functions.iter().zip(&mut targets) {
            let unnamed = function.implicit.iter().map(|(_, call)| call);
            let at = |call: &Call| Place {
                node: call.node,
                ..function.place
            };
            let wanted = unnamed.filter(|call| is_wanted(at(call)));
            targets.extend(wanted.flat_map(|call| &call.found.functions));
        }
        let groups = groups(&targets);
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
        let same = match call.found.is_guess {
            true => Some(&call.found.functions),
            false => same.map(|same| &self.same_name[same]),
        };
        let Some(same) = same else {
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

    /// The same for the calls that do not name what they call, such as the `from` in `load()?`.
    pub fn unnamed_targets_of(&self, function: Place) -> impl Iterator<Item = Targets> {
        let number = self.numbers.get(&function);
        let calls = number
            .into_iter()
            .flat_map(|&n| &self.functions[n].implicit);
        calls.map(|(_, call)| self.all_targets(call, || Guess::Nothing))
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
        let callers = self.callers.get_or_init(|| self.find_callers());
        let number = self.numbers.get(&function);
        number.map_or(&[], |&number| &callers[number])
    }

    /// The same for each function, by its number.
    fn find_callers(&self) -> Vec<Vec<Caller>> {
        let mut callers = vec![Vec::new(); self.functions.len()];
        for from in &self.functions {
            for call in from.all_calls() {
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
    }

    fn macros(&self, project: &Project) -> &Macros {
        self.macros.get_or_init(|| Macros::of(self, project))
    }

    /// Every function that one call can go to, the other way around from [`Calls::callers`].
    /// Outside of functions, as in a `static`, that is only what is clear from the types. No
    /// constants, so for `HOOK()` this does not know which function is in there.
    pub fn targets_of_call(&self, project: &Project, call: Place) -> Targets {
        let tree = &project.file(call.file).tree;
        let function = self.function_around(project, call);
        let known =
            function.and_then(|function| find_call(tree, &function.calls, |call| call, call.node));
        let implicit = function.and_then(|function| {
            let found = find_call(tree, &function.implicit, |(_, call)| call, call.node);
            found.map(|(_, call)| call)
        });
        let mut targets = match known.or(implicit) {
            Some(known) => self.all_targets(known, || Guess::Any),
            None => {
                let mut found = self.targets(project, call, &project.full_names(call));
                if function.is_none() && found.is_empty() {
                    found = self.of_implicit(project, call);
                }
                self.all_targets(
                    &Call {
                        node: call.node,
                        found,
                        same_name: None,
                        is_too_common: false,
                    },
                    || Guess::Any,
                )
            }
        };
        // The name of a method can say less than the types, as for `x.into()`.
        if let Some(implicit) = implicit.filter(|_| known.is_some()) {
            let implicit = self.all_targets(implicit, || Guess::Any);
            if targets.functions.is_empty() || implicit.is_sure() {
                targets = implicit;
            } else {
                targets.functions.extend(implicit.functions);
            }
        }
        targets
            .functions
            .retain(|&place| !project.is_constant(place));
        if targets.functions.is_empty() {
            targets.certainty = Certainty::SameName;
        }
        targets
    }

    /// The calls that can go to a function from code that is in no function: from the body of a
    /// `macro_rules`, and from an attribute.
    pub fn callers_outside(&self, project: &Project, function: Place) -> &[Caller] {
        let number = self.numbers.get(&function);
        number.map_or(&[], |&number| self.macros(project).callers(number))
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
                let functions = self.functions_of(call, || Guess::Nothing);
                let places = functions.iter();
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
        groups(&self.targets_of_each(follow))
    }

    /// For each function, the numbers of those that it calls.
    fn targets_of_each<'c>(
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
        targets.collect()
    }
}

/// Where a method call can go if the project has no method with one of its full names.
fn others(project: &Project, call: Place, names: &[String]) -> Others {
    let split: Vec<(&str, &str)> = names.iter().filter_map(|n| n.rsplit_once("::")).collect();
    let Some(&(last, method)) = split.last() else {
        let kind = project.file(call.file).tree.kind(call.node);
        let is_from_library = matches!(kind, &Kind::MethodCall { receiver: node, .. }
            if project.is_from_library(Place { node, ..call }));
        return match is_from_library {
            true => Others::Added(None),
            false => Others::Any,
        };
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
    Others::Added(Some(types.collect()))
}

/// The functions among those with the same full name that a call means.
fn pick<'p>(project: &Project, places: &'p [Place], whose: Whose) -> Cow<'p, [Place]> {
    if places.len() < 2 && matches!(whose, Whose::Itself) || places.len() > MAX_COMPARED {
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

/// The one with this node, in a list that is in the order of the code.
fn find_call<'c, T>(
    tree: &Tree,
    calls: &'c [T],
    call: impl Fn(&T) -> &Call,
    node: NodeId,
) -> Option<&'c T> {
    let span = |other: &T| tree.node(call(other).node).span;
    let wanted = tree.node(node).span;
    let first = calls.partition_point(|other| span(other) < wanted);
    let mut same = calls[first..]
        .iter()
        .take_while(|&other| span(other) == wanted);
    same.find(|&other| call(other).node == node)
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
