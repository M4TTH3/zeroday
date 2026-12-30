//! Finds the type of a value when somebody wrote it down.
//!
//! The compiler can work out every type. We only use the ones in the code, such
//! as `id: i64` or `parse::<i64>()`. For the rest the answer is `None`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use crate::ends::macro_name;
use crate::names::VariableId;
use crate::project::{File, Place, Project};
use crate::{Kind, Literal, NodeId, Span, Tree, std_types};

/// A type such as `Option<i64>`. References are left out.
#[derive(Clone, Debug, PartialEq)]
pub struct Type {
    /// The full name, such as `my_app::User`. A type parameter `T` is called `<T>`.
    pub name: String,
    /// The types in the brackets. One we cannot tell is called `unknown`.
    pub args: Vec<Type>,
}

const UNKNOWN: &str = "unknown";

/// The name of `(A, B)`.
pub const TUPLE: &str = "(tuple)";

/// The name of an error that can be anything, as in `x.map_err(Error::from)`.
pub const UNKNOWN_ERROR: &str = "(error)";

/// Types that hold one value, and give it away with `x.0` or `x.into_inner()`.
const WRAPPERS: &[&str] = &[
    "Data",
    "Extension",
    "Form",
    "Json",
    "Path",
    "Query",
    "State",
];

/// Types that every file can use. A library that has its own `Vec` or `Result` means
/// something very similar with it, and nobody makes another `u8`.
const USUAL: &[&str] = &[
    "Box", "Option", "Result", "String", "Vec", "bool", "char", "f32", "f64", "i128", "i16", "i32",
    "i64", "i8", "isize", "str", "u128", "u16", "u32", "u64", "u8", "usize",
];

/// Types that stand for the value they hold, as in `store.save()` for an
/// `Arc<Store>`.
const POINTERS: &[&str] = &[
    "Arc", "Box", "Deref", "DerefMut", "Lazy", "LazyCell", "LazyLock", "Pin", "Rc", GUARD,
];

/// Types that hold one value and lend it out, as in `list.lock()`.
const LOCKS: &[&str] = &["Mutex", "RefCell", "RwLock"];

/// What a lock gives. `x.lock()` and `x.lock().unwrap()` are the same for us.
const GUARD: &str = "MutexGuard";

impl Type {
    fn plain(name: &str) -> Self {
        Type {
            name: name.to_owned(),
            args: Vec::new(),
        }
    }

    /// Whether we can tell what it is.
    pub fn is_known(&self) -> bool {
        self.name != UNKNOWN
    }

    pub(crate) fn is_one_of(&self, names: &[&str]) -> bool {
        let last = self.name.rsplit("::").next();
        last.is_some_and(|last| names.contains(&last))
    }

    /// The `T` if this is a type parameter.
    pub fn parameter(&self) -> Option<&str> {
        self.name.strip_prefix('<')?.strip_suffix('>')
    }

    /// How many types it is made of.
    fn size(&self) -> usize {
        1 + self.args.iter().map(Type::size).sum::<usize>()
    }

    /// This type, and what it points to, so `Arc<Store>` also gives `Store`.
    pub fn with_target(&self) -> impl Iterator<Item = &Type> {
        std::iter::successors(Some(self), |ty| {
            let is_pointer = ty.is_one_of(POINTERS) || ty.is_one_of(WRAPPERS);
            is_pointer.then(|| ty.args.first()).flatten()
        })
    }

    /// This type and all types in it, so `Option<Store>` also gives `Store`.
    pub fn with_parts(&self) -> impl Iterator<Item = &Type> {
        let mut todo = vec![self];
        std::iter::from_fn(move || {
            let ty = todo.pop()?;
            todo.extend(&ty.args);
            Some(ty)
        })
    }

    /// One part of a tuple, by number.
    fn part(mut self, number: usize) -> Option<Type> {
        let is_it = self.name == TUPLE && number < self.args.len();
        is_it
            .then(|| self.args.swap_remove(number))
            .filter(Type::is_known)
    }

    /// The `T` of an `Option<T>` or `Result<T, E>`.
    fn inside(self) -> Option<Type> {
        if self.name == GUARD {
            return Some(self);
        }
        self.is_one_of(&["Option", "Result"])
            .then(|| self.args.into_iter().next())
            .flatten()
            .filter(Type::is_known)
    }
}

impl Project {
    /// The type of a value, or `None` if it is not written anywhere.
    ///
    /// It is also `None` for something like `Arc::new(make())`. That is an `Arc`, but its
    /// methods can be those of anything. [`Project::outer_type_of`] gives the `Arc`.
    pub fn type_of(&self, place: Place) -> Option<Type> {
        let ty = self.search(place, true)?;
        let is_clear = ty.with_target().all(Type::is_known);
        is_clear.then_some(ty)
    }

    /// Like [`Project::type_of`], but it also gives a type if the value can stand for another
    /// one that we do not know.
    pub fn outer_type_of(&self, place: Place) -> Option<Type> {
        self.search(place, false).filter(Type::is_known)
    }

    fn search(&self, place: Place, is_strict: bool) -> Option<Type> {
        let search = Search {
            project: self,
            is_strict,
            left: Cell::new(MAX_STEPS),
            seen: RefCell::default(),
        };
        search.value(place)
    }

    /// The full names a method can have, such as `app::Store::clean` for
    /// `store.clean()`. Empty if the type is not known.
    pub fn method_names(&self, call: Place) -> Vec<String> {
        let file = self.file(call.file);
        let known = file.names.globals(call.node);
        let Kind::MethodCall {
            receiver, method, ..
        } = file.tree.kind(call.node)
        else {
            return Vec::new();
        };
        if !known.is_empty() {
            return known.to_vec();
        }
        let place = Place {
            node: *receiver,
            ..call
        };
        let method = file.tree.text(*method);
        // An `Arc` has its own `clone`, whatever is in it.
        let is_of_pointer = |ty: &Type| method == "clone" && ty.is_one_of(&["Rc", "Arc"]);
        let ty = self.type_of(place);
        let ty = ty.or_else(|| self.outer_type_of(place).filter(is_of_pointer));
        let Some(ty) = ty else {
            return Vec::new();
        };
        let mut names = Vec::new();
        for ty in ty.with_target().filter(|ty| ty.is_known()) {
            // The `T` of `fn save<T: Store>(store: T)` can be any type that is a `Store`.
            if let Some(parameter) = ty.parameter() {
                names.extend(self.needed_methods(call, parameter, method));
                break;
            }
            let name = format!("{}::{method}", ty.name);
            // A type hides what it points to, so the first one that has the
            // method is it. Cloning an `Rc` never clones what is in it.
            let is_it = !self.defined(&name).is_empty() || is_of_pointer(ty);
            names.push(name);
            if is_it {
                break;
            }
        }
        names
    }

    /// The full names that a method of a type parameter has in the traits of the project that
    /// the code asks for. A macro can write code that we cannot see, so then there are none.
    pub(crate) fn needed_methods(&self, call: Place, parameter: &str, method: &str) -> Vec<String> {
        let file = self.file(call.file);
        let mut traits = Vec::new();
        for bound in file.tree.bounds(call.node, parameter).unwrap_or_default() {
            file.tree.each_child(bound, &mut |needs| {
                if let Kind::Other { children, .. } = file.tree.kind(needs) {
                    traits.extend(children.iter().flat_map(|&id| file.names.globals(id)));
                }
            });
        }
        let is_seen = |name: &&String| !self.is_in_a_macro(name);
        let names = traits.into_iter().filter(is_seen);
        let names = names.map(|name| format!("{name}::{method}"));
        names
            .filter(|name| !self.defined(name).is_empty())
            .collect()
    }

    /// The name, if there is one or if all of them mean the same thing. A file
    /// that is in two modules gives everything in it two names. Nobody defines a name such as
    /// `Page::default` after a `derive`, so then it is about what it belongs to.
    fn only_name<'n>(&self, names: &'n [String]) -> Option<&'n String> {
        let (first, more) = names.split_first()?;
        let meaning = |name: &'n str| match self.defined(name) {
            [] => name
                .rsplit_once("::")
                .map(|(owner, last)| (self.defined(owner), last)),
            places => Some((places, "")),
        };
        let known = meaning(first).filter(|(places, _)| !places.is_empty());
        let is_same = |name: &'n String| known.is_some() && meaning(name) == known;
        more.iter().all(is_same).then_some(first)
    }
}

/// How many steps to take from a value to its type. Types can contain
/// themselves, so there has to be a limit.
const MAX_STEPS: usize = 300;

/// The type of a value that is written in the code.
fn literal_type(literal: &Literal, text: &str) -> Option<Type> {
    match literal {
        // `b"a"` and `c"a"` are something else.
        Literal::Text => (!text.starts_with(['b', 'c'])).then(|| Type::plain("str")),
        Literal::Bool => Some(Type::plain("bool")),
        Literal::Char => Some(Type::plain("char")),
        Literal::Number => {
            // Only `1_u8` says what it is.
            let is_plain = !text.starts_with("0x");
            let start = text.rfind(['f', 'i', 'u']).filter(|_| is_plain)?;
            Some(Type::plain(&text[start..])).filter(std_types::is_number)
        }
    }
}

/// The search for one type.
struct Search<'a> {
    project: &'a Project,
    /// Whether a type of a library only counts if it surely does not stand for another one.
    is_strict: bool,
    /// How many more steps we can take.
    left: Cell<usize>,
    /// The types of calls we already know. In a long chain, each call asks for the one before
    /// it a few times.
    seen: RefCell<HashMap<Place, Option<Type>>>,
}

impl Search<'_> {
    fn step(&self) -> Option<()> {
        self.left.set(self.left.get().checked_sub(1)?);
        Some(())
    }

    fn value(&self, place: Place) -> Option<Type> {
        let kind = self.project.file(place.file).tree.kind(place.node);
        if !matches!(kind, Kind::MethodCall { .. }) {
            return self.new_value(place);
        }
        if let Some(known) = self.seen.borrow().get(&place) {
            return known.clone();
        }
        let ty = self.new_value(place);
        self.seen.borrow_mut().insert(place, ty.clone());
        ty
    }

    fn new_value(&self, place: Place) -> Option<Type> {
        self.step()?;
        let file = self.project.file(place.file);
        let at = |node| Place { node, ..place };
        match file.tree.kind(place.node) {
            Kind::NamedType { .. } => self.written(place),
            Kind::Param { ty: Some(ty), .. }
            | Kind::Let { ty: Some(ty), .. }
            | Kind::Global { ty: Some(ty), .. }
            | Kind::FieldDef { ty, .. } => self.written(at(*ty)),
            Kind::Literal(literal) => {
                literal_type(literal, file.tree.text(file.tree.node(place.node).span))
            }
            Kind::Path { .. } | Kind::Binding { .. } => self.named(place),
            Kind::Borrow { value, .. } => self.value(at(*value)),
            Kind::Unary { op, value } => {
                let ty = self.value(at(*value))?;
                self.unary(file.tree.text(*op), ty)
            }
            Kind::Binary { op, left, right } => {
                self.binary(file.tree.text(*op), at(*left), at(*right))
            }
            Kind::Index { of, index } => {
                let is_range = is_range(&file.tree, *index);
                let owner = self.value(at(*of))?;
                let mut types = owner.with_target();
                types.find_map(|ty| std_types::at_index(ty, is_range).filter(Type::is_known))
            }
            // For `0..list.len()`, what a `for` gets out of it.
            Kind::Other {
                name: "range",
                children,
            } => {
                let item = children.iter().find_map(|&end| self.value(at(end)))?;
                Some(Type {
                    name: std_types::ITERATOR.to_owned(),
                    args: vec![item],
                })
            }
            Kind::List { items } => self.list(place, items),
            // `load().await` has the type that `async fn load` names. We do not look
            // further for a variable that holds the call.
            Kind::Await { value } => match file.tree.kind(*value) {
                Kind::Call { .. } | Kind::MethodCall { .. } => self.value(at(*value)),
                _ => None,
            },
            Kind::Cast { ty, .. } => self.written(at(*ty)),
            Kind::New { ty, .. } => {
                let ty = self.written(at(*ty))?;
                Some(self.enum_of(&ty.name).unwrap_or(ty))
            }
            Kind::OrReturn { value } => self.value(at(*value))?.inside(),
            Kind::Field { of, name } => {
                let owner = self.value(at(*of))?;
                let name = file.tree.text(*name);
                owner.with_target().find_map(|ty| match name {
                    "0" if self.is_wrapper(ty) => ty.args.first().cloned(),
                    _ if ty.name == TUPLE => ty.clone().part(name.parse().ok()?),
                    _ => self.field(ty, name),
                })
            }
            Kind::Call { callee, args } => {
                let names = file.names.globals(*callee);
                self.result(names)
                    .or_else(|| match args[..] {
                        [arg] => self.wrapped(names, at(arg)),
                        _ => None,
                    })
                    .or_else(|| self.made(names, args, place))
            }
            Kind::Macro { path, args } => self.made_by_macro(at(*path), args),
            Kind::MethodCall { receiver, .. } => self.method(place, at(*receiver)),
            // All ways have the same type, so one with a known type is enough. Others may
            // only leave the function. One with a `#[cfg]` may not be there at all.
            Kind::Match { arms, .. } => {
                let arms = arms.iter().take_while(|_| self.left.get() > 0);
                let mut arms = arms.filter(|&&arm| !file.tree.is_conditional(arm));
                arms.find_map(|&arm| self.value(at(arm)))
            }
            Kind::Arm { body, .. } => self.value(at(*body)),
            Kind::If {
                then,
                otherwise: Some(otherwise),
                ..
            } => self.value(at(*then)).or_else(|| self.value(at(*otherwise))),
            Kind::Block {
                value: Some(value), ..
            } if !file.tree.is_conditional(*value) => self.value(at(*value)),
            _ => None,
        }
    }

    /// The type of a variable or a constant.
    fn named(&self, place: Place) -> Option<Type> {
        let names = &self.project.file(place.file).names;
        let Some(variable) = names.variable(place.node) else {
            return self.global(names.globals(place.node));
        };
        let ty = self.variable(place, variable)?;
        let mut others =
            std::iter::successors(Some(variable), |&variable| names.otherwise(variable));
        let is_same = |other| self.variable(place, other).as_ref() == Some(&ty);
        others.all(is_same).then_some(ty)
    }

    fn unary(&self, op: &str, ty: Type) -> Option<Type> {
        match op {
            // A reference is left out, so it is the same.
            "*" if ty.is_one_of(POINTERS) => ty.args.into_iter().next().filter(Type::is_known),
            // Your own type can say that `*x` is something else.
            "*" => {
                let own = format!("{}::deref", ty.name);
                self.project.defined(&own).is_empty().then_some(ty)
            }
            // For another type, this can give anything.
            _ => Some(ty).filter(|ty| ty.name == "bool" || std_types::is_number(ty)),
        }
    }

    fn binary(&self, op: &str, left: Place, right: Place) -> Option<Type> {
        match op {
            "!=" | "&&" | "<" | "<=" | "==" | ">" | ">=" | "||" => Some(Type::plain("bool")),
            "<<" | ">>" => self.value(left).filter(std_types::is_number),
            _ => {
                // In `2 * size`, only the right side says what it is.
                let tree = &self.project.file(left.file).tree;
                let is_number = matches!(tree.kind(left.node), Kind::Literal(Literal::Number));
                let other = || self.value(right).filter(|_| is_number);
                let ty = self.value(left).or_else(other)?;
                let is_plain = std_types::is_number(&ty) || ty.name == "String";
                is_plain.then_some(ty)
            }
        }
    }

    fn made_by_macro(&self, path: Place, args: &[NodeId]) -> Option<Type> {
        match macro_name(self.project, self.project.file(path.file), path.node)? {
            "format" => Some(Type::plain("String")),
            "vec" => {
                let item = args.first();
                let item = item.and_then(|&node| self.value(Place { node, ..path }));
                Some(Type {
                    name: "Vec".to_owned(),
                    args: vec![item.unwrap_or_else(|| Type::plain(UNKNOWN))],
                })
            }
            _ => None,
        }
    }

    /// The type of a constant or `static`.
    fn global(&self, names: &[String]) -> Option<Type> {
        let [place] = self.project.defined(self.project.only_name(names)?)[..] else {
            return None;
        };
        match self.project.file(place.file).tree.kind(place.node) {
            Kind::Global { ty, .. } => self.written(Place {
                node: (*ty)?,
                ..place
            }),
            _ => None,
        }
    }

    /// The type of `(a, b)`. For `[a, b]` there is no name, so it is not known.
    fn list(&self, place: Place, items: &[NodeId]) -> Option<Type> {
        let tree = &self.project.file(place.file).tree;
        let is_tuple = tree.text(tree.node(place.node).span).starts_with('(');
        if !is_tuple || items.len() > self.left.get() {
            return None;
        }
        let items = items.iter().map(|&node| {
            let ty = self.value(Place { node, ..place });
            ty.unwrap_or_else(|| Type::plain(UNKNOWN))
        });
        Some(Type {
            name: TUPLE.to_owned(),
            args: items.collect(),
        })
    }

    /// The type that a method gives.
    fn method(&self, call: Place, receiver: Place) -> Option<Type> {
        let known = self.known_method(call, receiver);
        known.or_else(|| self.std_method(call, receiver))
    }

    /// The same for a method of the standard library, if nobody wrote one with that name for
    /// the type.
    fn std_method(&self, call: Place, receiver: Place) -> Option<Type> {
        let tree = &self.project.file(call.file).tree;
        let Kind::MethodCall { method, args, .. } = tree.kind(call.node) else {
            return None;
        };
        let owner = self.value(receiver)?;
        let method = tree.text(*method);
        let is_range = matches!(args[..], [arg] if is_range(tree, arg));
        let is_known = |ty: &&Type| self.project.defined(&ty.name).is_empty();
        for ty in owner.with_target().take_while(is_known) {
            if let Some(ty) = std_types::of_method(ty, method, is_range) {
                return Some(ty).filter(Type::is_known);
            }
            if let [arg] = args[..]
                && let Kind::Closure { body, .. } = tree.kind(arg)
                && matches!(
                    method,
                    "and_then" | "filter_map" | "find_map" | "flat_map" | "map"
                )
            {
                let made = self.value(Place {
                    node: *body,
                    ..call
                })?;
                return std_types::of_closure(ty, method, made);
            }
        }
        None
    }

    /// The type that a method gives, without what we know about the standard library.
    fn known_method(&self, call: Place, receiver: Place) -> Option<Type> {
        let file = self.project.file(call.file);
        let Kind::MethodCall {
            method,
            types,
            args,
            ..
        } = file.tree.kind(call.node)
        else {
            return None;
        };
        // For a method of the project, that is what it says.
        let result = || {
            let known = self.result(file.names.globals(call.node));
            known.or_else(|| self.result_of(self.called(call)?))
        };
        let method = file.tree.text(*method);
        // Your own `get::<T>()` can give anything.
        if let [ty] = types[..]
            && let Some(outside) = opens(&file.tree, call.node, method, args.is_empty())
            && self.called(call).is_none()
        {
            return Some(Type {
                name: outside.to_owned(),
                args: vec![self.written(Place { node: ty, ..call })?],
            });
        }
        match method {
            "into_inner" => {
                let owner = self.value(receiver)?;
                let is_it = self.is_wrapper(&owner);
                is_it.then(|| owner.args.into_iter().next()).flatten()
            }
            "blocking_lock" | "blocking_read" | "blocking_write" | "borrow" | "borrow_mut"
            | "lock" | "lock_owned" | "read" | "read_owned" | "try_lock" | "write"
            | "write_owned" => guard_of(&self.value(receiver)?).or_else(result),
            "as_deref" | "as_deref_mut" | "as_mut" | "as_ref" | "inspect" | "inspect_err" => {
                let owner = self.value(receiver)?;
                owner
                    .is_one_of(&["Option", "Pin", "Result"])
                    .then_some(owner)
            }
            // These only change the error.
            "context" | "map_err" | "ok" | "ok_or" | "ok_or_else" | "with_context" | "wrap_err"
            | "wrap_err_with" => {
                let owner = self.value(receiver);
                let changed = owner.and_then(|owner| with_other_error(owner, method));
                changed.or_else(result)
            }
            "get_or_init" | "get_or_try_init" | "get" => {
                in_cell(&self.value(receiver)?, method).or_else(result)
            }
            "unwrap" | "expect" | "unwrap_or" | "unwrap_or_default" => {
                self.value(receiver)?.inside()
            }
            "clone" | "cloned" | "copied" => result().or_else(|| self.value(receiver)),
            // These give the same for all types that have them.
            "as_str" => result().or_else(|| Some(Type::plain("str"))),
            "to_string" | "to_lowercase" | "to_uppercase" => {
                result().or_else(|| Some(Type::plain("String")))
            }
            "as_bytes" | "into_bytes" => result().or_else(|| {
                Some(Type {
                    name: "Vec".to_owned(),
                    args: vec![Type::plain("u8")],
                })
            }),
            _ => result(),
        }
    }

    /// A type as somebody wrote it.
    fn written(&self, place: Place) -> Option<Type> {
        self.step()?;
        let file = self.project.file(place.file);
        let types = match file.tree.kind(place.node) {
            Kind::NamedType { types, .. } => types,
            // For `impl Store + Send`, that is `Store`.
            Kind::Other {
                name: "bounded_type" | "dyn" | "impl",
                children,
            } => {
                let node = *children.first()?;
                return self.written(Place { node, ..place });
            }
            // The `Target = Store` in `impl Deref<Target = Store>`.
            Kind::Other {
                name: "type_binding",
                children,
            } => {
                let node = *children.last()?;
                return self.written(Place { node, ..place });
            }
            Kind::Other {
                name: "tuple_type",
                children,
            } => {
                return Some(Type {
                    name: TUPLE.to_owned(),
                    args: self.all_written(place, children)?,
                });
            }
            _ => return None,
        };
        let name = self.type_name(file, place.node)?;
        let args = self.all_written(place, types)?;
        if let [Place { file, node }] = self.project.defined(&name)[..]
            && let tree = &self.project.file(file).tree
            && let Kind::TypeAlias { ty, .. } = tree.kind(node)
        {
            let ty = self.written(Place { file, node: *ty })?;
            return self.fill_in(ty, Place { file, node }, &args);
        }
        Some(Type { name, args })
    }

    /// The full name of a type. After `use a::*` there can be several, and then we
    /// can only tell sometimes.
    fn type_name(&self, file: &File, node: NodeId) -> Option<String> {
        let all = file.names.globals(node);
        if let Some(name) = self.project.only_name(all) {
            return Some(name.clone());
        }
        let (Kind::NamedType { segments, .. } | Kind::Path { segments, .. }) = file.tree.kind(node)
        else {
            return None;
        };
        // For `uuid::Uuid`, an `a` with a `uuid` of its own is very unlikely. Without a
        // `Cargo.toml` we do not know if `uuid` is a package at all.
        if segments.len() > 1
            && file.packages.iter().all(Option::is_some)
            && let Some(name) = self.project.only_name(file.names.certain(node))
        {
            return Some(name.clone());
        }
        // Wherever a `Query<T>` comes from, it holds a `T`.
        let last = file.tree.text(*segments.last()?);
        let is_usual = WRAPPERS.contains(&last) || segments.len() == 1 && USUAL.contains(&last);
        let is_own = all.iter().any(|name| self.project.is_own(name));
        (is_usual && !is_own).then(|| last.to_owned())
    }

    fn all_written(&self, place: Place, types: &[NodeId]) -> Option<Vec<Type>> {
        if types.len() > self.left.get() {
            return None;
        }
        let types = types.iter().map(|&node| {
            let ty = self.written(Place { node, ..place });
            ty.unwrap_or_else(|| Type::plain(UNKNOWN))
        });
        Some(types.collect())
    }

    /// Replaces the `T` of `struct Page<T>` in a type that was written there.
    /// `args` is what is in the brackets where `Page` is used.
    fn fill_in(&self, ty: Type, definition: Place, args: &[Type]) -> Option<Type> {
        self.step()?;
        let tree = &self.project.file(definition.file).tree;
        let generics = tree.generics(definition.node);
        let is_it = |name: &Span| Some(tree.text(*name)) == ty.parameter();
        if let Some(index) = generics.iter().position(is_it) {
            let Some(arg) = args.get(index) else {
                return Some(Type::plain(UNKNOWN));
            };
            // A copy of a copy can get very large.
            self.left.set(self.left.get().checked_sub(arg.size())?);
            return Some(arg.clone());
        }
        let filled = ty
            .args
            .into_iter()
            .map(|arg| self.fill_in(arg, definition, args));
        Some(Type {
            name: ty.name,
            args: filled.collect::<Option<Vec<Type>>>()?,
        })
    }

    /// Whether a type is one of [`WRAPPERS`], and not the project's own.
    fn is_wrapper(&self, ty: &Type) -> bool {
        ty.is_one_of(WRAPPERS) && self.project.defined(&ty.name).is_empty()
    }

    /// For a case such as `Shape::Circle`, the type `Shape`.
    fn enum_of(&self, name: &str) -> Option<Type> {
        let (owner, _) = name.rsplit_once("::")?;
        let is_one = self.project.defined(owner).len() == 1;
        (is_one && !self.project.cases(name).is_empty()).then(|| Type::plain(owner))
    }

    /// For `Page::default`, the `Page`, if a `derive` writes that function.
    fn default_of(&self, name: &str) -> Option<Type> {
        let owner = name.strip_suffix("::default")?;
        let [place] = self.project.defined(owner)[..] else {
            return None;
        };
        let tree = &self.project.file(place.file).tree;
        let text = |id: NodeId| tree.text(tree.node(id).span);
        let derives = |&extra: &NodeId| match tree.kind(extra) {
            Kind::Attribute { path, .. } => {
                text(*path) == "derive" && tree.inside(extra).any(|id| text(id) == "Default")
            }
            _ => false,
        };
        // A trait or a macro can also write one, and that gives anything.
        let is_derived =
            self.project.defined(name).is_empty() && tree.extra(place.node).iter().any(derives);
        is_derived.then(|| Type::plain(owner))
    }

    /// The type of a field, if the type it is in is part of the project. `None` if
    /// it depends on a `#[cfg]`.
    fn field(&self, owner: &Type, name: &str) -> Option<Type> {
        self.field_of(owner, None, name)
    }

    /// The same for a field of `case`, if the type is an enum.
    fn field_of(&self, owner: &Type, case: Option<&str>, name: &str) -> Option<Type> {
        let [place] = self.project.defined(&owner.name)[..] else {
            return None;
        };
        let tree = &self.project.file(place.file).tree;
        let Kind::TypeDef { parts, .. } = tree.kind(place.node) else {
            return None;
        };
        let parts = match case {
            None => parts,
            Some(case) => {
                let [case] = self.project.cases(&format!("{}::{case}", owner.name))[..] else {
                    return None;
                };
                match tree.kind(case.node) {
                    Kind::Variant { parts, .. } if !tree.is_conditional(case.node) => parts,
                    _ => return None,
                }
            }
        };
        let number: Option<usize> = name.parse().ok();
        if number.is_some() && parts.iter().any(|&part| tree.is_conditional(part)) {
            return None;
        }
        let mut types = parts.iter().enumerate().filter_map(|(index, &part)| {
            let Kind::FieldDef { name: own, ty } = tree.kind(part) else {
                return None;
            };
            let is_it = match own {
                Some(own) => tree.text(*own) == name,
                None => number == Some(index),
            };
            is_it.then_some(*ty)
        });
        let ty = types.next().filter(|_| types.next().is_none())?;
        let ty = self.written(Place { node: ty, ..place })?;
        self.fill_in(ty, place, &owner.args)
    }

    /// What one of the project's own functions gives back.
    fn result(&self, names: &[String]) -> Option<Type> {
        let name = self.project.only_name(names)?;
        let [place] = self.project.defined(name)[..] else {
            return self.enum_of(name).or_else(|| self.default_of(name));
        };
        // `Id(1)` for `struct Id(u8);`
        let tree = &self.project.file(place.file).tree;
        if let Kind::TypeDef { .. } = tree.kind(place.node) {
            return Some(Type::plain(name));
        }
        self.result_of(place)
    }

    /// What `Arc::new(store)` or `Arc::clone(&store)` gives.
    fn wrapped(&self, names: &[String], arg: Place) -> Option<Type> {
        let name = self.project.only_name(names)?;
        let unknown = || Type::plain(UNKNOWN);
        match name.as_str() {
            "Some" => {
                return Some(Type {
                    name: "Option".to_owned(),
                    args: vec![self.value(arg).unwrap_or_else(unknown)],
                });
            }
            "Ok" => {
                return Some(Type {
                    name: "Result".to_owned(),
                    args: vec![self.value(arg).unwrap_or_else(unknown), unknown()],
                });
            }
            _ => {}
        }
        let (owner, function) = name.rsplit_once("::")?;
        if self.project.is_own(name) {
            return None;
        }
        match (owner.rsplit("::").next()?, function) {
            ("Arc" | "Clone" | "Rc", "clone") => self.value(arg),
            ("Arc" | "Box" | "Rc", "pin") => Some(Type {
                name: "Pin".to_owned(),
                args: vec![self.value(arg).unwrap_or_else(unknown)],
            }),
            (ty, "new")
                if matches!(ty, "Arc" | "Box" | "Pin" | "Rc")
                    || LOCKS.contains(&ty)
                    || WRAPPERS.contains(&ty) =>
            {
                let value = self.value(arg);
                Some(Type {
                    name: owner.to_owned(),
                    args: vec![value.unwrap_or_else(unknown)],
                })
            }
            _ => None,
        }
    }

    /// What `Client::new()` gives, for a type of a library. Some give a `Result`, and that has
    /// to be opened before anybody can use a method of the type.
    fn made(&self, names: &[String], args: &[NodeId], call: Place) -> Option<Type> {
        let name = self.project.only_name(names)?;
        let (owner, function) = name.rsplit_once("::")?;
        let last = owner.rsplit("::").next()?;
        let is_made = matches!(function, "default" | "new" | "with_capacity")
            && last.starts_with(char::is_uppercase)
            && !self.project.is_own(name);
        // What `Shared::new(store)` gives can have the methods of your `Store`.
        let is_harmless = |&node: &NodeId| {
            let ty = self.value(Place { node, ..call });
            ty.is_some_and(|ty| {
                let mut parts = ty.with_parts();
                parts.all(|ty| ty.is_known() && !self.project.is_own(&ty.name))
            })
        };
        let is_clear = !self.is_strict
            || std_types::stands_for_itself(last)
            || !POINTERS.contains(&last)
                && args.len() <= self.left.get()
                && args.iter().all(is_harmless);
        (is_made && is_clear).then(|| Type::plain(owner))
    }

    fn result_of(&self, function: Place) -> Option<Type> {
        let place = function;
        let tree = &self.project.file(place.file).tree;
        let Kind::Function {
            result: Some(ty), ..
        } = tree.kind(place.node)
        else {
            return None;
        };
        let ty = self.written(Place { node: *ty, ..place })?;
        self.without_generics(ty, place)
    }

    fn variable(&self, place: Place, variable: VariableId) -> Option<Type> {
        let file = self.project.file(place.file);
        let binding = file.names.created_at(variable);
        let at = |node| Place { node, ..place };
        // Go out from the variable to where its whole pattern is used.
        let mut steps_out = vec![binding];
        for around in file.tree.around(binding) {
            let whole = match file.tree.kind(around) {
                Kind::Param { ty: Some(ty), .. } | Kind::Let { ty: Some(ty), .. } => {
                    self.written(at(*ty))?
                }
                Kind::Let {
                    value: Some(value), ..
                }
                | Kind::LetCondition { value, .. } => self.value(at(*value))?,
                Kind::Arm { .. } => {
                    let outer = file.tree.node(around).parent?;
                    let Kind::Match { on, .. } = file.tree.kind(outer) else {
                        return None;
                    };
                    self.value(at(*on))?
                }
                Kind::For { over, .. } => self.each(at(*over))?,
                Kind::Param { ty: None, .. } if file.tree.is_self_name(binding) => {
                    return self.own_type(at(around));
                }
                Kind::Param { ty: None, .. } => self.closure_input(at(around))?,
                Kind::Pattern { .. } | Kind::Named { .. } => {
                    steps_out.push(around);
                    continue;
                }
                _ => return None,
            };
            return self.take_apart(file, whole, &steps_out);
        }
        None
    }

    /// The type of an input of a closure, if one of the project's own functions says
    /// so. For `each(|name| ..)`, that is the `&str` in `fn each(f: impl Fn(&str))`.
    fn closure_input(&self, param: Place) -> Option<Type> {
        /// Real functions have far fewer.
        const MAX_ARGS: usize = 100;

        let file = self.project.file(param.file);
        let tree = &file.tree;
        let closure = tree.node(param.node).parent?;
        let Kind::Closure { params, .. } = tree.kind(closure) else {
            return None;
        };
        let input = params.iter().position(|&id| id == param.node)?;
        let mut arg = closure;
        let mut call = tree.node(closure).parent?;
        while let Kind::Borrow { .. } = tree.kind(call) {
            (arg, call) = (call, tree.node(call).parent?);
        }
        let (args, has_receiver) = match tree.kind(call) {
            Kind::Call { args, .. } => (args, false),
            Kind::MethodCall { args, .. } => (args, true),
            _ => return None,
        };
        if args.len() > MAX_ARGS || args.iter().any(|&id| tree.is_conditional(id)) {
            return None;
        }
        let number = args.iter().position(|&id| id == arg)?;
        let called = self.called(Place {
            node: call,
            ..param
        });
        let Some(place) = called else {
            let Kind::MethodCall {
                receiver, method, ..
            } = tree.kind(call)
            else {
                return None;
            };
            let node = *receiver;
            let owner = self.value(Place { node, ..param })?;
            let method = tree.text(*method);
            let is_known = |ty: &&Type| self.project.defined(&ty.name).is_empty();
            let mut types = owner.with_target().take_while(is_known);
            let ty = types.find_map(|ty| std_types::closure_input(ty, method, number, input));
            return ty.filter(Type::is_known);
        };
        let tree = &self.project.file(place.file).tree;
        let Kind::Function { params, .. } = tree.kind(place.node) else {
            return None;
        };
        let has_self = tree.is_method(place.node);
        let skipped = usize::from(has_receiver && has_self);
        if has_receiver && !has_self || params.iter().any(|&id| tree.is_conditional(id)) {
            return None;
        }
        let Kind::Param { ty: Some(ty), .. } = *tree.kind(*params.get(number + skipped)?) else {
            return None;
        };
        let inputs = self.inputs_of(tree, place.node, ty)?;
        let node = *inputs.get(input)?;
        let ty = self.written(Place { node, ..place })?;
        self.without_generics(ty, place)
    }

    /// The only function of the project that a call can go to.
    fn called(&self, call: Place) -> Option<Place> {
        let file = self.project.file(call.file);
        let only = |name: &str| match self.project.defined(name) {
            [place] => Some(*place),
            _ => None,
        };
        let name = match *file.tree.kind(call.node) {
            Kind::Call { callee, .. } => file.names.globals(callee),
            Kind::MethodCall { .. } => file.names.globals(call.node),
            _ => return None,
        };
        if !name.is_empty() {
            return only(self.project.only_name(name)?);
        }
        let Kind::MethodCall {
            receiver, method, ..
        } = *file.tree.kind(call.node)
        else {
            return None;
        };
        let node = receiver;
        let ty = self.value(Place { node, ..call })?;
        let method = file.tree.text(method);
        // A type hides what it points to.
        let mut names = ty.with_target().map(|ty| format!("{}::{method}", ty.name));
        only(&names.find(|name| !self.project.defined(name).is_empty())?)
    }

    /// The inputs of something that can be called, such as `impl Fn(u8)`, `fn(u8)`, or
    /// the `F` in `fn each<F: Fn(u8)>(f: F)`.
    fn inputs_of<'t>(&self, tree: &'t Tree, function: NodeId, ty: NodeId) -> Option<&'t [NodeId]> {
        /// How much code there can be in a `where`. Real ones are far shorter.
        const MAX_NODES: usize = 1_000;

        let mut around = vec![ty];
        let mut is_bound = false;
        if let Kind::NamedType { segments, types } = tree.kind(ty)
            && let ([name], []) = (&segments[..], &types[..])
        {
            // `<F: Fn(u8)>` and `where F: Fn(u8)` both start with the `F`.
            let name = tree.text(*name);
            let is_about = |&id: &NodeId| match tree.kind(id) {
                Kind::Other {
                    name: "type_parameter" | "where_predicate",
                    children,
                } => children
                    .first()
                    .is_some_and(|&first| tree.text(tree.node(first).span) == name),
                _ => false,
            };
            let extra = tree.extra(function).iter();
            let extra = extra.flat_map(|&id| tree.inside(id)).take(MAX_NODES);
            around = extra.filter(is_about).collect();
            is_bound = true;
        }
        let mut found = Vec::new();
        let mut count = 0;
        while let Some(id) = around.pop() {
            count += 1;
            match tree.kind(id) {
                _ if count > MAX_NODES => return None,
                // `fn(A, fn(B))` has another one in it.
                Kind::Other {
                    name: "function_type",
                    children,
                } => found.push(children),
                // `F: Into<Box<dyn Fn(u8)>>` is no function itself.
                Kind::NamedType { .. } if is_bound => {}
                _ => tree.each_child(id, &mut |child| around.push(child)),
            }
        }
        let [function] = found[..] else {
            return None;
        };
        function.iter().find_map(|&id| match tree.kind(id) {
            Kind::Other {
                name: "parameters",
                children,
            } => Some(&children[..]),
            _ => None,
        })
    }

    /// Only the compiler knows what `T` is in a function with `<T>`, or in an `impl`
    /// with one.
    fn without_generics(&self, ty: Type, function: Place) -> Option<Type> {
        let ty = self.fill_in(ty, function, &[])?;
        let tree = &self.project.file(function.file).tree;
        match tree.around(function.node).next() {
            Some(node) => self.fill_in(ty, Place { node, ..function }, &[]),
            None => Some(ty),
        }
    }

    /// The type of the values that a `for` goes through.
    fn each(&self, over: Place) -> Option<Type> {
        let ty = self.value(over)?;
        // Your own `Vec` or `Data` can hold anything.
        let is_known = |ty: &&Type| self.project.defined(&ty.name).is_empty();
        let mut types = ty.with_target().take_while(is_known);
        types.find_map(std_types::item_of).filter(Type::is_known)
    }

    /// Follows a pattern from the outside in, down to one variable.
    fn take_apart(&self, file: &File, whole: Type, steps_out: &[NodeId]) -> Option<Type> {
        let mut current = whole;
        for pair in steps_out.windows(2).rev() {
            let (inner, outer) = (pair[0], pair[1]);
            current = match file.tree.kind(outer) {
                Kind::Named { name, .. } => {
                    let case = self.case_around(file, outer, &current);
                    self.field_of(&current, case, file.tree.text(*name))?
                }
                // The parts of `User { id }` are handled one step further in.
                Kind::Pattern { .. } if matches!(file.tree.kind(inner), Kind::Named { .. }) => {
                    current
                }
                Kind::Pattern { path, parts } => {
                    let index = parts.iter().position(|&part| part == inner)?;
                    let is_rest =
                        |&part: &NodeId| file.tree.text(file.tree.node(part).span) == "..";
                    if parts[..index].iter().any(is_rest) {
                        return None;
                    }
                    let Some(path) = path else {
                        current = current.part(index)?;
                        continue;
                    };
                    let name = &self.type_name(file, *path)?;
                    let is_ours = !self.project.defined(name).is_empty();
                    let case = self.case_of(name, &current);
                    // The names of one `Query` can be known to a different degree.
                    let last = name.rsplit("::").next().unwrap_or(name);
                    let is_wrapper =
                        !is_ours && self.is_wrapper(&current) && current.is_one_of(&[last]);
                    match name.as_str() {
                        "Some" | "Ok" => current.inside()?,
                        _ if case.is_some() => self.field_of(&current, case, &index.to_string())?,
                        _ if current.name != *name && !is_wrapper => return None,
                        _ if is_ours => self.field(&current, &index.to_string())?,
                        // `Path(id): Path<i64>`, which holds one value.
                        _ if parts.len() == 1 && current.args.len() == 1 => current.args.remove(0),
                        _ => return None,
                    }
                }
                _ => return None,
            };
        }
        Some(current)
    }

    /// The `Circle` of `Shape::Circle`, if `ty` is `Shape`.
    fn case_of<'n>(&self, name: &'n str, ty: &Type) -> Option<&'n str> {
        let (owner, case) = name.rsplit_once("::")?;
        (owner == ty.name && self.enum_of(name).is_some()).then_some(case)
    }

    /// The same for the pattern that a named part is in.
    fn case_around<'n>(&self, file: &'n File, part: NodeId, ty: &Type) -> Option<&'n str> {
        let Kind::Pattern {
            path: Some(path), ..
        } = file.tree.kind(file.tree.node(part).parent?)
        else {
            return None;
        };
        self.case_of(self.project.only_name(file.names.globals(*path))?, ty)
    }

    /// What `self` is in a method.
    fn own_type(&self, inside: Place) -> Option<Type> {
        let file = self.project.file(inside.file);
        file.tree.around(inside.node).find_map(|id| {
            let Kind::Impl { target, .. } = file.tree.kind(id) else {
                return None;
            };
            let name = self.project.only_name(file.names.globals(*target))?;
            let args = match file.tree.kind(*target) {
                Kind::NamedType { types, .. } => self.all_written(inside, types)?,
                _ => Vec::new(),
            };
            Some(Type {
                name: name.clone(),
                args,
            })
        })
    }
}

/// Whether an index is something like `1..2`.
fn is_range(tree: &Tree, index: NodeId) -> bool {
    matches!(tree.kind(index), Kind::Other { name: "range", .. })
}

/// What `lock()` gives, for a `Mutex` and such.
fn guard_of(owner: &Type) -> Option<Type> {
    let mut types = owner.with_target();
    let lock = types.find(|ty| ty.is_one_of(LOCKS))?;
    Some(Type {
        name: GUARD.to_owned(),
        args: lock.args.clone(),
    })
}

/// What a method such as `map_err` gives, which keeps the value of a `Result`.
fn with_other_error(owner: Type, method: &str) -> Option<Type> {
    if !owner.is_one_of(&["Option", "Result"]) {
        return None;
    }
    let error = Type {
        name: UNKNOWN_ERROR.to_owned(),
        args: Vec::new(),
    };
    let (name, error) = match method {
        "ok" => ("Option", None),
        _ => ("Result", Some(error)),
    };
    let value = owner.args.into_iter().take(1);
    Some(Type {
        name: name.to_owned(),
        args: value.chain(error).collect(),
    })
}

/// What `get()` gives, for something like `static CLIENT: OnceLock<Client>`.
fn in_cell(owner: &Type, method: &str) -> Option<Type> {
    let mut types = owner.with_target();
    let cell = types.find(|ty| ty.is_one_of(&["OnceCell", "OnceLock"]))?;
    match method {
        "get_or_init" => cell.args.first().cloned(),
        // Those give an `Option` or a `Result`.
        _ => Some(Type {
            name: "Option".to_owned(),
            args: cell.args.clone(),
        }),
    }
}

/// What a method gives that names the type inside, as in `text.parse::<u8>()`. `?` and
/// `unwrap` then open it.
fn opens(tree: &Tree, call: NodeId, method: &str, has_no_args: bool) -> Option<&'static str> {
    match method {
        "downcast" | "json" | "parse" => Some("Result"),
        "app_data" | "downcast_mut" | "downcast_ref" => Some("Option"),
        // `request.extensions().get::<User>()`
        "get" | "get_mut" | "remove" if has_no_args && is_opened(tree, call) => Some("Option"),
        _ => None,
    }
}

/// Whether the code goes on with something that only an `Option` has. Other lists of types
/// give the value itself, as in `services.get::<Db>().save()`.
fn is_opened(tree: &Tree, call: NodeId) -> bool {
    let around = tree.node(call).parent.map(|parent| tree.kind(parent));
    match around {
        Some(Kind::OrReturn { .. }) => true,
        Some(Kind::MethodCall {
            receiver, method, ..
        }) => {
            *receiver == call
                && matches!(
                    tree.text(*method),
                    "cloned"
                        | "context"
                        | "copied"
                        | "expect"
                        | "ok_or"
                        | "ok_or_else"
                        | "unwrap"
                        | "unwrap_or"
                        | "unwrap_or_default"
                        | "with_context"
                        | "wrap_err"
                        | "wrap_err_with"
                )
        }
        // `if let Some(user) = ..` and `let Some(user) = .. else`
        Some(Kind::LetCondition { pattern, .. } | Kind::Let { pattern, .. }) => {
            matches!(tree.kind(*pattern), Kind::Pattern { path: Some(_), .. })
        }
        Some(Kind::Match { on, .. }) => *on == call,
        _ => false,
    }
}
