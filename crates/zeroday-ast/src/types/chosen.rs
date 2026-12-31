//! Which function a call means if there are several with one name, such as the `from` of each
//! `impl From<..> for Money`. Only the types of what the call gets say that.
//!
//! For a type of others, we do not see all of them. A `String::from(x)` is hardly ever the one of
//! an own `impl From<Id> for String`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::{Fit, Search};
use crate::calls::MAX_COMPARED;
use crate::kept::Kept;
use crate::project::{Place, Project};
use crate::ty::Type;
use crate::{Certainty, Kind, NodeId, std_methods, std_types};

/// In `b = B::try_from(a)?; c = C::try_from(b)?;`, each choice needs the one before it. Some code
/// has thousands of these, and we look at each of them.
pub(super) const MAX_BEFORE: usize = 4;

/// Traits that a type can also have because of another one, as each `From` gives an `Into`.
const COME_ALONG: &[&str] = &["Borrow", "BorrowMut", "Into", "TryInto"];

/// The functions that a call can go to.
#[derive(Debug)]
pub(crate) struct Chosen {
    pub ways: Vec<Place>,
    /// This is [`Certainty::SameName`] if the type is from others and nobody says what the call
    /// gets.
    pub certainty: Certainty,
}

impl Chosen {
    /// The function, if it is sure that the call goes there.
    pub fn only(&self) -> Option<Place> {
        match self.ways[..] {
            [only] if self.certainty == Certainty::Sure => Some(only),
            _ => None,
        }
    }

    /// Whether the call most likely goes to none of them.
    pub fn is_only_a_guess(&self) -> bool {
        self.ways.is_empty() || self.certainty == Certainty::SameName
    }
}

/// What a call gives to a function.
#[derive(Debug)]
pub(super) enum Given {
    Known(Type),
    /// A number such as `1`, which can be a `u8` as well as an `i64`.
    Number,
    Unknown,
}

/// What a call gives, for each input that the choice needs. A `self` before the `.` does not
/// count.
pub(super) type Inputs = BTreeMap<usize, Given>;

/// How well a function fits.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Fits {
    No,
    Maybe,
    /// It takes everything, as with `impl<T: Show> From<T> for Page`.
    Any,
    Yes,
}

/// An `impl` of a trait with something in brackets, such as `impl From<Id> for String`.
#[derive(Debug)]
pub(crate) struct Interface {
    /// What is in the brackets.
    args: Vec<Type>,
    /// The type that has the trait, if we know all of it.
    ty: Option<Type>,
    /// How sure it is that a call goes there if nobody says what it gets.
    unclear: Certainty,
    /// Whether each type also has the trait for itself, as `Money` always has a `From<Money>`.
    has_itself: bool,
    comes_along: bool,
    /// The inputs of the function that have something to do with the brackets.
    inputs: Vec<(usize, Option<Type>)>,
    /// What the function gives, if only that has something to do with them. An example is the
    /// `as_ref` of an `impl AsRef<Id> for User`.
    result: Option<Type>,
    /// What a call gives, if it surely goes to one of these. That is not here if it depends on
    /// more, such as on the `T` of an `impl<T>`.
    gives: Option<Type>,
}

/// The traits of the functions that a call was looked up for. One type can have a hundred `from`,
/// and each call of it asks for all of them. The other part is whether it is called as a method.
pub(crate) type Interfaces = Kept<(Place, bool), Option<Arc<Interface>>>;

impl Interface {
    /// Whether each call that names the function of the only `impl` goes there.
    fn takes_all(&self) -> bool {
        self.unclear == Certainty::Sure && !self.comes_along
    }
}

/// Some functions with one name, before we know what a call gives to them.
pub(super) struct Choice<'a> {
    search: &'a Search<'a>,
    ways: Vec<Place>,
    of: Vec<Option<Arc<Interface>>>,
    /// The `Id` in `<Money as From<Id>>::from(x)`.
    named: Vec<Given>,
}

impl Project {
    /// The functions that a call can go to, out of those with one full name. It can also be the
    /// name of a function that somebody passes on, as in `list.map(Money::from)`.
    pub(crate) fn chosen(&self, call: Place, ways: &[Place]) -> Chosen {
        let search = Search::new(self);
        let choice = search.choice(call, ways);
        let wanted = choice
            .needs_result()
            .then(|| search.wanted(call, Vec::new()));
        search.chosen_from(choice, call, wanted.flatten())
    }
}

impl Choice<'_> {
    /// Whether it does not matter what the call gives. Most have nothing in brackets, and to find
    /// the types takes longer.
    pub fn is_clear(&self) -> bool {
        let is_clear =
            |of: &Arc<Interface>| self.ways.len() == 1 && of.takes_all() && !of.has_itself;
        self.of.iter().flatten().all(is_clear)
    }

    /// How many steps of a [`Search`] it takes to compare all of them.
    pub fn steps(&self) -> usize {
        self.ways.len() / 8
    }

    /// Which inputs of the call we have to know. Most functions need the same one, and it only
    /// has to be looked up once.
    pub fn inputs(&self) -> BTreeSet<usize> {
        if !self.named.is_empty() {
            return BTreeSet::new();
        }
        let of = self.of.iter().flatten();
        let inputs = of.flat_map(|of| of.inputs.iter().map(|(number, _)| *number));
        inputs.collect()
    }

    /// Whether we have to know which type the code around the call wants.
    pub fn needs_result(&self) -> bool {
        self.named.is_empty() && self.of.iter().flatten().any(|of| of.result.is_some())
    }

    /// All of them.
    pub fn all(self) -> Chosen {
        Chosen {
            certainty: self.certainty_of(&self.ways),
            ways: self.ways,
        }
    }

    /// Those that fit best.
    pub fn best(&self, inputs: &Inputs, wanted: Option<Type>) -> Chosen {
        let wanted = wanted.map_or(Given::Unknown, Given::Known);
        let is_alone = self.ways.len() == 1;
        let fits = self.of.iter().map(|of| match of {
            None => Fits::Any,
            Some(of) if is_alone && of.unclear == Certainty::Sure => {
                match self.is_other(of, inputs, &wanted) {
                    true => Fits::No,
                    false => Fits::Yes,
                }
            }
            Some(of) => self.fits(of, inputs, &wanted),
        });
        let best = self.best_of(&fits.collect::<Vec<Fits>>());
        match best.ways.is_empty() && self.has_to_fit(inputs) {
            true => Chosen {
                ways: self.ways.clone(),
                certainty: Certainty::OneOfFew,
            },
            false => best,
        }
    }

    /// Whether the call has to go to one of these, because only the project has the trait or the
    /// type. If none of them fits, we got a type wrong.
    fn has_to_fit(&self, inputs: &Inputs) -> bool {
        self.of.iter().flatten().all(|of| {
            let is_itself = of.has_itself && takes_itself(of, inputs);
            of.unclear == Certainty::Sure && !of.comes_along && !is_itself
        })
    }

    fn best_of(&self, fits: &[Fits]) -> Chosen {
        let with = |wanted: &[Fits]| -> Vec<Place> {
            let all = self.ways.iter().zip(fits);
            let all = all.filter(|(_, fits)| wanted.contains(fits));
            all.map(|(&way, _)| way).collect()
        };
        let exact = with(&[Fits::Yes]);
        if !exact.is_empty() {
            return Chosen {
                certainty: self.certainty_of(&exact),
                ways: exact,
            };
        }
        let ways = with(&[Fits::Maybe, Fits::Any]);
        let unclear = self.of.iter().zip(fits);
        let unclear = unclear.filter(|(_, fits)| **fits == Fits::Maybe);
        let unclear = unclear.filter_map(|(of, _)| Some(of.as_ref()?.unclear));
        let certainty = match unclear.max() {
            None => self.certainty_of(&ways),
            Some(unclear) => unclear.min(Certainty::OneOfFew),
        };
        Chosen { ways, certainty }
    }

    /// If several fit, they can only be versions of one function for different builds.
    fn certainty_of(&self, ways: &[Place]) -> Certainty {
        if ways.len() < 2 {
            return Certainty::Sure;
        }
        let owner = |way: &Place| {
            let tree = &self.search.project.file(way.file).tree;
            let text = |id: NodeId| tree.signature(tree.node(id).span);
            match tree.kind(tree.node(way.node).parent?) {
                Kind::Impl {
                    target, interface, ..
                } => Some((text(*target), interface.map(text))),
                _ => None,
            }
        };
        let mut owners = ways.iter().map(owner);
        let first = owners.next();
        match owners.all(|other| Some(other) == first) {
            true => Certainty::Sure,
            false => Certainty::OneOfFew,
        }
    }

    /// Whether a call goes to a function that each type has, and not to the only own one.
    fn is_other(&self, of: &Interface, inputs: &Inputs, wanted: &Given) -> bool {
        if !self.named.is_empty() {
            return false;
        }
        match &of.result {
            Some(result) => self.search.compare(result, wanted) == Fits::No,
            None => of.has_itself && takes_itself(of, inputs),
        }
    }

    /// Whether what a call gives fits what the trait has in its brackets.
    fn fits(&self, of: &Interface, inputs: &Inputs, wanted: &Given) -> Fits {
        let search = self.search;
        if !self.named.is_empty() {
            let named = of.args.iter().zip(&self.named);
            let fits = named.map(|(arg, named)| search.compare(arg, named));
            return fits.min().unwrap_or(Fits::Maybe);
        }
        if let Some(result) = &of.result {
            return search.compare(result, wanted);
        }
        if of.has_itself && takes_itself(of, inputs) {
            return Fits::No;
        }
        let fits = of
            .inputs
            .iter()
            .map(|(number, ty)| match (ty, inputs.get(number)) {
                (Some(ty), Some(given)) => search.compare(ty, given),
                _ => Fits::Maybe,
            });
        fits.min().unwrap_or(Fits::Maybe)
    }
}

/// Whether this is a `Money::from(money)`, which nobody wrote.
fn takes_itself(of: &Interface, inputs: &Inputs) -> bool {
    match (inputs.get(&0), &of.ty) {
        (Some(Given::Known(given)), Some(ty)) => given == ty,
        _ => false,
    }
}

impl Search<'_> {
    pub(super) fn choice(&self, call: Place, ways: &[Place]) -> Choice<'_> {
        let named = self.named_trait(call);
        let ways = ways.iter();
        let ways = ways.filter(|&&way| named.is_some() || !self.is_hidden(way));
        let ways: Vec<Place> = ways.copied().collect();
        let tree = &self.project.file(call.file).tree;
        let has_receiver = matches!(tree.kind(call.node), Kind::MethodCall { .. });
        let of = |&way: &Place| self.interface_of(way, has_receiver);
        Choice {
            search: self,
            of: match ways.len() > MAX_COMPARED {
                true => Vec::new(),
                false => ways.iter().map(of).collect(),
            },
            named: named.unwrap_or_default(),
            ways,
        }
    }

    /// The `from` for a value that turns into another type, as in `x.into()` and `x?`.
    pub(super) fn chosen_for(&self, from: Option<Type>, ways: &[Place]) -> Chosen {
        let of = ways.iter().map(|&way| self.interface_of(way, false));
        let choice = Choice {
            search: self,
            ways: ways.to_vec(),
            of: of.collect(),
            named: Vec::new(),
        };
        let from = from.map_or(Given::Unknown, Given::Known);
        let inputs = Inputs::from([(0, from)]);
        // Here, nobody named the function. So the only one can also be the wrong one.
        let fits = choice.of.iter().map(|of| match of {
            Some(of) => choice.fits(of, &inputs, &Given::Unknown),
            None => Fits::Maybe,
        });
        choice.best_of(&fits.collect::<Vec<Fits>>())
    }

    /// What a call gives, if that is the same for each of the functions. Then nobody has to find
    /// out which one it is. For `x = Money::from(y)` that needs the type of `y`, which can come
    /// from a `from` too, and so on.
    pub(super) fn given_by_each(&self, ways: &[Place], has_receiver: bool) -> Option<Type> {
        if ways.len() > MAX_COMPARED {
            return None;
        }
        let mut of = ways.iter().map(|&way| self.interface_of(way, has_receiver));
        let first = of.next()??.gives.clone()?;
        let ty = of.try_fold(first, |ty, of| ty.in_common(of?.gives.as_ref()?))?;
        // Far down in a chain of these, what they have in common has to be enough.
        let is_enough = ty.is_complete() || self.asked.borrow().len() > MAX_BEFORE;
        is_enough.then_some(ty)
    }

    /// Whether each call with the name of a function goes there, if the project has no other one.
    pub(super) fn takes_all_calls(&self, way: Place) -> bool {
        let of = self.interface_of(way, false);
        !self.is_hidden(way) && of.is_none_or(|of| of.takes_all())
    }

    /// What is in the brackets of the trait in `<Money as From<Id>>::from(x)`. `None` for a call
    /// that names no trait like this.
    fn named_trait(&self, call: Place) -> Option<Vec<Given>> {
        let tree = &self.project.file(call.file).tree;
        let name = match *tree.kind(call.node) {
            Kind::Call { callee, .. } => callee,
            _ => call.node,
        };
        let Kind::Path { types, .. } = tree.kind(name) else {
            return None;
        };
        let text = tree.text(tree.node(name).span);
        // The last one is the type that has the trait.
        let (_, args) = types
            .split_last()
            .filter(|_| text.starts_with('<') && text.contains(" as "))?;
        let args = self.all_written(call, args)?.into_iter();
        Some(args.map(Given::Known).collect())
    }

    /// Whether a type of the standard library has a method itself, so that nobody gets to the one
    /// of a trait. After `impl Size for String { fn len(&self) .. }`, a `text.len()` is still the
    /// usual one.
    fn is_hidden(&self, way: Place) -> bool {
        let file = self.project.file(way.file);
        let tree = &file.tree;
        let Some(Kind::Impl {
            target,
            interface: Some(_),
            ..
        }) = tree.node(way.node).parent.map(|parent| tree.kind(parent))
        else {
            return false;
        };
        let method = tree
            .kind(way.node)
            .name()
            .map_or("", |name| tree.text(name));
        let is_it = |name: &String| {
            let is_std = name.starts_with("std::") || std_types::USUAL.contains(&name.as_str());
            is_std && std_methods::has_itself(name, method)
        };
        // A `len(self)` comes before a `len(&self)`.
        file.names.globals(*target).iter().any(is_it) && !self.comes_first(way, method)
    }

    /// Whether a method in a trait comes before the one that the type has itself. One with a
    /// `&self` comes before one with a `&mut self`, such as the `push` of a `Vec`.
    fn comes_first(&self, way: Place, name: &str) -> bool {
        let tree = &self.project.file(way.file).tree;
        let Kind::Function { params, .. } = tree.kind(way.node) else {
            return false;
        };
        match params.first().map(|&id| tree.text(tree.node(id).span)) {
            Some("self" | "mut self") => true,
            Some("&self") => std_methods::can_change_by_name(name),
            _ => false,
        }
    }

    /// The trait of a method, if it has something in brackets.
    fn interface_of(&self, way: Place, has_receiver: bool) -> Option<Arc<Interface>> {
        let tree = &self.project.file(way.file).tree;
        let around = tree.kind(tree.node(way.node).parent?);
        if !matches!(around, Kind::Impl { interface, .. } if interface.is_some()) {
            return None;
        }
        let find = || self.find_interface(way, has_receiver).map(Arc::new);
        self.project.interfaces.get((way, has_receiver), find)
    }

    fn find_interface(&self, way: Place, has_receiver: bool) -> Option<Interface> {
        let file = self.project.file(way.file);
        let tree = &file.tree;
        let Kind::Impl {
            target,
            interface: Some(interface),
            ..
        } = *tree.kind(tree.node(way.node).parent?)
        else {
            return None;
        };
        let Kind::NamedType { segments, types } = tree.kind(interface) else {
            return None;
        };
        if types.is_empty() {
            return None;
        }
        // These get their own number of steps, or the last ones of many would have no type.
        let search = Search::new(self.project);
        let args = search.all_written(way, types)?;
        let node = target;
        let ty = search.written(Place { node, ..way });
        let itself = ty.clone().filter(|ty| self.has_all_args(ty));
        let names = file.names.globals(interface);
        let is_ours = names.iter().any(|name| self.project.is_own(name));
        let name = segments.last().map_or("", |&name| tree.text(name));
        let is_own_type = ty.as_ref().is_some_and(|ty| self.project.is_own(&ty.name));
        let unclear = match () {
            _ if is_ours => Certainty::Sure,
            _ if !is_own_type => Certainty::SameName,
            _ if name == "From" && ty.as_ref().is_some_and(|ty| self.derives_from(ty)) => {
                Certainty::OneOfFew
            }
            _ => Certainty::Sure,
        };
        let inputs = search.inputs_with(way, &args, has_receiver);
        let result = search.result_with(way, &args);
        let comes_along = !is_ours && COME_ALONG.contains(&name);
        // Each `from` gives the type itself, also one that nobody wrote.
        let is_from = !is_ours && name == "From";
        let is_one = is_from || !comes_along && unclear == Certainty::Sure;
        let gives = is_one.then(|| search.result_of(way, None)).flatten();
        let mut gives = gives.filter(|ty| ty.with_parts().all(|part| part.parameter().is_none()));
        // The `try_from` that each type has can have another error.
        if let (Some(ty), false, "TryFrom") = (&mut gives, is_ours, name) {
            ty.args
                .iter_mut()
                .skip(1)
                .for_each(|error| *error = Type::unknown());
        }
        Some(Interface {
            gives,
            ty: itself,
            unclear,
            has_itself: !is_ours && matches!(name, "From" | "TryFrom"),
            comes_along,
            result: result.filter(|_| inputs.is_empty()),
            inputs,
            args,
        })
    }

    /// The inputs of a method with a type that has one of these in it. All others say nothing
    /// about the trait. A `&str` can also take a `&String`.
    fn inputs_with(
        &self,
        way: Place,
        args: &[Type],
        has_receiver: bool,
    ) -> Vec<(usize, Option<Type>)> {
        let tree = &self.project.file(way.file).tree;
        let Kind::Function { params, .. } = tree.kind(way.node) else {
            return Vec::new();
        };
        let without = usize::from(has_receiver && tree.is_method(way.node));
        let inputs = params.iter().skip(without).enumerate();
        let inputs = inputs.filter_map(|(number, &node)| {
            let Kind::Param { ty: Some(node), .. } = *tree.kind(node) else {
                return None;
            };
            let ty = self.written(Place { node, ..way });
            let is_it = ty.as_ref().is_none_or(|ty| has_one_of(ty, args));
            is_it.then_some((number, ty))
        });
        inputs.collect()
    }

    /// The same for what the method gives.
    fn result_with(&self, way: Place, args: &[Type]) -> Option<Type> {
        let tree = &self.project.file(way.file).tree;
        let Kind::Function {
            result: Some(node), ..
        } = *tree.kind(way.node)
        else {
            return None;
        };
        let result = self.written(Place { node, ..way });
        result.filter(|ty| has_one_of(ty, args))
    }

    /// Whether a macro writes a `From` for a type, as with `#[from]` in an enum of errors.
    fn derives_from(&self, ty: &Type) -> bool {
        /// Real types are far smaller.
        const MAX_NODES: usize = 5_000;

        self.project.defined(&ty.name).iter().any(|at| {
            let tree = &self.project.file(at.file).tree;
            let has_name = |id: NodeId| {
                let name = tree.kind(tree.name_node(id)).name();
                name.is_some_and(|name| matches!(tree.text(name), "from" | "From"))
            };
            let is_it =
                |id: NodeId| matches!(tree.kind(id), Kind::Attribute { .. }) && has_name(id);
            tree.derives(at.node, |name| name == "From")
                || tree.inside(at.node).take(MAX_NODES).any(is_it)
        })
    }

    /// Whether a type says what each of its parameters is. A `Page<8>` and a `Page` that leaves
    /// out a default do not.
    fn has_all_args(&self, ty: &Type) -> bool {
        self.project.defined(&ty.name).iter().all(|at| {
            let tree = &self.project.file(at.file).tree;
            ty.is_complete() && tree.generics(at.node).len() <= ty.args.len()
        })
    }

    /// Whether this is an own `type Name = ..` that can stand for something else.
    fn is_other_name(&self, ty: &Type) -> bool {
        self.project.is_own(&ty.name) && !self.is_own_type(ty)
    }

    /// Whether an input can take a value. Both have to be the same, because nothing says to the
    /// compiler that it should turn one into the other.
    fn compare(&self, input: &Type, given: &Given) -> Fits {
        if !input.is_known() {
            return Fits::Maybe;
        }
        if input.parameter().is_some() {
            return Fits::Any;
        }
        let given = match given {
            Given::Known(given) => given,
            Given::Number if std_types::is_number(input) => return Fits::Yes,
            Given::Number if self.has_one_name(input) => return Fits::No,
            Given::Number => return Fits::Maybe,
            Given::Unknown => return Fits::Maybe,
        };
        // An `impl Named` can be each type that has the trait, and a `&dyn Named` is only itself.
        let is_open = given.is_borrowed().is_none() && self.project.is_trait(&given.name);
        let is_any = is_open || std_types::is_turned(given);
        if !given.is_known() || given.is_open() || given.parameter().is_some() || is_any {
            return Fits::Maybe;
        }
        // One file can write `Uuid` and another one `uuid::Uuid`.
        let is_end = |name: &str, of: &str| {
            let before = of.strip_suffix(name);
            before.is_some_and(|before| before.is_empty() || before.ends_with("::"))
        };
        if !is_end(&input.name, &given.name) && !is_end(&given.name, &input.name) {
            // A name of a library can stand for each type but an own one.
            let is_own = self.is_own_type(input) || self.is_own_type(given);
            let is_other = is_own && !self.is_other_name(input) && !self.is_other_name(given);
            let has_one = self.has_one_name(input) && self.has_one_name(given);
            let has_one = has_one && !std_types::is_same_elsewhere(&input.name, &given.name);
            return if is_other || has_one {
                Fits::No
            } else {
                Fits::Maybe
            };
        }
        let is_borrowed = input.is_borrowed().zip(given.is_borrowed());
        match self.fit_of_parts(input, given) {
            Fit::No => Fits::No,
            _ if is_borrowed.is_some_and(|(input, given)| input != given) => Fits::No,
            Fit::Yes if input.name == given.name && given.is_clear() => Fits::Yes,
            _ => Fits::Maybe,
        }
    }
}

fn has_one_of(ty: &Type, args: &[Type]) -> bool {
    ty.with_parts().any(|part| args.contains(part))
}
