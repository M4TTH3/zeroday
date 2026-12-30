//! What a type is, such as `Option<i64>`. [`types`](crate::types) finds out which one a value has.

use crate::std_types;

/// A type such as `Option<i64>`. References are left out.
///
/// If you want to know whether something is an `Arc`, ask `code.has_type("Arc")` in a rule, and do
/// not compare the name. That is `std::sync::Arc` if the file imports it, and `Arc` if it does not.
///
/// Types that need no import have a short name, such as `Vec`, `Option`, `String` and `u8`. Some
/// have no name in Rust, or we do not know enough, so we made one up:
///
/// | Name | What it is |
/// |---|---|
/// | `(tuple)` | `(A, B)`, with the types of all its parts |
/// | `(list)` | `[T]` or `[T; 4]` |
/// | `<T>` | The type parameter `T` |
/// | `std::future::Future` | What an `async fn` gives, and any `impl Future`, with the type of the result |
/// | `Iterator` | Anything that a `for` can go through, as `list.iter()` gives, with the type of one item |
/// | `Entry` | What `map.entry(key)` gives, with the types of the key and the value |
/// | `(error)` | The error in a `Result`, if that can be anything |
/// | `unknown` | A part that we cannot tell, as in `Vec<unknown>` |
#[derive(Clone, Debug, PartialEq)]
pub struct Type {
    /// The full name, such as `my_app::User`.
    pub name: String,
    /// The types in it, such as the `u8` in `Vec<u8>` and `[u8; 4]`.
    pub args: Vec<Type>,
    /// Whether it can stand for another type that we do not know, as something with a `Deref`
    /// does.
    is_open: bool,
}

const UNKNOWN: &str = "unknown";

/// The name of `(A, B)`.
pub const TUPLE: &str = "(tuple)";

/// The name of `[T]` and `[T; 4]`. Both have the same methods.
pub const LIST: &str = "(list)";

/// The name of anything that somebody can `.await`.
pub const FUTURE: &str = "std::future::Future";

/// The name of an error that can be anything, as in `x.map_err(Error::from)`.
pub const UNKNOWN_ERROR: &str = "(error)";

impl Type {
    /// A type with this full name and these types in it.
    pub fn new(name: impl Into<String>, args: Vec<Type>) -> Self {
        Type {
            name: name.into(),
            args,
            is_open: false,
        }
    }

    pub(crate) fn plain(name: &str) -> Self {
        Type::new(name, Vec::new())
    }

    pub(crate) fn unknown() -> Self {
        Type::plain(UNKNOWN)
    }

    /// The same type, but it can stand for another one that we do not know.
    pub(crate) fn open(mut self) -> Self {
        self.is_open = true;
        self
    }

    pub(crate) fn is_open(&self) -> bool {
        self.is_open
    }

    /// Whether we know all of it.
    pub(crate) fn is_complete(&self) -> bool {
        self.with_parts().all(|ty| ty.is_known() && !ty.is_open)
    }

    /// Whether we can tell what it is.
    pub fn is_known(&self) -> bool {
        self.name != UNKNOWN
    }

    /// Whether we know everything that has a say in what its methods do. That is not so for
    /// `Arc::new(make())`, which has all methods of what `make` gives.
    pub fn is_clear(&self) -> bool {
        self.with_target().all(|ty| ty.is_known() && !ty.is_open)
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
    pub(crate) fn size(&self) -> usize {
        self.with_parts().count()
    }

    /// What `.await` gives, if this is a future. `load()` is one for `async fn load() -> User`,
    /// and holds the `User`.
    pub fn awaited(&self) -> Option<&Type> {
        self.with_target()
            .find(|ty| ty.is_one_of(&["BoxFuture", "Future", "LocalBoxFuture"]))
            .filter(|ty| ty.args.len() == 1)
            .map(|ty| &ty.args[0])
    }

    /// This type, and what it points to, so `Arc<Store>` also gives `Store`.
    pub fn with_target(&self) -> impl Iterator<Item = &Type> {
        std::iter::successors(Some(self), |ty| {
            let is_pointer = std_types::is_pointer(ty) || std_types::is_wrapper(ty);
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
    pub(crate) fn part(mut self, number: usize) -> Option<Type> {
        let is_it = self.name == TUPLE && number < self.args.len();
        is_it
            .then(|| self.args.swap_remove(number))
            .filter(Type::is_known)
    }
}
