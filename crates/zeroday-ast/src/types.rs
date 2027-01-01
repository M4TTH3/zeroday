//! Finds the type of a value.
//!
//! The compiler can work out every type. We use those that somebody wrote, such as `id: i64` or
//! `parse::<i64>()`, and what we know about the standard library, which is in
//! [`std_types`](crate::std_types). For the rest the answer is `None`.

mod chosen;
mod derived_from;
mod implicit;
mod readers;
mod wanted;

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

pub(crate) use self::chosen::Interfaces;
use self::chosen::{Choice, Chosen, Given, Inputs, MAX_BEFORE};
use crate::calls::MAX_COMPARED;
use crate::ends::{is_select, macro_name};
use crate::libraries::Call;
use crate::macro_words::is_input;
use crate::made::{Functions, Use, Value};
use crate::names::VariableId;
use crate::project::{File, Place, Project};
use crate::same::{Gives, gives};
use crate::ty::{FUTURE, LIST, POINTER, TUPLE, Type, iterator};
use crate::{Kind, Literal, NodeId, Span, Tree, std_io, std_types};
pub(crate) use implicit::{Implicit, Turned};

impl Project {
    /// The type of a value, or `None` if we cannot tell.
    ///
    /// It is also `None` for something like `Arc::new(make())`. That is an `Arc`, but its
    /// methods can be those of anything. [`Project::outer_type_of`] gives the `Arc`.
    pub fn type_of(&self, place: Place) -> Option<Type> {
        self.outer_type_of(place).filter(Type::is_clear)
    }

    /// Like [`Project::type_of`], but it also gives a type if the value can stand for another
    /// one that we do not know.
    pub fn outer_type_of(&self, place: Place) -> Option<Type> {
        self.types
            .get(place, || Search::new(self).value(place))
            .filter(Type::is_known)
    }

    /// The type of some code in a macro for one use of the macro, where `owner` is what `Self` is.
    pub(crate) fn type_with_use(&self, code: Place, owner: Type, by: Use) -> Option<Type> {
        let search = Search::new(self);
        search.made.replace(Some((owner, by)));
        search.value(code).filter(Type::is_known)
    }

    /// The type that somebody wrote down, such as the `Vec<Page>` in `fn f(all: Vec<Page>)`. After
    /// `type Pages = Vec<Page>`, it is that for `Pages` too.
    pub fn written_type(&self, ty: Place) -> Option<Type> {
        Search::new(self).written(ty).filter(Type::is_known)
    }

    /// The same for a type that is written in the definition of another one, where `args` are the
    /// types in its brackets. In `struct Page<T> { all: Vec<T> }`, a `Vec<T>` is a `Vec<User>` if
    /// `args` has a `User`.
    pub fn written_type_with(&self, ty: Place, definition: Place, args: &[Type]) -> Option<Type> {
        let search = Search::new(self);
        let ty = search.written(ty)?;
        search.fill_in(ty, definition, args).filter(Type::is_known)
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
        let ty = self.outer_type_of(place);
        let is_enough = |ty: &Type| {
            let mut all = ty.with_target();
            all.all(|ty| ty.is_known() && (!ty.is_open() || self.is_up_to_the_caller(&ty.name)))
        };
        let Some(ty) = ty.filter(|ty| is_enough(ty) || is_of_pointer(ty)) else {
            return Vec::new();
        };
        let mut names = Vec::new();
        for ty in self.with_all_targets(ty) {
            // The `T` of `fn save<T: Store>(store: T)` can be any type that is a `Store`.
            if self.is_up_to_the_caller(&ty.name) {
                let needed = self.needed_methods(call, &ty.name, method);
                if needed.is_empty() && ty.is_open() {
                    return Vec::new();
                }
                names.extend(needed);
                break;
            }
            let name = format!("{}::{method}", ty.name);
            // A type hides what it points to, so the first one that has the
            // method is it. Cloning an `Rc` never clones what is in it, and the `unwrap` after
            // `lock` is not one of yours.
            let is_of_result =
                || std_types::is_unclear_guard(&ty) && std_types::is_for_a_maybe(method);
            let is_it = !self.defined(&name).is_empty() || is_of_pointer(&ty) || is_of_result();
            names.push(name);
            if is_it {
                break;
            }
            // An `impl Read + Store` has the methods of both.
            let others = ty.names().skip(1).filter(|name| self.is_trait(name));
            names.extend(others.map(|name| format!("{name}::{method}")));
        }
        names
    }

    /// The names a method may have if nobody says what the type is, but a library made the value.
    /// Many methods of a library that get something give the same type again, such as `route` and
    /// `nest` of an `axum::Router`, and `Client::builder()..build()` gives a `Client`.
    ///
    /// This is a guess, so it is only good to find more, and not to say where a call goes or
    /// that some code is safe.
    pub(crate) fn guessed_names(&self, call: Place) -> Vec<String> {
        let tree = &self.file(call.file).tree;
        let Kind::MethodCall {
            receiver, method, ..
        } = *tree.kind(call.node)
        else {
            return Vec::new();
        };
        let mut search = Search::new(self);
        search.can_guess = true;
        let ty = search.value(Place {
            node: receiver,
            ..call
        });
        let Some(ty) = ty.filter(|ty| search.is_of_library(ty)) else {
            return Vec::new();
        };
        let method = tree.text(method);
        // What `Client::builder()` gives can be a `ClientBuilder`, or still a `Client`.
        let built = ty.name.strip_suffix(BUILDER);
        let names = std::iter::once(ty.name.as_str()).chain(built);
        names.map(|name| format!("{name}::{method}")).collect()
    }

    /// Whether a value is surely of a type that is not from the project, also if we cannot tell
    /// which one it is. That is so for `StatusCode::OK` and `Client::connect(1)`, and not for
    /// `serde_json::from_str(text)`, which can give one of your types.
    pub(crate) fn is_from_library(&self, value: Place) -> bool {
        let mut search = Search::new(self);
        search.is_library_enough = true;
        let ty = search.value(value).filter(Type::is_clear);
        ty.is_some_and(|ty| {
            let is_of_others = |ty: &Type| ty.is_known() && !self.is_own(&ty.name);
            search.is_of_library(&ty) && ty.with_parts().all(is_of_others)
        })
    }

    /// Whether a method can be the one of the type that a call uses it on. The one in
    /// `impl Load for Vec<u8>` is not for a `Vec<User>`.
    pub(crate) fn fits_receiver(&self, call: Place, method: Place) -> Fit {
        let Kind::MethodCall { receiver, .. } = *self.file(call.file).tree.kind(call.node) else {
            return Fit::Yes;
        };
        // Most have nothing in brackets, and to find the type takes longer.
        let Some(target) = self.target_with_types(method) else {
            return Fit::Yes;
        };
        let search = Search::new(self);
        let node = receiver;
        let ty = search.value(Place { node, ..call });
        let tree = &self.file(target.file).tree;
        let last = tree.kind(target.node).name().map(|name| tree.text(name));
        let mut all = ty.iter().flat_map(Type::with_target);
        let ty = all.find(|ty| ty.name.rsplit("::").next() == last);
        ty.map_or(Fit::Maybe, |ty| search.fits(method, ty))
    }

    /// The `Vec<u8>` of the `impl Load for Vec<u8>` that a method is in. `None` if nothing is in
    /// brackets.
    fn target_with_types(&self, method: Place) -> Option<Place> {
        let tree = &self.file(method.file).tree;
        let Kind::Impl { target: node, .. } = *tree.kind(tree.node(method.node).parent?) else {
            return None;
        };
        let has_types =
            matches!(tree.kind(node), Kind::NamedType { types, .. } if !types.is_empty());
        has_types.then_some(Place { node, ..method })
    }

    /// The full name of a case in the definition of an enum, such as `my_app::Shape::Circle`.
    pub(crate) fn case_name(&self, case: Place) -> Option<String> {
        let file = self.file(case.file);
        let name = file.tree.text(file.tree.kind(case.node).name()?);
        let owner = file.names.globals(file.tree.node(case.node).parent?);
        Some(format!("{}::{name}", owner.first()?))
    }

    /// The full name of a field, such as `app::User::email` for `user.email` and where `User`
    /// has it. `None` if nobody wrote down what `user` is.
    pub(crate) fn field_name(&self, field: Place) -> Option<String> {
        let file = self.file(field.file);
        let tree = &file.tree;
        let name = tree.kind(field.node).name().map(|name| tree.text(name));
        let Kind::Field { of, .. } = *tree.kind(field.node) else {
            let around = tree.node(field.node).parent?;
            // The definition itself, or the `id` in `User { id: 1 }`.
            let owner = match tree.kind(around) {
                Kind::New { ty, .. } => *ty,
                Kind::Pattern { path, .. } => (*path)?,
                Kind::Variant { parts, .. } => {
                    let node = around;
                    let case = self.case_name(Place { node, ..field })?;
                    return Some(match name {
                        Some(name) => format!("{case}::{name}"),
                        None => format!("{case}::{}", number_of(parts, field.node)?),
                    });
                }
                Kind::TypeDef { parts, .. } if name.is_none() => {
                    let owner = file.names.globals(around).first()?;
                    return Some(format!("{owner}::{}", number_of(parts, field.node)?));
                }
                _ => around,
            };
            let name = name?;
            // `Person { id: 1 }` after `type Person = User` is a `User` too.
            let search = Search::new(self);
            let ty = search.written(Place {
                node: owner,
                ..field
            });
            let owner = match &ty {
                Some(ty) if matches!(tree.kind(owner), Kind::NamedType { .. }) => &ty.name,
                _ => file.names.globals(owner).first()?,
            };
            return Some(format!("{owner}::{name}"));
        };
        let name = name?;
        let has_it = |ty: &Type| {
            self.defined(&ty.name).iter().any(|at| {
                let tree = &self.file(at.file).tree;
                let Kind::TypeDef { parts, .. } = tree.kind(at.node) else {
                    return false;
                };
                let is_it = |&part: &NodeId| {
                    let own = tree.kind(part).name().map(|own| tree.text(own));
                    let part = Place { node: part, ..*at };
                    own.is_some_and(|own| match is_input(own) {
                        true => self.made().has_name(part, &format!("{}::{name}", ty.name)),
                        false => own == name,
                    })
                };
                let number: Option<usize> = name.parse().ok();
                number.is_some_and(|number| number < parts.len()) || parts.iter().any(is_it)
            })
        };
        let ty = self.type_of(Place { node: of, ..field })?;
        let mut all = self.with_all_targets(ty).peekable();
        while let Some(ty) = all.next() {
            // What an own `Deref` leads to has the field, if the type does not have it.
            let is_from_library = all.peek().is_none() && !self.is_own(&ty.name);
            // A single word is a type that nobody knows, as after `use lib::*`.
            let has_name = ty.name.contains("::") && !ty.name.starts_with(['(', '<']);
            if has_it(&ty) || is_from_library && has_name {
                return Some(format!("{}::{name}", ty.name));
            }
        }
        None
    }

    /// This type and what it points to, also through a `Deref` of the project.
    pub(crate) fn with_all_targets(&self, ty: Type) -> impl Iterator<Item = Type> {
        /// A type can lead back to itself.
        const MAX: usize = 10;

        let next = |ty: &Type| {
            ty.with_target()
                .nth(1)
                .cloned()
                .or_else(|| self.target_of(ty))
        };
        let all = std::iter::successors(Some(ty), next);
        all.take_while(Type::is_known).take(MAX)
    }

    /// The `Store` for a `struct Handle` with an `impl Deref<Target = Store>`.
    fn target_of(&self, ty: &Type) -> Option<Type> {
        /// Real types have a few.
        const MAX_ARGS: usize = 50;

        let target = self.derefs.of(&ty.name)?;
        let search = Search::new(self);
        let written = search.written(target.ty)?;
        let tree = &self.file(target.ty.file).tree;
        let text = |span: Span| tree.text(span);
        // In `impl<B, A> Deref for Pair<A, B>`, the order can be another one.
        let args = match target.owner.map(|owner| tree.kind(owner)) {
            Some(Kind::NamedType { types, .. }) if types.len() <= MAX_ARGS => {
                let generics = tree.generics(target.definition).iter();
                let position = |&name: &Span| {
                    let mut types = types.iter().map(|&id| tree.node(id).span);
                    types.position(|ty| text(ty) == text(name))
                };
                let args = generics.map(|name| ty.args.get(position(name)?).cloned());
                args.map(|arg| arg.unwrap_or_else(Type::unknown)).collect()
            }
            _ => ty.args.clone(),
        };
        let definition = Place {
            node: target.definition,
            ..target.ty
        };
        search.fill_in(written, definition, &args)
    }

    /// The field that the `Deref` of a type gives, such as `store` in `&self.store`. `None` if
    /// it does something else, or if nobody can tell. The type is given by its full name.
    pub fn field_of_deref(&self, ty: &str) -> Option<&str> {
        self.derefs.of(ty)?.field.as_deref()
    }

    /// The full names that a method of a type parameter has in the traits of the project that
    /// the code asks for. A macro can write code that we cannot see, so then there are none.
    /// The type can be anything that [`Project::is_up_to_the_caller`].
    pub(crate) fn needed_methods(&self, call: Place, ty: &str, method: &str) -> Vec<String> {
        let traits = self.needed_traits(call, ty).into_iter();
        let traits = traits.filter(|name| !self.is_in_a_macro(name));
        let names = traits.map(|name| format!("{name}::{method}"));
        names
            .filter(|name| !self.defined(name).is_empty())
            .collect()
    }

    /// The methods of the project that an operator such as `a + b`, `-a` or `a[b]` can go to.
    pub(crate) fn operator_methods(&self, at: Place) -> Vec<Place> {
        let of = |node| Place { node, ..at };
        let find = || {
            let (method, on, other) = std_types::operator(&self.file(at.file).tree, at.node)?;
            let search = Search::new(self);
            let ty = search.value(of(on))?;
            // Only `a[b]` also looks at what `a` points to.
            let count = if method == "index" { usize::MAX } else { 1 };
            let mut types = ty.with_target().take(count);
            types.find_map(|ty| {
                let find = |method: &str| search.own_operators(ty, method, other.map(of));
                let mut all = find(method)?;
                match method {
                    // `a[b] = c` goes to `index_mut`, and so do many others that do not look
                    // like it.
                    "deref" | "index" => {
                        all.extend(find(&format!("{method}_mut")).unwrap_or_default());
                    }
                    // A `&Money + &Money` does not go to the `add` of `impl Add for Money`.
                    _ => all.retain(|&way| {
                        let is_borrowed = ty.is_borrowed();
                        is_borrowed.is_none_or(|is| is == self.is_for_references(way))
                    }),
                }
                Some(all)
            })
        };
        find().unwrap_or_default()
    }

    /// Whether a method is in something like `impl Add for &Money`.
    fn is_for_references(&self, method: Place) -> bool {
        let tree = &self.file(method.file).tree;
        let parent = tree.node(method.node).parent;
        matches!(parent.map(|id| tree.kind(id)), Some(Kind::Impl { target, .. })
            if tree.is_behind_reference(*target))
    }

    /// The only definition that a few names have.
    fn only_place(&self, names: &[String]) -> Option<Place> {
        match self.defined(self.only_name(names)?) {
            [place] => Some(*place),
            _ => None,
        }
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

/// Whether a method can be for a type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Fit {
    No,
    Maybe,
    Yes,
}

/// The end of the name of most types that build another one.
const BUILDER: &str = "Builder";

/// The type of a value that is written in the code.
fn literal_type(literal: &Literal, text: &str) -> Option<Type> {
    match literal {
        Literal::Text => Some(match text.as_bytes().first() {
            Some(b'b') => Type::new(LIST, vec![Type::plain("u8")]).lent(),
            Some(b'c') => Type::plain("std::ffi::CStr").lent(),
            _ => Type::plain("str").lent(),
        }),
        Literal::Bool => Some(Type::plain("bool")),
        Literal::Char if text.starts_with('b') => Some(Type::plain("u8")),
        Literal::Char => Some(Type::plain("char")),
        Literal::Number => std_types::type_of_number(text),
    }
}

/// The search for one type.
struct Search<'a> {
    project: &'a Project,
    /// How many more steps we can take.
    left: Cell<usize>,
    /// The types of calls we already know. In a long chain, each call asks for the one before
    /// it a few times.
    seen: RefCell<HashMap<Place, Option<Type>>>,
    /// Whether a method of a library gives the same type again if we do not know it. See
    /// [`Project::guessed_names`].
    can_guess: bool,
    /// Whether any type is good for a value that is surely from a library. See
    /// [`Project::is_from_library`].
    is_library_enough: bool,
    /// The calls that we look for the function of, from the outside in. See [`Search::chosen`].
    asked: RefCell<Vec<Place>>,
    /// The function of a macro that we read the type of: what `Self` is there, and who made it.
    made: RefCell<Option<(Type, Use)>>,
    /// What `Self` is in a trait, while we read the result of `<u32 as Num>::read(b)`.
    own: RefCell<Option<Type>>,
}

impl<'a> Search<'a> {
    fn new(project: &'a Project) -> Self {
        Search {
            project,
            left: Cell::new(MAX_STEPS),
            seen: RefCell::default(),
            can_guess: false,
            is_library_enough: false,
            asked: RefCell::default(),
            made: RefCell::default(),
            own: RefCell::default(),
        }
    }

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
            Kind::NamedType { .. }
            | Kind::Other {
                name: "array_type" | "tuple_type",
                ..
            } => self.written(place),
            Kind::Param { ty: Some(ty), .. }
            | Kind::Global { ty: Some(ty), .. }
            | Kind::FieldDef { ty, .. }
            | Kind::Cast { ty, .. } => self.written(at(*ty)),
            Kind::Param { pattern, .. } => match file.tree.is_self_name(*pattern) {
                true => self.self_type(place),
                false => self.closure_input(place),
            },
            Kind::Let {
                ty: Some(ty),
                value,
                ..
            } => self.declared(at(*ty), value.map(at)),
            Kind::Literal(literal) => {
                let text = file.tree.text(file.tree.node(place.node).span);
                let plain = || self.plain_number(place, std_types::is_fraction(text));
                literal_type(literal, text).or_else(plain)
            }
            Kind::Path { .. } | Kind::Binding { .. } => self.named(place),
            Kind::Other { name, .. } if *name == "metavariable" => self.named(place),
            Kind::Call { callee, args } => self.call(place, at(*callee), args),
            Kind::Macro { path, args } => self.made_by_macro(at(*path), args),
            Kind::MethodCall { receiver, .. } => self.method(place, at(*receiver)),
            // One with a `#[cfg]` may not be there at all.
            Kind::Match { arms, .. } => {
                let arms = arms.iter().filter(|&&arm| !file.tree.is_conditional(arm));
                self.same_type(arms.map(|&arm| at(arm)))
            }
            Kind::Arm { body, .. } => self.value(at(*body)),
            Kind::If {
                then,
                otherwise: Some(otherwise),
                ..
            } => self.same_type([at(*then), at(*otherwise)].into_iter()),
            Kind::Block {
                value: Some(value), ..
            } if !file.tree.is_conditional(*value) => self.value(at(*value)),
            _ => self.made_of_others(place),
        }
    }

    /// The type of something such as `&a`, `a.b` or `[a, b]`. It is a function of its own, as a
    /// long chain of variables does not need it, and each step of that takes some of the stack.
    fn made_of_others(&self, place: Place) -> Option<Type> {
        let tree = &self.project.file(place.file).tree;
        let at = |node| Place { node, ..place };
        match tree.kind(place.node) {
            Kind::Borrow { value, .. } => Some(self.value(at(*value))?.lent()),
            Kind::Unary { op, value } => self.unary(tree.text(*op), at(*value)),
            Kind::Binary { op, left, right } => self.binary(tree.text(*op), at(*left), at(*right)),
            Kind::Index { of, index } => self.index(at(*of), at(*index)),
            // For `0..list.len()`, what a `for` gets out of it.
            Kind::Other {
                name: "range",
                children,
            } => {
                let item = children.iter().find_map(|&end| self.value(at(end)));
                let item = item.unwrap_or_else(Type::unknown);
                Some(iterator(item))
            }
            Kind::List { items } => self.list(place, items),
            &Kind::Repeat { item, .. } => Some(Type::new(LIST, vec![self.item(place, &[item])])),
            Kind::Await { value } => self.awaited(at(*value)),
            Kind::Async { body } => {
                let given = self.value(at(*body)).unwrap_or_else(Type::unknown);
                Some(std_types::future(given))
            }
            Kind::New { ty, .. } => {
                let ty = self.written(at(*ty))?;
                Some(self.enum_of(&ty.name).unwrap_or(ty))
            }
            Kind::OrReturn { value } => std_types::opened(&self.tried(at(*value))?),
            Kind::Field { of, name } => {
                let owner = self.value(at(*of))?;
                let name = tree.text(*name);
                owner.with_target().find_map(|ty| match name {
                    "0" if self.is_wrapper(ty) => ty.args.first().cloned(),
                    _ if ty.name == TUPLE => ty.clone().part(name.parse().ok()?),
                    _ => std_io::of_field(ty, name).or_else(|| self.field(ty, name)),
                })
            }
            _ => None,
        }
    }

    /// The type of something that has several ways, such as a `match`. All have the same type, so
    /// one that we know is enough. What it does not say, such as the error in `Ok(1)`, another
    /// one may.
    fn same_type(&self, ways: impl Iterator<Item = Place>) -> Option<Type> {
        /// How many more to look at if one is known, but not all of it.
        const MAX_MORE: usize = 8;

        let mut found: Option<Type> = None;
        let mut more = MAX_MORE;
        for way in ways {
            let is_done = found.as_ref().is_some_and(Type::is_complete);
            if is_done || more == 0 || self.left.get() == 0 {
                break;
            }
            more -= usize::from(found.is_some());
            // Others may only leave the function.
            if let Some(ty) = self.value(way) {
                found = Some(match found {
                    Some(known) => with_holes_filled(known, ty),
                    None => ty,
                });
            }
        }
        found
    }

    /// The type of `value` in `let value: Vec<_> = list()`. The compiler fills in each `_`.
    fn declared(&self, ty: Place, value: Option<Place>) -> Option<Type> {
        let ty = self.written(ty);
        let Some(value) = value.filter(|_| !ty.as_ref().is_some_and(Type::is_complete)) else {
            return ty;
        };
        let ty = ty.unwrap_or_else(Type::unknown);
        let tree = &self.project.file(value.file).tree;
        if let Kind::MethodCall {
            receiver, method, ..
        } = *tree.kind(value.node)
            && tree.text(method) == "collect"
        {
            let node = receiver;
            return Some(self.collected(ty, Place { node, ..value }));
        }
        Some(match self.value(value) {
            Some(known) => with_holes_filled(ty, known),
            None => ty,
        })
    }

    /// What `list.collect::<Vec<_>>()` gives, if `wanted` is the `Vec<_>`.
    fn collected(&self, wanted: Type, list: Place) -> Type {
        match self.each(list) {
            Some(item) => std_types::collected(wanted, item),
            None => wanted,
        }
    }

    /// Whether an index is something like `1..2`.
    fn is_range(&self, index: Place) -> bool {
        self.value(index).as_ref().is_some_and(std_types::is_range)
    }

    /// The type of `value.await`.
    fn awaited(&self, value: Place) -> Option<Type> {
        let ty = self.value(value)?;
        if let Some(given) = std_types::joined(&ty) {
            return Some(given);
        }
        if let Some(given) = ty.awaited() {
            return Some(given.clone()).filter(Type::is_known);
        }
        if let Some(given) = self.output_of(&ty) {
            return Some(given);
        }
        // Nobody says that a function of a library is `async`, but then this one is. One of
        // yours can be `async` because of a macro. Another type can turn into any future.
        let kind = self.project.file(value.file).tree.kind(value.node);
        let is_call = matches!(kind, Kind::Call { .. } | Kind::MethodCall { .. });
        let is_it = is_call && (std_types::is_maybe(&ty) || self.called(value).is_none());
        is_it.then_some(ty)
    }

    /// The type of a variable or a constant.
    fn named(&self, place: Place) -> Option<Type> {
        let File { names, tree, .. } = self.project.file(place.file);
        let Some(variable) = names.variable(place.node) else {
            let text = tree.text(tree.node(place.node).span);
            return match is_input(text) {
                true => self.of_input(place, text),
                false => self.global(place),
            };
        };
        let ty = self.variable(place, variable)?;
        let mut others = names.each_version(variable);
        let is_same = |other| self.variable(place, other).as_ref() == Some(&ty);
        others.all(is_same).then_some(ty)
    }

    /// The type of the `$x` in a macro, if every call gives the same.
    fn of_input(&self, place: Place, name: &str) -> Option<Type> {
        /// Most macros that get something with one type are short and have few calls.
        const MAX_CALLS: usize = 16;

        let (values, is_all) = self.project.made().values(self.project, place, name);
        let (first, others) = values.split_first()?;
        if !is_all || values.len() > MAX_CALLS {
            return None;
        }
        let of = |value: &Value| self.value(value.code?);
        let ty = of(first)?;
        let is_same = |value| of(value).as_ref() == Some(&ty);
        others.iter().all(is_same).then_some(ty)
    }

    /// The type of `of[index]`.
    fn index(&self, of: Place, index: Place) -> Option<Type> {
        let owner = self.value(of)?;
        let mut types = owner.with_target();
        let own = types.find_map(|ty| self.own_operator(ty, "index", Some(index)));
        if let Some(given) = own {
            return Some(given?.pointed());
        }
        let is_range = self.is_range(index);
        let mut types = self.std_targets(&owner);
        types.find_map(|ty| std_types::at_index(ty, is_range).filter(Type::is_known))
    }

    /// The type of a number such as `1`, `0.5` or `0.5 + 1.0`, by the code around it.
    fn plain_number(&self, number: Place, mut is_fraction: bool) -> Option<Type> {
        let tree = &self.project.file(number.file).tree;
        let mut inner = number.node;
        for around in tree.around(number.node) {
            // An `f32` that it meets later makes it one too, as with `total += x`.
            let fraction = || is_fraction.then(|| Type::plain("f64").open());
            match *tree.kind(around) {
                Kind::Unary { .. } => {}
                // It is what the other side is.
                Kind::Binary { op, left, right } if !matches!(tree.text(op), "<<" | ">>") => {
                    let node = if left == inner { right } else { left };
                    if !std_types::is_plain_number(tree, node) {
                        let other = self.value(Place { node, ..number })?;
                        let is_float = other.is_one_of(&["f32", "f64"]);
                        let fits = std_types::is_number(&other) && (is_float || !is_fraction);
                        return fits.then(|| other.owned());
                    }
                    is_fraction |= std_types::is_plain_fraction(tree, node);
                    if std_types::binary_operator(tree.text(op)).is_none() {
                        // Nothing after `0.5 < 1.0` can make them an `f32`.
                        return is_fraction.then(|| Type::plain("f64"));
                    }
                    self.step()?;
                }
                Kind::Let { ty: Some(node), .. } => {
                    let ty = self.written(Place { node, ..number });
                    return ty.filter(std_types::is_number);
                }
                Kind::Let { ty: None, .. } | Kind::Cast { .. } => return fraction(),
                // The function, list or field that gets it can want an `f32`.
                _ => return None,
            }
            inner = around;
        }
        None
    }

    fn unary(&self, op: &str, value: Place) -> Option<Type> {
        let ty = self.value(value)?;
        if op == "*" && ty.is_borrowed() == Some(true) {
            return Some(ty.pointed());
        }
        if (std_types::is_pointer(&ty) || ty.name == POINTER) && op == "*" {
            return ty.args.into_iter().next().filter(Type::is_known);
        }
        let method = std_types::unary_operator(op)?;
        match self.own_operator(&ty, method, None) {
            Some(given) if op == "*" => given.map(Type::pointed),
            Some(given) => given.map(Type::owned),
            None if op == "*" => Some(std_types::deref_of(ty)),
            // For another type, this can give anything.
            None => Some(ty)
                .filter(|ty| ty.name == "bool" || std_types::is_number(ty))
                .map(Type::owned),
        }
    }

    fn binary(&self, op: &str, left: Place, right: Place) -> Option<Type> {
        let Some(method) = std_types::binary_operator(op) else {
            // All others compare something.
            return Some(Type::plain("bool"));
        };
        let tree = &self.project.file(right.file).tree;
        let is_plain = |side: Place| std_types::is_plain_number(tree, side.node);
        let is_shift = matches!(op, "<<" | ">>" | "<<=" | ">>=");
        if is_plain(left) && is_plain(right) && !is_shift {
            // In `0.1 + 0.2`, no side says what it is.
            let node = tree.node(left.node).parent?;
            let is_fraction = std_types::is_plain_fraction(tree, node);
            return self.plain_number(Place { node, ..left }, is_fraction);
        }
        if is_plain(left) {
            // In `2 * size`, only the right side says what it is.
            let other = self.value(right).filter(|_| !is_shift);
            return other.filter(std_types::is_number).map(Type::owned);
        }
        let ty = self.value(left)?;
        if let Some(given) = self.own_operator(&ty, method, Some(right)) {
            return given;
        }
        let ty = ty.owned();
        if ty.name == "String" {
            return Some(ty);
        }
        if !std_types::is_number(&ty) {
            return None;
        }
        if is_plain(right) {
            return Some(ty);
        }
        match self.value(right) {
            // After `let half = 0.5`, the other side says what both are.
            Some(other) if ty.is_open() && other.is_one_of(&["f32", "f64"]) => Some(other.owned()),
            // `2_u32 * duration` is no number.
            Some(other) => std_types::is_number(&other).then_some(ty),
            None => Some(ty.open()),
        }
    }

    /// What an operator gives if the project says what it does, as with `impl Add for Money`.
    /// `None` if it does not, and `Some(None)` if we cannot tell what comes out.
    fn own_operator(&self, on: &Type, method: &str, other: Option<Place>) -> Option<Option<Type>> {
        let mut ways = self.own_operators(on, method, other)?.into_iter();
        let first = ways.next().and_then(|way| self.result_of(way, Some(on)));
        let is_same = |way| self.result_of(way, Some(on)) == first;
        Some(first.clone().filter(|_| ways.all(is_same)))
    }

    /// The methods of the project that an operator can go to. `None` if it has none for this type.
    fn own_operators(&self, on: &Type, method: &str, other: Option<Place>) -> Option<Vec<Place>> {
        /// Nobody writes so many without a macro.
        const MAX_WAYS: usize = 16;

        let ways = self.project.defined(&format!("{}::{method}", on.name));
        if ways.is_empty() {
            return None;
        }
        let is_number = other.is_some_and(|Place { file, node }| {
            std_types::is_plain_number(&self.project.file(file).tree, node)
        });
        let known = other.filter(|_| !is_number);
        let known = known.and_then(|other| self.value(other));
        // For `2_u32 * make()`, it is more likely that nobody added something to the `u32`.
        if other.is_some() && known.is_none() && self.is_of_others(on) {
            return None;
        }
        // There can be one for `Money + Money` and one for `Money + u8`.
        let fits = |&way: &Place| {
            let tree = &self.project.file(way.file).tree;
            let Kind::Function { params, .. } = tree.kind(way.node) else {
                return false;
            };
            let input = params.get(1);
            let input = input.and_then(|&node| self.value(Place { node, ..way }));
            input.is_none_or(|input| match &known {
                _ if input.parameter().is_some() => true,
                Some(known) if std_types::is_range(known) => std_types::is_range(&input),
                Some(known) => input == *known,
                None => !is_number || std_types::is_number(&input),
            })
        };
        let ways = ways.iter().take(MAX_WAYS).copied();
        Some(ways.filter(fits).collect())
    }

    fn made_by_macro(&self, path: Place, args: &[NodeId]) -> Option<Type> {
        let file = self.project.file(path.file);
        let row = || {
            self.type_in_macro(Place {
                node: *args.first()?,
                ..path
            })
        };
        let full = self.project.only_name(file.names.globals(path.node));
        let libraries = self.project.libraries();
        if let Some(ty) = full.and_then(|name| libraries.type_of_macro(name, row)) {
            return Some(ty);
        }
        match macro_name(self.project, file, path.node)? {
            "format" => Some(Type::plain("String")),
            // `vec![item; 3]`, and not a list in a list as in `vec![[item; 3]]`.
            // `x = load() => x` looks like an `if` to us.
            "select" | "select_biased" => {
                let branches = args.iter().map(|&branch| match *file.tree.kind(branch) {
                    Kind::If { then, .. } => Place { node: then, ..path },
                    _ => Place {
                        node: branch,
                        ..path
                    },
                });
                self.same_type(branches)
            }
            "vec" => {
                let tree = &self.project.file(path.file).tree;
                let item = args.first().and_then(|&only| tree.repeated_in_macro(only));
                let items = item.as_ref().map_or(args, std::slice::from_ref);
                Some(Type::new("Vec", vec![self.item(path, items)]))
            }
            _ => None,
        }
    }

    /// The type that somebody gives to a macro, as in `query_as!(User, "..")`. The code in there
    /// can be read as a value.
    fn type_in_macro(&self, place: Place) -> Option<Type> {
        match self.project.file(place.file).tree.kind(place.node) {
            Kind::Path { types, .. } if types.is_empty() => {
                Some(Type::plain(&self.type_name(place)?))
            }
            Kind::NamedType { .. } => self.written(place),
            _ => None,
        }
    }

    /// The type of a constant or `static`, or of something without fields such as `Shape::Dot`.
    fn global(&self, used: Place) -> Option<Type> {
        let name = &self.type_name(used)?;
        let place = match self.project.defined(name) {
            [] => {
                let known = self.enum_of(name).or_else(|| std_types::of_constant(name));
                return known.or_else(|| self.some_of_library(used, name));
            }
            [place] => *place,
            _ => return None,
        };
        match self.project.file(place.file).tree.kind(place.node) {
            Kind::Global { ty, .. } => self.written(Place {
                node: (*ty)?,
                ..place
            }),
            Kind::TypeDef { parts, .. } if parts.is_empty() => Some(Type::plain(name)),
            _ => None,
        }
    }

    /// The type of the items in `[a, b]` or `vec![a, b]`. All have the same, so one that says it
    /// is enough.
    fn item(&self, place: Place, items: &[NodeId]) -> Type {
        /// In a long list of numbers, none of them may say its type.
        const MAX_ITEMS: usize = 8;

        let mut items = items.iter().take(MAX_ITEMS);
        let ty = items.find_map(|&node| self.value(Place { node, ..place }));
        ty.unwrap_or_else(Type::unknown)
    }

    /// The type of `(a, b)` or `[a, b]`.
    fn list(&self, place: Place, items: &[NodeId]) -> Option<Type> {
        let tree = &self.project.file(place.file).tree;
        if tree.text(tree.node(place.node).span).starts_with('[') {
            return Some(Type::new(LIST, vec![self.item(place, items)]));
        }
        if items.len() > self.left.get() {
            return None;
        }
        let items = items.iter().map(|&node| {
            let ty = self.value(Place { node, ..place });
            ty.unwrap_or_else(Type::unknown)
        });
        Some(Type::new(TUPLE, items.collect()))
    }

    /// The type that a call of a function gives.
    fn call(&self, call: Place, callee: Place, args: &[NodeId]) -> Option<Type> {
        let file = self.project.file(call.file);
        if let Some(ty) = self.result(call, file.names.globals(callee.node)) {
            return Some(ty);
        }
        let name = &self.type_name(callee)?;
        let arg = match *args {
            [node] => Some(Place { node, ..call }),
            _ => None,
        };
        let value = |arg| self.value(arg).unwrap_or_else(Type::unknown);
        if let Some(arg) = arg.filter(|_| std_types::is_a_case(name)) {
            return Some(std_types::of_case(name, value(arg)));
        }
        if !self.project.is_own(name) && std_types::is_made_by_its_name(name) {
            // `Json(user)` has the methods of a `Json` and of the user. A number has none of yours,
            // and `Json(1)` does not say which one it is.
            let holds = std_types::is_wrapper(&Type::plain(name));
            let is_plain = |arg: &Place| std_types::is_plain_number(&file.tree, arg.node);
            let inside = arg.filter(|arg| holds && !is_plain(arg)).map(value);
            let ty = Type::new(name, inside.into_iter().collect());
            let is_clear = holds || self.are_harmless(callee, args);
            return Some(if is_clear { ty } else { ty.open() });
        }
        let (owner, function) = name.rsplit_once("::")?;
        if self.project.is_own(name) {
            let made = self.made_by_trait(owner, function, callee);
            return made.or_else(|| self.guess_made(owner, function));
        }
        if let Some(work) = std_types::work_of(name) {
            let made = args.get(work.arg()).and_then(|&node| {
                let code = Place { node, ..call };
                match work.is_future() {
                    true => self.awaited(code),
                    false => self.given_back(code),
                }
            });
            return Some(work.gives(made.unwrap_or_else(Type::unknown)));
        }
        if let ("std::cmp", "max" | "min", &[one, other]) = (owner, function, args) {
            return self.same_of_two([one, other].map(|node| Place { node, ..call }));
        }
        let known = std_io::of_function(name)
            .or_else(|| self.read_by_function(call, name))
            .or_else(|| self.of_library_function(callee, name, args));
        if known.is_some() {
            return known;
        }
        let last = owner.rsplit("::").next()?;
        match (function, arg) {
            ("take" | "replace", _) if owner == "std::mem" => {
                let node = *args.first()?;
                Some(self.value(Place { node, ..call })?.pointed())
            }
            ("clone", Some(arg)) if matches!(last, "Arc" | "Clone" | "Rc") => {
                Some(self.value(arg)?.pointed())
            }
            ("pin", Some(arg)) if matches!(last, "Arc" | "Box" | "Rc") => {
                Some(Type::new("Pin", vec![value(arg)]))
            }
            ("new", Some(arg)) if std_types::holds_its_input(&Type::plain(owner)) => {
                Some(Type::new(owner, vec![value(arg)]))
            }
            _ => {
                let made = self.made(owner, function, callee, args);
                made.or_else(|| std_types::of_path(owner, function))
                    .or_else(|| self.guess_made(owner, function))
                    .or_else(|| {
                        let is_type = last.starts_with(char::is_uppercase);
                        let is_type = is_type && std_types::makes_its_type(function);
                        let is_it = is_type && self.are_harmless(callee, args);
                        self.some_of_library(callee, owner).filter(|_| is_it)
                    })
            }
        }
    }

    /// The same for a function of a library such as `reqwest` that we know.
    fn of_library_function(&self, callee: Place, name: &str, args: &[NodeId]) -> Option<Type> {
        let written = match self.project.file(callee.file).tree.kind(callee.node) {
            Kind::Path { types, .. } => self.all_written(callee, types).unwrap_or_default(),
            _ => Vec::new(),
        };
        let call = Call {
            types: written.len(),
            written: &|number| written.get(number).cloned(),
            first: &|| {
                let node = *args.first()?;
                self.value(Place { node, ..callee })
            },
        };
        self.project.libraries().type_of_function(name, &call)
    }

    /// The type of two values that have to be the same, as in `cmp::min(a, b)`.
    fn same_of_two(&self, both: [Place; 2]) -> Option<Type> {
        let known = |side: Place| {
            let tree = &self.project.file(side.file).tree;
            let is_plain = std_types::is_plain_number(tree, side.node);
            self.value(side).filter(|_| !is_plain)
        };
        match both.map(known) {
            [Some(one), Some(other)] if one.name != other.name => None,
            [one, other] => one.or(other),
        }
    }

    /// What the `from` of an own type gives if nobody sees the `impl`, as after a
    /// `#[derive(From)]`.
    fn made_by_trait(&self, owner: &str, function: &str, callee: Place) -> Option<Type> {
        let is_type = |at: &Place| {
            let tree = &self.project.file(at.file).tree;
            matches!(tree.kind(at.node), Kind::TypeDef { .. })
        };
        let is_it = matches!(function, "from" | "from_str" | "try_from")
            && self.project.defined(owner).iter().any(is_type);
        let ty = is_it.then(|| Type::new(owner, self.given(callee)).of_project())?;
        Some(if function == "from" {
            ty
        } else {
            std_types::can_fail(ty)
        })
    }

    /// What a function such as `Client::connect` may give, if nobody knows it.
    fn guess_made(&self, owner: &str, function: &str) -> Option<Type> {
        let last = owner.rsplit("::").next()?;
        let is_type =
            last.starts_with(char::is_uppercase) && !std_types::is_trait_that_makes(owner);
        if !self.can_guess || !is_type {
            return None;
        }
        // For a type of the project, a macro can write the builder.
        let ty = match function {
            "builder" => Type::plain(&format!("{owner}{BUILDER}")),
            _ => Type::plain(owner),
        };
        Some(ty).filter(|ty| self.is_of_library(ty))
    }

    /// Any type of a library, for a value or a function with this path that the library has. With
    /// `Shared::<Store>::EMPTY` it can stand for one of yours.
    fn some_of_library(&self, path: Place, name: &str) -> Option<Type> {
        let kind = self.project.file(path.file).tree.kind(path.node);
        let is_plain = matches!(kind, Kind::Path { types, .. } if types.is_empty());
        if !self.is_library_enough || !is_plain {
            return None;
        }
        Some(Type::plain(name))
            .filter(|ty| self.is_of_library(ty) && !self.project.can_be_own(name))
    }

    /// What a method may give, if nobody knows it.
    fn guess_method(&self, owner: Option<Type>, method: &str, has_args: bool) -> Option<Type> {
        let owner = owner.filter(|ty| self.can_guess && self.is_of_library(ty))?;
        if method == "build" {
            let built = owner.name.strip_suffix(BUILDER).map(Type::plain);
            return Some(built.unwrap_or(owner));
        }
        // One without inputs is often like `response.headers()`, which gives a part.
        let gives_other = ["as_", "get", "into_", "is_", "to_"];
        let is_other = gives_other.iter().any(|start| method.starts_with(start));
        (has_args && !is_other).then(|| owner.owned())
    }

    /// Whether a type is one of a library that we know nothing about.
    fn is_of_library(&self, ty: &Type) -> bool {
        ty.name.contains("::")
            && !ty.name.starts_with(['(', '<'])
            && self.is_of_others(ty)
            && !std_types::stands_for_itself(ty)
            && !std_types::is_pointer(ty)
            && !std_types::is_wrapper(ty)
    }

    /// What a function such as `Client::new` gives, for a type of a library.
    fn made(&self, owner: &str, function: &str, callee: Place, args: &[NodeId]) -> Option<Type> {
        let mut ty = std_types::made(owner, function)?;
        if ty.name == owner {
            ty.args = self.given(callee);
            if let (true, "from" | "from_iter", &[one]) = (ty.args.is_empty(), function, args)
                && let Some(item) = self.each(Place {
                    node: one,
                    ..callee
                })
            {
                ty = std_types::with_items(ty, item);
            }
        }
        let is_clear = std_types::stands_for_itself(&ty)
            || !std_types::is_pointer(&ty) && self.are_harmless(callee, args);
        Some(if is_clear { ty } else { ty.open() })
    }

    /// Whether nothing of the project is in what a function gets. What `Shared::new(store)` gives
    /// can have the methods of your `Store`.
    fn are_harmless(&self, callee: Place, args: &[NodeId]) -> bool {
        let tree = &self.project.file(callee.file).tree;
        let is_harmless = |&node: &NodeId| {
            let ty = self.value(Place { node, ..callee });
            ty.map_or(std_types::is_plain_number(tree, node), |ty| {
                let mut parts = ty.with_parts();
                parts.all(|ty| ty.is_clear() && !self.project.is_own(&ty.name))
            })
        };
        args.len() <= self.left.get() && args.iter().all(is_harmless)
    }

    /// Whether only libraries have a say in the error of some code, as with `lib::get(1).send()`.
    fn has_error_of_library(&self, code: Place) -> bool {
        let file = self.project.file(code.file);
        let on = |node| Place { node, ..code };
        let mut node = code.node;
        loop {
            node = match file.tree.kind(node) {
                Kind::Await { value } => *value,
                Kind::MethodCall {
                    receiver,
                    method,
                    args,
                    ..
                } if !std_types::has_error_of_result(file.tree.text(*method))
                    && self.called(on(node)).is_none()
                    && self.are_harmless(code, args) =>
                {
                    *receiver
                }
                Kind::Call { callee, args } => {
                    let names = file.names.globals(*callee);
                    let can_be_own = |name: &String| {
                        let last = name.rsplit("::").next().unwrap_or(name);
                        self.project.can_be_own(name) || std_types::has_error_of_result(last)
                    };
                    let is_own = names.is_empty() || names.iter().any(can_be_own);
                    return !is_own && self.are_harmless(code, args);
                }
                Kind::Path { .. } => {
                    let is_known = |ty: Type| ty.with_parts().all(|ty| ty.parameter().is_none());
                    let is_plain = self.value(on(node)).is_some_and(is_known);
                    return is_plain && self.are_harmless(code, &[node]);
                }
                _ => return false,
            }
        }
    }

    /// The types that somebody gives to a type, as in `Vec::<u8>::new()`.
    fn given(&self, callee: Place) -> Vec<Type> {
        let tree = &self.project.file(callee.file).tree;
        match tree.kind(callee.node) {
            // The ones in `Vec::from_iter::<I>(..)` are for the function.
            Kind::Path { types, .. } if !tree.text(tree.node(callee.node).span).ends_with('>') => {
                self.all_written(callee, types).unwrap_or_default()
            }
            _ => Vec::new(),
        }
    }

    /// The type of a value that is used as an `Option` or a `Result`. For libraries we take it
    /// that `Regex::new(text)` gives a `Regex`. If somebody opens it, it was a `Result`.
    fn tried(&self, place: Place) -> Option<Type> {
        let ty = self.value(place)?;
        let tree = &self.project.file(place.file).tree;
        let node = match *tree.kind(place.node) {
            Kind::Await { value } => value,
            _ => place.node,
        };
        let is_call = match tree.kind(node) {
            Kind::Call { .. } => true,
            Kind::MethodCall { .. } => self.can_guess && self.is_of_library(&ty),
            _ => false,
        };
        let is_made = is_call
            && !std_types::is_maybe(&ty)
            && self.called(Place { node, ..place }).is_none()
            && self.is_of_others(&ty);
        Some(if is_made { std_types::can_fail(ty) } else { ty })
    }

    /// The type that a method gives.
    fn method(&self, call: Place, receiver: Place) -> Option<Type> {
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
        let method = file.tree.text(*method);
        if let Some(ty) = self.result(call, file.names.globals(call.node)) {
            return Some(ty);
        }
        let owner = match std_types::is_for_a_maybe(method) {
            true => self.tried(receiver),
            false => self.value(receiver),
        };
        let mut is_std = true;
        // A type hides what it points to, so the first one that has the method is it.
        for ty in owner.iter().flat_map(Type::with_target) {
            if self.project.is_up_to_the_caller(&ty.name) {
                let needed = self.project.needed_methods(call, &ty.name, method);
                if !needed.is_empty() {
                    return self.result_of(self.project.only_place(&needed)?, None);
                }
                let traits = self.project.needed_traits(call, &ty.name);
                let given = |name: &String| std_io::of_trait(name, ty, method);
                if let Some(ty) = traits.iter().find_map(given) {
                    return Some(ty);
                }
            }
            let own = self.project.defined(&format!("{}::{method}", ty.name));
            let own = own.iter().filter(|&&way| self.fits(way, ty) != Fit::No);
            let own: Vec<Place> = own.copied().take(MAX_COMPARED + 1).collect();
            if own.len() > MAX_COMPARED {
                return None;
            }
            if let Some(ty) = self.given_by_each(&own, true) {
                return Some(ty);
            }
            let own = self.chosen(call, &own);
            if !own.is_only_a_guess() {
                return self.result_of_all(&own.ways, Some(ty));
            }
            if let Some(made) = self.project.made().methods(&ty.name, method) {
                return self.result_of_made(made, ty);
            }
            is_std &= self.is_of_others(ty);
            if is_std && let Some(ty) = self.std_method(call, ty, method, args) {
                return Some(ty).filter(Type::is_known);
            }
        }
        let of_added = |on: &Type| self.added_method(call, on, method, args);
        if let Some(ty) = owner.as_ref().and_then(of_added) {
            return Some(ty).filter(Type::is_known);
        }
        if let Some(ty) = self.read_by_library(call, owner.as_ref(), (method, types, args)) {
            return Some(ty);
        }
        if let [node] = types[..] {
            let ty = self.written(Place { node, ..call });
            match opens(&file.tree, call.node, method, args.is_empty()) {
                Some(outside) => return Some(Type::new(outside, vec![ty?])),
                None if method == "collect" => return Some(self.collected(ty?, receiver)),
                None if matches!(method, "product" | "sum") => return ty,
                None => {}
            }
        }
        if method == "clone" {
            // Nobody can clone what a lock gives. So it is the one of the value in there.
            let owner = owner?;
            let owner = owner.with_target().find(|ty| !std_types::is_guard(ty));
            let owner = owner?.clone();
            // Of a `&Row` without a `Clone`, it only clones the reference.
            return match owner.is_borrowed() == Some(true) && self.has_no_clone(&owner) {
                true => Some(owner),
                false => Some(owner.pointed()),
            };
        }
        let of_own_iterator = || {
            let iterator = self.as_iterator(owner.as_ref()?)?;
            self.std_method(call, &iterator, method, args)
        };
        // What comes out of `driver.instrument(span)` only polls the driver.
        let of_own_future = || {
            let is_it =
                gives(method) == Some(Gives::Around) && self.own_future(owner.as_ref()?).is_some();
            owner.clone().filter(|_| is_it)
        };
        let known = std_types::of_any(method).or_else(of_own_iterator);
        let known = known.or_else(of_own_future);
        let known = known.or_else(|| self.made_for(call, method));
        known.or_else(|| self.guess_method(owner, method, !args.is_empty()))
    }

    /// Whether a method can be the one of this type, see [`Project::fits_receiver`].
    fn fits(&self, method: Place, ty: &Type) -> Fit {
        let Some(target) = self.project.target_with_types(method) else {
            return Fit::Yes;
        };
        match self.written(target) {
            Some(wanted) => self.fit_of_parts(&wanted, ty),
            None => Fit::Maybe,
        }
    }

    /// Whether what is in the brackets of two types can be the same.
    fn fit_of_parts(&self, wanted: &Type, given: &Type) -> Fit {
        // `()` is not `(u8, u8)`.
        if wanted.name == TUPLE && given.name == TUPLE && wanted.args.len() != given.args.len() {
            return Fit::No;
        }
        // A type can leave out the last ones, as the `S` of `HashMap<K, V, S>`.
        let parts = wanted.args.iter().zip(&given.args);
        let fits = parts.map(|(wanted, given)| self.fit(wanted, given)).min();
        match given.args.is_empty() && !wanted.args.is_empty() {
            true => Fit::Maybe,
            false => fits.unwrap_or(Fit::Yes),
        }
    }

    fn fit(&self, wanted: &Type, given: &Type) -> Fit {
        if wanted.parameter().is_some() {
            return Fit::Yes;
        }
        let is_unclear = |ty: &Type| !ty.is_known() || ty.is_open() || ty.parameter().is_some();
        if is_unclear(wanted) || is_unclear(given) {
            return Fit::Maybe;
        }
        // One file can write `Uuid` and another one `uuid::Uuid`.
        let last = |name: &str| name.rsplit("::").next().map(str::to_owned);
        if last(&wanted.name) == last(&given.name) {
            return self.fit_of_parts(wanted, given);
        }
        // A `Box<Db>` can turn into a `Box<dyn Store>`.
        match self.has_one_name(wanted) && self.has_one_name(given) {
            true => Fit::No,
            false => Fit::Maybe,
        }
    }

    /// Whether a type is surely another one than each type with another name. The `PgPool` of a
    /// library is only another name for its `Pool<Postgres>`. So is an own `type Clock` that has a
    /// `#[cfg]`.
    fn has_one_name(&self, ty: &Type) -> bool {
        let is_simple = ty.name.starts_with(|c: char| c.is_lowercase() || c == '(');
        match ty.name.contains("::") {
            true if ty.name.starts_with("std::") => !std_types::is_alias(&ty.name),
            true => self.is_own_type(ty),
            false => is_simple || std_types::is_usual(&ty.name, true) || self.is_own_type(ty),
        }
    }

    /// Whether this is a `struct`, `enum` or `union` of the project.
    fn is_own_type(&self, ty: &Type) -> bool {
        let is_type = |place: &Place| {
            let tree = &self.project.file(place.file).tree;
            matches!(tree.kind(place.node), Kind::TypeDef { .. })
        };
        let own = self.project.defined(&ty.name);
        !own.is_empty() && own.iter().all(is_type)
    }

    /// Whether an own type surely has no `Clone`. One that it wrote itself is a method like others.
    fn has_no_clone(&self, ty: &Type) -> bool {
        /// Attributes of the compiler, and those that only say something to a `derive`.
        const HARMLESS: &[&str] = &[
            "allow",
            "cfg",
            "deny",
            "deprecated",
            "derive",
            "doc",
            "error",
            "expect",
            "must_use",
            "non_exhaustive",
            "repr",
            "serde",
            "warn",
        ];

        let is_without = |at: &Place| {
            let tree = &self.project.file(at.file).tree;
            let is_harmless = |&id: &NodeId| match tree.kind(id) {
                Kind::Attribute { .. } => {
                    let name = tree.last_name(id);
                    name.is_some_and(|name| HARMLESS.contains(&name))
                }
                _ => true,
            };
            tree.extra(at.node).iter().all(is_harmless)
                && !tree.derives(at.node, |name| matches!(name, "Clone" | "Copy"))
                && !self.project.made().is_made(*at)
        };
        self.is_own_type(ty)
            && !self.project.is_in_a_macro(&ty.name)
            && self.project.defined(&ty.name).iter().all(is_without)
    }

    /// The `Item` of an iterator of the project, or of something that a `for` can go through.
    fn own_item(&self, ty: &Type) -> Option<Type> {
        self.own_part(ty, "Item")
    }

    /// The `User` of a type with `type Row = User;` in an `impl`, by the name `Row`.
    fn own_part(&self, ty: &Type, part: &str) -> Option<Type> {
        let [place] = self.project.defined(&format!("{}::{part}", ty.name))[..] else {
            return None;
        };
        let tree = &self.project.file(place.file).tree;
        let Kind::TypeAlias { ty: item, .. } = *tree.kind(place.node) else {
            return None;
        };
        let item = self.written(Place {
            node: item,
            ..place
        })?;
        let item = self.without_generics(item, place, Some(ty));
        item.filter(Type::is_known)
    }

    /// A type of the project that is an iterator has the methods that all of them have.
    fn as_iterator(&self, ty: &Type) -> Option<Type> {
        let mut types = ty.with_target();
        types.find_map(|ty| {
            let next = self.project.defined(&format!("{}::next", ty.name));
            let item = self.own_item(ty).filter(|_| !next.is_empty())?;
            Some(iterator(item))
        })
    }

    /// What a library file says about a method in this type or trait, for a value of the type `on`.
    fn described(
        &self,
        call: Place,
        owner: &str,
        on: &Type,
        method: &str,
        args: &[NodeId],
    ) -> Option<Type> {
        let types = match self.project.file(call.file).tree.kind(call.node) {
            Kind::MethodCall { types, .. } => &types[..],
            _ => &[],
        };
        let at = |node| Place { node, ..call };
        let known = Call {
            types: types.len(),
            written: &|number| self.written(at(*types.get(number)?)),
            first: &|| self.value(at(*args.first()?)),
        };
        let libraries = self.project.libraries();
        libraries.type_of_method(owner, on, method, &known)
    }

    /// The same for a method that a trait of a library adds to a type of Rust.
    fn added_method(&self, call: Place, on: &Type, method: &str, args: &[NodeId]) -> Option<Type> {
        let yours = self.project.libraries().your_methods(method).iter();
        yours
            .filter(|one| {
                let name = format!("{}::{method}", one.owner);
                self.project.is_surely_of_trait_on(on, call, &name)
            })
            .find_map(|one| self.described(call, one.owner, on, method, args))
    }

    /// The same for a method of the standard library.
    fn std_method(&self, call: Place, on: &Type, method: &str, args: &[NodeId]) -> Option<Type> {
        let tree = &self.project.file(call.file).tree;
        let arg = |node| Place { node, ..call };
        let is_range =
            matches!((method, args), ("get" | "get_mut", &[index]) if self.is_range(arg(index)));
        if let Some(mut ty) = std_types::of_method(on, method, is_range) {
            // The `Deref` of an own type can lead to another one of yours.
            if matches!(method, "as_deref" | "as_deref_mut")
                && let Some(inner) = on.args.first().filter(|ty| ty.is_borrowed() != Some(true))
                && let Some(target) = self.project.target_of(inner)
            {
                ty.args[0] = target.lent();
            }
            if let (&[node], true) = (args, std_types::gets_the_error(method))
                && let Some(error) = self.error_from(method, arg(node))
                && let [_, unclear] = &mut ty.args[..]
            {
                *unclear = error;
            }
            return Some(ty);
        }
        if let Some(ty) = self.described(call, &on.name, on, method, args) {
            return Some(ty);
        }
        let &[node] = args else { return None };
        let is_function = matches!(tree.kind(node), Kind::Closure { .. } | Kind::Path { .. });
        if !is_function || !std_types::uses_closure(on, method) {
            return None;
        }
        std_types::of_closure(on, method, self.given_back(arg(node))?)
    }

    /// The error that `map_err` and such make, by what they get.
    fn error_from(&self, method: &str, arg: Place) -> Option<Type> {
        match method {
            "ok_or" => self.value(arg),
            _ => self.given_back(arg),
        }
    }

    /// What a function gives that somebody passes on, as in `ids.map(|id| find(id))` or
    /// `ids.map(find)`.
    fn given_back(&self, function: Place) -> Option<Type> {
        let file = self.project.file(function.file);
        match *file.tree.kind(function.node) {
            Kind::Closure { body: node, .. } => self.value(Place { node, ..function }),
            Kind::Path { .. } => self.call(function, function, &[]),
            _ => None,
        }
    }

    /// Whether a type is not one of the project. Your own `Vec` or `Data` can do anything.
    fn is_of_others(&self, ty: &Type) -> bool {
        self.project.defined(&ty.name).is_empty()
    }

    /// A type and what it points to, as far as we can know what it does.
    fn std_targets<'t>(&self, ty: &'t Type) -> impl Iterator<Item = &'t Type> {
        ty.with_target().take_while(|ty| self.is_of_others(ty))
    }

    /// A type as somebody wrote it.
    fn written(&self, place: Place) -> Option<Type> {
        let ty = self.without_reference(place)?;
        let tree = &self.project.file(place.file).tree;
        let references = 0..tree.references_before(place.node);
        Some(references.fold(ty, |ty, _| ty.lent()))
    }

    /// The full name of a type that can be from a macro. In the macro, that is a `$name`.
    fn made_name(&self, place: Place, name: &str) -> Option<String> {
        let made = self.project.made();
        if let Some(full) = made.name_from_here(self.project, place, name) {
            return Some(full);
        }
        if !name.contains('$') {
            return Some(name.to_owned());
        }
        match made.full_names(self.project, place, &[name.to_owned()]) {
            Some(mut names) => names.pop().filter(|_| names.is_empty()),
            None => Some(name.to_owned()),
        }
    }

    /// The type that a `$ty` in a macro stands for.
    fn written_input(&self, place: Place, name: &str) -> Option<Type> {
        let made = self.project.made();
        let by = self.made.borrow();
        let value = match &*by {
            Some((_, by)) => made.value_for(self.project, place, name, by)?,
            None => match made.values(self.project, place, name) {
                ([only], true) => only,
                _ => return None,
            },
        };
        let Some(code) = value.code else {
            // Such as the `Key` in `get!(key -> Key)`, which is no code by itself.
            let full = made.name_from_here(self.project, value.by.call, &value.text);
            let is_usual = std_types::is_usual(&value.text, true);
            let name = full.or_else(|| is_usual.then(|| value.text.clone()));
            return name.map(|name| Type::plain(&name));
        };
        drop(by);
        // It is not in the macro.
        let outer = self.made.take();
        let ty = self.type_in_call(code);
        self.made.replace(outer);
        ty
    }

    /// The type that somebody gives to a macro. The code in a call is often read as a value, and
    /// then a `[User; 3]` is a list.
    fn type_in_call(&self, code: Place) -> Option<Type> {
        self.step()?;
        let at = |node: NodeId| Place { node, ..code };
        let of_all = |items: &[NodeId]| {
            let types = items.iter().map(|&item| self.type_in_call(at(item)));
            types.collect::<Option<Vec<Type>>>()
        };
        match self.project.file(code.file).tree.kind(code.node) {
            Kind::Path { types, .. } => {
                let args = self.all_written(code, types)?;
                self.type_name(code).map(|name| Type::new(name, args))
            }
            Kind::Borrow { value, .. } => self.type_in_call(at(*value)).map(Type::lent),
            Kind::List { items } => {
                let tree = &self.project.file(code.file).tree;
                let is_list = tree.text(tree.node(code.node).span).starts_with('[');
                let name = if is_list { LIST } else { TUPLE };
                Some(Type::new(name, of_all(items)?))
            }
            Kind::Repeat { item, .. } => Some(Type::new(LIST, of_all(&[*item])?)),
            _ => self.written(code),
        }
    }

    fn without_reference(&self, place: Place) -> Option<Type> {
        self.step()?;
        let file = self.project.file(place.file);
        let text = file.tree.text(file.tree.node(place.node).span);
        if is_input(text) {
            return self.written_input(place, text);
        }
        let types = match file.tree.kind(place.node) {
            Kind::NamedType { types, .. } => types,
            // A `&Store` can also be an `impl Store`.
            Kind::Other {
                name: name @ ("dyn" | "impl"),
                children,
            } => {
                let node = *children.first()?;
                let ty = self.written(Place { node, ..place })?;
                let is_clear = *name != "impl" || ty.name == FUTURE;
                return Some(if is_clear { ty } else { ty.maybe_borrowed() });
            }
            Kind::Other {
                name: "bounded_type",
                children,
            } => return self.with_several_traits(place, children),
            // The `Target = Store` in `impl Deref<Target = Store>`.
            Kind::Other {
                name: "type_binding",
                children,
            } => {
                let node = *children.last()?;
                return self.written(Place { node, ..place });
            }
            // The length in `[T; 4]` comes after the type.
            Kind::Other {
                name: "array_type",
                children,
            } => {
                let item = self.all_written(place, children.get(..1)?)?;
                return Some(Type::new(LIST, item));
            }
            Kind::Other {
                name: "pointer_type",
                children,
            } => {
                let node = *children.last()?;
                let to = self.written(Place { node, ..place });
                return Some(Type::new(POINTER, vec![to.unwrap_or_else(Type::unknown)]));
            }
            Kind::Other {
                name: "tuple_type",
                children,
            } => {
                return Some(Type::new(TUPLE, self.all_written(place, children)?));
            }
            Kind::Other {
                name: "unit_type", ..
            } => return Some(Type::new(TUPLE, Vec::new())),
            _ => return None,
        };
        if text == "Self"
            && let Some(own) = self.own_type(place)
        {
            return Some(own);
        }
        // The compiler fills in a `_`.
        let name = self.type_name(place).filter(|name| name != "_")?;
        let parameter = name
            .strip_prefix('<')
            .and_then(|name| name.strip_suffix('>'));
        if let Some(future) = parameter.and_then(|name| self.future_in_bounds(place, name)) {
            return Some(future);
        }
        let args = self.all_written(place, types)?;
        if name.rsplit("::").next() == Some("Future") && self.project.defined(&name).is_empty() {
            return Some(Type::new(FUTURE, args));
        }
        if let Some(Place { file, node }) = self.definition(place, &name)
            && let tree = &self.project.file(file).tree
            && let Kind::TypeAlias { ty, .. } = tree.kind(node)
        {
            let ty = self.written(Place { file, node: *ty })?;
            let ty = self.fill_in(ty, Place { file, node }, &args)?;
            // Nobody calls something `Users::Item`.
            let around = tree.node(node).parent.map(|parent| tree.kind(parent));
            let is_in_impl = matches!(around, Some(Kind::Impl { .. } | Kind::Interface { .. }));
            return Some(if is_in_impl { ty } else { ty.also_called(name) });
        }
        let ty = Type::new(name, args);
        let mut ty = self.project.libraries().type_behind(&ty).unwrap_or(ty);
        if !self.is_of_others(&ty) {
            ty = ty.of_project();
        }
        Some(match self.is_up_to_a_trait(place) {
            true => ty.open().maybe_borrowed(),
            false if ty.parameter().is_some() => ty.maybe_borrowed(),
            false => ty,
        })
    }

    /// The type of `impl Store + Send`, which is `Store`. One of a library, such as `Send`, only
    /// counts if there is none of the project, and one such as `Into<Id>` before the others. For
    /// `impl Store + Load`, the other is one more name of the type.
    fn with_several_traits(&self, place: Place, traits: &[NodeId]) -> Option<Type> {
        let (&first, others) = traits.split_first()?;
        let first = self.written(Place {
            node: first,
            ..place
        })?;
        let is_own = |ty: &Type| self.project.is_trait(&ty.name);
        let others = others
            .iter()
            .filter_map(|&node| self.written(Place { node, ..place }));
        let (own, others): (Vec<Type>, Vec<Type>) = others.partition(is_own);
        let mut own = own.into_iter();
        let is_unclear = first.is_borrowed().is_none();
        let main = match is_own(&first) || !is_unclear && first.name == FUTURE {
            true => first,
            false => {
                let turns = others.into_iter().find(std_types::is_turned);
                own.next().or(turns).unwrap_or(first)
            }
        };
        let ty = own.fold(main, |ty, other| ty.also_called(other.name));
        Some(if is_unclear { ty.maybe_borrowed() } else { ty })
    }

    /// Where the type is defined that a name means. `Self::Output` is about the `impl` that it is
    /// in, and the type can have an `Output` in others too.
    fn definition(&self, used: Place, name: &str) -> Option<Place> {
        let found = self.project.defined(name);
        if let [only] = found {
            return Some(*only);
        }
        let tree = &self.project.file(used.file).tree;
        let is_impl = |id: &NodeId| matches!(tree.kind(*id), Kind::Impl { .. });
        let own = tree.around(used.node).find(is_impl)?;
        let mut found = found.iter().copied();
        found.find(|at| at.file == used.file && tree.node(at.node).parent == Some(own))
    }

    /// Whether a type is one such as `T::Row`, `Self::Row` or `<T as Table>::Row`. If no `impl`
    /// says what that is, it can be anything.
    fn is_up_to_a_trait(&self, written: Place) -> bool {
        let file = self.project.file(written.file);
        let tree = &file.tree;
        let Kind::NamedType { segments, .. } = tree.kind(written.node) else {
            return false;
        };
        let is_of_parameter = || {
            let mut names = file.names.globals(written.node).iter();
            names.any(|name| name.starts_with('<'))
        };
        let is_part = matches!(&segments[..], [first, _, ..] if tree.text(*first) == "Self" || is_of_parameter());
        is_part || tree.text(tree.node(written.node).span).starts_with('<')
    }

    /// The future that the code asks for, for the `F` in `fn run<F: Future<Output = User>>(f: F)`.
    fn future_in_bounds(&self, inside: Place, parameter: &str) -> Option<Type> {
        let tree = &self.project.file(inside.file).tree;
        let needs = |node: NodeId, wanted: &str| match tree.kind(node) {
            Kind::Other { name, children } if *name == wanted => &children[..],
            _ => &[],
        };
        let bounds = tree.bounds(inside.node, parameter)?.into_iter();
        let bounds = bounds.flat_map(|bound| match tree.kind(bound) {
            Kind::Other { children, .. } => &children[..],
            _ => &[],
        });
        // The future in `F: Fn() -> impl Future` is not what `F` is.
        let mut bounds = bounds.flat_map(|&node| needs(node, "trait_bounds"));
        let is_future = |node: NodeId| {
            let name = tree.kind(node).name();
            matches!(tree.kind(node), Kind::NamedType { .. })
                && name.is_some_and(|name| tree.text(name) == "Future")
        };
        let node = *bounds.find(|&&node| is_future(node))?;
        self.written(Place { node, ..inside })
    }

    /// The full name of a type. After `use a::*` there can be several, and then we
    /// can only tell sometimes.
    fn type_name(&self, place: Place) -> Option<String> {
        let (file, node) = (self.project.file(place.file), place.node);
        let all = file.names.globals(node);
        if let Some(name) = self.project.only_name(all) {
            return self.made_name(place, name);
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
        let is_own = all.iter().any(|name| self.project.is_own(name));
        let libraries = self.project.libraries();
        let usual = |name| libraries.usual_name(name).map(str::to_owned);
        let known = |name| std_io::from_prelude(name).or_else(|| usual(name));
        if let Some(name) = all.iter().find_map(|name| known(name)) {
            return (!is_own).then_some(name);
        }
        let text = |name: &Span| file.tree.text(*name);
        let usual = match &segments[..] {
            [first, function] if std_types::is_usual(text(first), true) => {
                Some(format!("{}::{}", text(first), text(function)))
            }
            [.., last] if std_types::is_usual(text(last), segments.len() == 1) => {
                Some(text(last).to_owned())
            }
            _ => None,
        };
        usual.filter(|_| !is_own)
    }

    fn all_written(&self, place: Place, types: &[NodeId]) -> Option<Vec<Type>> {
        if types.len() > self.left.get() {
            return None;
        }
        let types = types.iter().map(|&node| {
            let place = Place { node, ..place };
            let ty = self.written(place);
            ty.unwrap_or_else(|| self.unclear(place))
        });
        Some(types.collect())
    }

    /// A type that can be several after a `use a::*`. We still know the `User` in a `Lock<User>`.
    fn unclear(&self, place: Place) -> Type {
        let mut ty = Type::unknown();
        let kind = self.project.file(place.file).tree.kind(place.node);
        if let Kind::NamedType { types, .. } = kind {
            ty.args = self.all_written(place, types).unwrap_or_default();
        }
        ty
    }

    /// Replaces the `T` of `struct Page<T>` in a type that was written there.
    /// `given` is what is in the brackets where `Page` is used.
    fn fill_in(&self, mut ty: Type, definition: Place, given: &[Type]) -> Option<Type> {
        self.step()?;
        let tree = &self.project.file(definition.file).tree;
        let generics = tree.generics(definition.node);
        let is_it = |name: &Span| Some(tree.text(*name)) == ty.parameter();
        if let Some(index) = generics.iter().position(is_it) {
            let Some(arg) = given.get(index) else {
                return Some(Type::unknown());
            };
            // A copy of a copy can get very large.
            self.left.set(self.left.get().checked_sub(arg.size())?);
            let arg = arg.clone();
            return Some(if ty.is_borrowed() == Some(true) {
                arg.lent()
            } else {
                arg
            });
        }
        // The `<T>::Row` of a function is `<K>::Row` for somebody who calls it with a `K`.
        if ty.name.starts_with('<')
            && let Some((owner, part)) = ty.name.split_once(">::")
            && let Some(index) = generics
                .iter()
                .position(|&name| tree.text(name) == &owner[1..])
        {
            let given = given.get(index);
            if let Some(ty) = given.and_then(|given| self.own_part(given, part)) {
                return Some(ty);
            }
            let given = given.and_then(Type::parameter).unwrap_or("_");
            ty.name = format!("<{given}>::{part}");
        }
        let args = std::mem::take(&mut ty.args).into_iter();
        let filled = args.map(|arg| self.fill_in(arg, definition, given));
        ty.args = filled.collect::<Option<Vec<Type>>>()?;
        Some(ty)
    }

    /// Whether a type gives away its value with `x.0`, and is not the project's own.
    fn is_wrapper(&self, ty: &Type) -> bool {
        std_types::is_wrapper(ty) && self.is_of_others(ty)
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
        // A trait or a macro can also write one, and that gives anything.
        let is_derived = self.project.defined(name).is_empty()
            && tree.derives(place.node, |name| name == "Default");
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
        let made = self.project.made();
        let by_part = |part| match made.is_made(place) {
            true => {
                let part = Place {
                    node: part,
                    ..place
                };
                made.use_with_field(self.project, part, &owner.name, name)
            }
            false => None,
        };
        let mut types = parts.iter().enumerate().filter_map(|(index, &part)| {
            let Kind::FieldDef { name: own, ty } = tree.kind(part) else {
                return None;
            };
            match own.map(|own| tree.text(own)) {
                Some(own) if is_input(own) => Some((*ty, Some(by_part(part)?))),
                Some(own) => (own == name).then(|| (*ty, by_part(part))),
                None => (number == Some(index)).then(|| (*ty, by_part(part))),
            }
        });
        let (ty, by) = types.next().filter(|_| types.next().is_none())?;
        let outer = self.made.replace(by.map(|by| (owner.clone(), by)));
        let ty = self.written(Place { node: ty, ..place });
        self.made.replace(outer);
        self.fill_in(ty?, place, &owner.args)
    }

    /// What one of the project's own functions gives back.
    fn result(&self, call: Place, names: &[String]) -> Option<Type> {
        let name = self.project.only_name(names)?;
        let ways = self.project.defined(name);
        // `Id(1)` for `struct Id(u8);`
        if let [place] = ways
            && let tree = &self.project.file(place.file).tree
            && let Kind::TypeDef { .. } = tree.kind(place.node)
        {
            return Some(Type::plain(name));
        }
        if ways.len() > MAX_COMPARED {
            return None;
        }
        let mut ways = Cow::Borrowed(ways);
        if ways.len() > 1 {
            // Another build can have another one, which gives something else.
            let is_there = |&way: &Place| self.project.can_mean(call, way);
            ways.to_mut().retain(is_there);
        }
        if let Some(own) = self.type_in_front(call) {
            let outer = self.own.replace(Some(own));
            let result = self.result_of_all(&ways, None);
            self.own.replace(outer);
            return result;
        }
        if let Some(ty) = self.given_by_each(&ways, false) {
            return Some(ty);
        }
        let chosen = self.chosen(call, &ways);
        if !chosen.is_only_a_guess() {
            return self.result_of_all(&chosen.ways, None);
        }
        // It can be the `new` that a macro makes for a type.
        let made = self.project.made();
        let full = made.name_from_here(self.project, call, name);
        let own = full.as_deref().unwrap_or(name).rsplit_once("::");
        if let Some((owner, function)) = own
            && let Some(own) = made.methods(owner, function)
        {
            return self.result_of_made(own, &Type::plain(owner));
        }
        self.enum_of(name).or_else(|| self.default_of(name))
    }

    /// The `u32` in `<u32 as Num>::read(b)`, if the function is the one in the trait. The trait
    /// only says `Self` for it.
    fn type_in_front(&self, call: Place) -> Option<Type> {
        let file = self.project.file(call.file);
        let path = file.tree.name_node(call.node);
        let node = file.tree.type_in_brackets(path)?;
        let name = self.project.only_name(file.names.globals(path))?;
        let (owner, _) = name.rsplit_once("::")?;
        self.project
            .is_trait(owner)
            .then(|| self.written(Place { node, ..call }))?
    }

    /// What a function gives that a macro makes for a type.
    fn result_of_made(&self, made: &Functions, ty: &Type) -> Option<Type> {
        let ([place], [by], false) = (&made.places[..], &made.uses[..], made.is_unsure) else {
            return None;
        };
        let outer = self.made.replace(Some((ty.clone(), by.clone())));
        let result = self.result_of(*place, Some(ty));
        self.made.replace(outer);
        result
    }

    /// What a call gives that can go to several functions, if that is always the same.
    fn result_of_all(&self, ways: &[Place], owner: Option<&Type>) -> Option<Type> {
        /// Nobody writes so many without a macro.
        const MAX_WAYS: usize = 16;

        let (&first, others) = ways
            .split_first()
            .filter(|(_, more)| more.len() < MAX_WAYS)?;
        let ty = self.result_of(first, owner)?;
        let is_same = |&way: &Place| self.result_of(way, owner).as_ref() == Some(&ty);
        others.iter().all(is_same).then_some(ty)
    }

    /// What a function gives, which is a future for an `async fn`. For a method, `owner` is what
    /// it is called on.
    fn result_of(&self, function: Place, owner: Option<&Type>) -> Option<Type> {
        let tree = &self.project.file(function.file).tree;
        let Kind::Function { result, .. } = *tree.kind(function.node) else {
            return None;
        };
        let written = |node| {
            let ty = self.written(Place { node, ..function })?;
            self.without_generics(ty, function, owner)
        };
        if !tree.marks(function.node).asynchronous {
            return written(result?);
        }
        let given = match result {
            Some(result) => written(result).unwrap_or_else(Type::unknown),
            None => Type::new(TUPLE, Vec::new()),
        };
        Some(std_types::future(given))
    }

    fn variable(&self, place: Place, variable: VariableId) -> Option<Type> {
        let file = self.project.file(place.file);
        let binding = file.names.created_at(variable);
        let at = |node| Place { node, ..place };
        // Go out from the variable to where its whole pattern is used.
        let mut steps_out = vec![binding];
        for around in file.tree.around(binding) {
            let whole = match file.tree.kind(around) {
                Kind::Param { ty: Some(ty), .. } => self.written(at(*ty))?,
                Kind::Let {
                    ty: Some(ty),
                    value,
                    ..
                } => self.declared(at(*ty), value.map(at))?,
                Kind::Let {
                    value: Some(value), ..
                }
                | Kind::LetCondition { value, .. } => match self.is_branch(at(around)) {
                    true => self.awaited(at(*value))?,
                    false => self.value(at(*value))?,
                },
                Kind::Arm { .. } => {
                    let outer = file.tree.node(around).parent?;
                    let Kind::Match { on, .. } = file.tree.kind(outer) else {
                        return None;
                    };
                    self.value(at(*on))?
                }
                Kind::For { over, .. } => self.each(at(*over))?,
                Kind::Param { ty: None, .. } if file.tree.is_self_name(binding) => {
                    return self.self_type(at(around));
                }
                Kind::Param { ty: None, .. } => self.closure_input(at(around))?,
                Kind::Pattern { .. } | Kind::Named { .. } => {
                    steps_out.push(around);
                    continue;
                }
                _ => return None,
            };
            return self.take_apart(place, whole, &steps_out);
        }
        None
    }

    /// Whether this is the `x = load()` of a branch in `select!`, which waits for `load()`.
    fn is_branch(&self, condition: Place) -> bool {
        let tree = &self.project.file(condition.file).tree;
        // In `x = load(), if is_open`, the reader puts both together.
        let is_and = |id: &NodeId| matches!(tree.kind(*id), Kind::Binary { .. });
        let mut around = tree.around(condition.node).skip_while(is_and);
        let is_if = around
            .next()
            .is_some_and(|id| matches!(tree.kind(id), Kind::If { .. }));
        let outer = around.next().filter(|_| is_if);
        outer.is_some_and(|node| is_select(self.project, Place { node, ..condition }))
    }

    /// The type of an input of a closure, if one of the project's own functions says
    /// so. For `each(|name| ..)`, that is the `&str` in `fn each(f: impl Fn(&str))`.
    fn closure_input(&self, param: Place) -> Option<Type> {
        let tree = &self.project.file(param.file).tree;
        let closure = tree.node(param.node).parent?;
        let Kind::Closure { params, .. } = tree.kind(closure) else {
            return None;
        };
        let input = params.iter().position(|&id| id == param.node)?;
        let node = closure;
        self.passed_input(Place { node, ..param }, input)
    }

    /// The same for a closure or the name of a function, as in `each(show)`.
    fn passed_input(&self, function: Place, input: usize) -> Option<Type> {
        /// Real functions have far fewer.
        const MAX_ARGS: usize = 100;

        let tree = &self.project.file(function.file).tree;
        let mut arg = function.node;
        let mut call = tree.node(arg).parent?;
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
        let called = self.called_with_all(Place {
            node: call,
            ..function
        });
        let Some(place) = called else {
            let Kind::MethodCall {
                receiver, method, ..
            } = tree.kind(call)
            else {
                return None;
            };
            let node = *receiver;
            let owner = self.value(Place { node, ..function })?;
            let method = tree.text(*method);
            let mut types = self.std_targets(&owner);
            let of_type = |ty: &Type| std_types::closure_input(ty, method, number, input);
            let ty = types.find_map(of_type).filter(Type::is_known);
            return ty.or_else(|| of_type(&self.as_iterator(&owner)?));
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
        self.without_generics(ty, place, None)
    }

    /// The functions that a call can go to, out of those with one name.
    fn chosen(&self, call: Place, ways: &[Place]) -> Chosen {
        self.chosen_from(self.choice(call, ways), call, None)
    }

    /// `wanted` is the type that the code around the call wants.
    fn chosen_from(&self, choice: Choice, call: Place, wanted: Option<Type>) -> Chosen {
        // In `f(x.into())`, the type of `x.into()` depends on which `f` it is.
        if choice.is_clear() || self.asked.borrow().contains(&call) {
            return choice.all();
        }
        if self.asked.borrow().len() > MAX_BEFORE {
            return choice.best(&Inputs::new(), wanted);
        }
        self.asked.borrow_mut().push(call);
        self.left
            .set(self.left.get().saturating_sub(choice.steps()));
        let inputs = choice.inputs().into_iter();
        let inputs = inputs.map(|number| (number, self.given_to(call, number)));
        let inputs: Inputs = inputs.collect();
        self.asked.borrow_mut().pop();
        choice.best(&inputs, wanted)
    }

    /// What a call gives for one input of a function. The call can also be the name of a function
    /// that is passed on.
    fn given_to(&self, call: Place, number: usize) -> Given {
        let tree = &self.project.file(call.file).tree;
        let at = |node| Place { node, ..call };
        let ty = match tree.kind(call.node) {
            Kind::Call { args, .. } | Kind::MethodCall { args, .. } => {
                let is_clear = !args.iter().any(|&id| tree.is_conditional(id));
                let arg = args.get(number).copied().filter(|_| is_clear);
                let ty = arg.and_then(|arg| self.value(at(arg)));
                let is_number = |arg| std_types::is_plain_number(tree, arg);
                if ty.is_none() && arg.is_some_and(is_number) {
                    return Given::Number;
                }
                ty
            }
            Kind::Path { .. } => self.passed_input(call, number),
            _ => None,
        };
        ty.map_or(Given::Unknown, Given::Known)
    }

    /// The only function of the project that a call can go to.
    fn called(&self, call: Place) -> Option<Place> {
        let ways = self.ways(call).filter(|ways| ways.len() <= MAX_COMPARED)?;
        self.chosen(call, ways).only()
    }

    /// The same if it does not matter what the call gives to the function. This is for whoever
    /// wants to know the type of that.
    fn called_with_all(&self, call: Place) -> Option<Place> {
        match *self.ways(call)? {
            [only] if self.takes_all_calls(only) => Some(only),
            _ => None,
        }
    }

    /// The functions with the name of a call, if there is only one name.
    fn ways(&self, call: Place) -> Option<&[Place]> {
        let file = self.project.file(call.file);
        let name = match *file.tree.kind(call.node) {
            Kind::Call { callee, .. } => file.names.globals(callee),
            Kind::MethodCall { .. } => file.names.globals(call.node),
            _ => return None,
        };
        if !name.is_empty() {
            return Some(self.project.defined(self.project.only_name(name)?));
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
        let name = names.find(|name| !self.project.defined(name).is_empty())?;
        Some(self.project.defined(&name))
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

    /// Only the compiler knows what `T` is in a function with `<T>`. For the `T` of an
    /// `impl<T> Page<T>`, the type that the function is called on can say it.
    fn without_generics(&self, ty: Type, function: Place, owner: Option<&Type>) -> Option<Type> {
        let ty = self.fill_in(ty, function, &[])?;
        let tree = &self.project.file(function.file).tree;
        let Some(node) = tree.around(function.node).next() else {
            return Some(ty);
        };
        let given = match (tree.kind(node), owner) {
            (Kind::Interface { .. }, Some(owner)) => owner.args.clone(),
            (Kind::Impl { target, .. }, Some(owner)) => {
                let text = |id: NodeId| tree.text(tree.node(id).span);
                let types = match tree.kind(*target) {
                    Kind::NamedType { types, .. } => &types[..],
                    _ => &[],
                };
                let given = tree.generics(node).iter().map(|name| {
                    let index = types.iter().position(|&ty| text(ty) == tree.text(*name));
                    let ty = index.and_then(|index| owner.args.get(index));
                    ty.cloned().unwrap_or_else(Type::unknown)
                });
                given.collect()
            }
            _ => Vec::new(),
        };
        self.fill_in(ty, Place { node, ..function }, &given)
    }

    /// The type of the values that a `for` goes through.
    fn each(&self, over: Place) -> Option<Type> {
        let ty = self.value(over)?;
        let mut types = self.std_targets(&ty);
        let item = types.find_map(std_types::item_of).filter(Type::is_known);
        item.or_else(|| ty.with_target().find_map(|ty| self.own_item(ty)))
    }

    /// Follows a pattern from the outside in, down to one variable.
    fn take_apart(&self, place: Place, whole: Type, steps_out: &[NodeId]) -> Option<Type> {
        let file = self.project.file(place.file);
        // `|&id|` takes the `&` away again.
        let below = |node: NodeId, ty: Type| {
            let references = 0..file.tree.references_before(node);
            references.fold(ty, |ty, _| ty.pointed())
        };
        let mut current = below(*steps_out.last()?, whole);
        for pair in steps_out.windows(2).rev() {
            let (inner, outer) = (pair[0], pair[1]);
            let is_borrowed = current.is_borrowed();
            let part = match file.tree.kind(outer) {
                Kind::Named { name, .. } => {
                    let case = self.case_around(file, outer, &current);
                    self.field_of(&current, case, file.tree.text(*name))?
                }
                // The parts of `User { id }` are handled one step further in.
                Kind::Pattern { .. } if matches!(file.tree.kind(inner), Kind::Named { .. }) => {
                    continue;
                }
                Kind::Pattern { path, parts } => {
                    let index = parts.iter().position(|&part| part == inner)?;
                    let is_rest =
                        |&part: &NodeId| file.tree.text(file.tree.node(part).span) == "..";
                    if parts[..index].iter().any(is_rest) {
                        return None;
                    }
                    let Some(path) = path else {
                        current = below(inner, current.part(index)?.out_of(is_borrowed));
                        continue;
                    };
                    let node = *path;
                    let name = &self.type_name(Place { node, ..place })?;
                    let is_ours = !self.project.defined(name).is_empty();
                    let case = self.case_of(name, &current);
                    // The names of one `Query` can be known to a different degree.
                    let last = name.rsplit("::").next().unwrap_or(name);
                    let is_wrapper =
                        !is_ours && self.is_wrapper(&current) && current.is_one_of(&[last]);
                    match name.as_str() {
                        "Some" | "Ok" => std_types::opened(&current)?,
                        "Err" => std_types::error_of(&current)?,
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
            current = below(inner, part.out_of(is_borrowed));
        }
        // `Some(ref name)`
        Some(match file.tree.is_behind_ref(steps_out[0]) {
            true => current.lent(),
            false => current,
        })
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

    /// The type of the input `self`, `mut self` or `&self`.
    fn self_type(&self, param: Place) -> Option<Type> {
        let tree = &self.project.file(param.file).tree;
        let is_borrowed = tree.text(tree.node(param.node).span).starts_with('&');
        let ty = self.own_type(param)?;
        Some(if is_borrowed { ty.lent() } else { ty.owned() })
    }

    /// Whether one of these is the name of a `type A = B;`.
    fn is_alias(&self, names: &[String]) -> bool {
        let mut places = names.iter().flat_map(|name| self.project.defined(name));
        places.any(|at| {
            let kind = self.project.file(at.file).tree.kind(at.node);
            matches!(kind, Kind::TypeAlias { .. })
        })
    }

    /// What `Self` is in a method.
    fn own_type(&self, inside: Place) -> Option<Type> {
        if let Some((ty, _)) = &*self.made.borrow() {
            return Some(ty.clone());
        }
        if let Some(ty) = &*self.own.borrow() {
            return Some(ty.clone());
        }
        let file = self.project.file(inside.file);
        let named = |node, args| {
            let name = self.project.only_name(file.names.globals(node))?;
            Some(Type::new(name, args))
        };
        file.tree.around(inside.node).find_map(|id| {
            let target = match file.tree.kind(id) {
                Kind::Impl { target, .. } => *target,
                // Here it can be any type, but it has the methods of the trait.
                Kind::Interface { .. } => return named(id, Vec::new()),
                _ => return None,
            };
            match file.tree.kind(target) {
                Kind::NamedType { types, .. } if !self.is_alias(file.names.globals(target)) => {
                    named(target, self.all_written(inside, types)?)
                }
                // Such as `[u8]`, which has no name, or a `type Short = Long<u8>;`.
                _ => self.written(Place {
                    node: target,
                    ..inside
                }),
            }
        })
    }
}

/// The number of a field without a name, as a text.
fn number_of(parts: &[NodeId], field: NodeId) -> Option<String> {
    let number = parts.iter().position(|&part| part == field)?;
    Some(number.to_string())
}

/// Fills in what is unknown in a type with what another one says, if both are the same.
fn with_holes_filled(mut ty: Type, other: Type) -> Type {
    if !ty.is_known() {
        return other;
    }
    if ty.name != other.name {
        return ty;
    }
    // `None` says less than `Some(user)`.
    if ty.is_open() && !other.is_open() {
        return with_holes_filled(other, ty);
    }
    let args = std::mem::take(&mut ty.args).into_iter();
    let mut others = other.args.into_iter();
    let filled = args.map(|arg| match others.next() {
        Some(other) => with_holes_filled(arg, other),
        None => arg,
    });
    ty.args = filled.collect();
    ty.args.extend(others);
    ty
}

/// What a method gives that names the type inside, as in `text.parse::<u8>()`. `?` and
/// `unwrap` then open it.
fn opens(tree: &Tree, call: NodeId, method: &str, has_no_args: bool) -> Option<&'static str> {
    match method {
        // `request.extensions().get::<User>()`
        "get" | "get_mut" | "remove" if has_no_args && is_opened(tree, call) => Some("Option"),
        _ => std_types::around_a_given_type(method),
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
            let method = tree.text(*method);
            *receiver == call
                && (matches!(method, "cloned" | "copied") || std_types::keeps_the_value(method))
        }
        // `if let Some(user) = ..` and `let Some(user) = .. else`
        Some(Kind::LetCondition { pattern, .. } | Kind::Let { pattern, .. }) => {
            matches!(tree.kind(*pattern), Kind::Pattern { path: Some(_), .. })
        }
        Some(Kind::Match { on, .. }) => *on == call,
        _ => false,
    }
}
