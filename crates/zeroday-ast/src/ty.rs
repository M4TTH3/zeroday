//! What a type is, such as `Option<i64>`. [`types`](crate::types) finds out which one a value has.

use crate::std_types;

/// A type such as `Option<i64>`. References are left out, so ask [`Type::is_borrowed`] for those.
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
/// | `(pointer)` | `*const T` or `*mut T` |
/// | `<T>` | The type parameter `T` |
/// | `std::future::Future` | What an `async fn` gives, and any `impl Future`, with the type of the result |
/// | `Iterator` | Anything that a `for` can go through, as `list.iter()` gives, with the type of one item |
/// | `Entry` | What `map.entry(key)` gives, with the types of the key and the value |
/// | `(error)` | The error in a `Result`, if that can be anything |
/// | `unknown` | A part that we cannot tell, as in `Vec<unknown>` |
#[derive(Clone, Debug)]
pub struct Type {
    /// The full name, such as `my_app::User`.
    pub name: String,
    /// The types in it, such as the `u8` in `Vec<u8>` and `[u8; 4]`.
    pub args: Vec<Type>,
    /// Whether it can stand for another type that we do not know, as something with a `Deref`
    /// does.
    is_open: bool,
    /// Whether it is a type of the project. An own `State<T>` does not stand for the `T` in it.
    is_own: bool,
    /// How many `&` it is behind, so 2 for a `&&str`.
    references: usize,
    /// Whether it can be behind more of them.
    can_have_more: bool,
    /// The full names of `type Amount = i64;` and such that somebody used for it.
    aliases: Vec<String>,
}

/// Whether two types are the same. It does not matter what somebody calls them, and not how we
/// got there.
impl PartialEq for Type {
    fn eq(&self, other: &Self) -> bool {
        (&self.name, &self.args) == (&other.name, &other.args)
    }
}

const UNKNOWN: &str = "unknown";

/// The name of `(A, B)`.
pub const TUPLE: &str = "(tuple)";

/// The name of `[T]` and `[T; 4]`. Both have the same methods.
pub const LIST: &str = "(list)";

/// The name of `*const T` and `*mut T`.
pub const POINTER: &str = "(pointer)";

/// The name of anything that a `for` can go through, as `list.iter()` gives. It holds the type of
/// one item.
pub(crate) const ITERATOR: &str = "Iterator";

pub(crate) fn option(value: Type) -> Type {
    Type::new("Option", vec![value])
}

pub(crate) fn iterator(item: Type) -> Type {
    Type::new(ITERATOR, vec![item])
}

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
            is_own: false,
            references: 0,
            can_have_more: false,
            aliases: Vec::new(),
        }
    }

    pub(crate) fn plain(name: &str) -> Self {
        Type::new(name, Vec::new())
    }

    pub(crate) fn unknown() -> Self {
        Type::plain(UNKNOWN).maybe_borrowed()
    }

    /// The same type, but it can stand for another one that we do not know.
    pub(crate) fn open(mut self) -> Self {
        self.is_open = true;
        self
    }

    pub(crate) fn is_open(&self) -> bool {
        self.is_open
    }

    /// The same type, for one that the project defines.
    pub(crate) fn of_project(mut self) -> Self {
        self.is_own = true;
        self
    }

    /// The same type behind one more `&`.
    pub(crate) fn lent(mut self) -> Self {
        self.references += 1;
        self
    }

    /// The same type without the first `&`, as `*name` gives it.
    pub(crate) fn pointed(mut self) -> Self {
        self.references = self.references.saturating_sub(1);
        self
    }

    /// The same type without any `&`.
    pub(crate) fn owned(mut self) -> Self {
        self.references = 0;
        self.can_have_more = false;
        self
    }

    /// The same type, for something that can be a reference or not.
    pub(crate) fn maybe_borrowed(self) -> Self {
        Type {
            can_have_more: true,
            ..self.owned()
        }
    }

    /// The same type, as it comes out of something that is behind a `&` or not. The `u8` in a
    /// `&Vec<u8>` is a `&u8`, and the one in a `Vec<&u8>` too.
    pub(crate) fn out_of(mut self, outer: Option<bool>) -> Self {
        self.references += usize::from(outer == Some(true));
        self.can_have_more |= outer.is_none();
        self
    }

    /// Whether this is a reference, such as `&Db` or `&mut Db`. What only has a reference does
    /// not end it, so a `Transaction` that somebody gives to `fn save(tx: &mut Transaction)` is
    /// still there after it. `None` if we cannot tell.
    pub fn is_borrowed(&self) -> Option<bool> {
        let is_borrowed = self.references > 0;
        (is_borrowed || !self.can_have_more).then_some(is_borrowed)
    }

    /// The same type under one more name.
    pub(crate) fn also_called(mut self, alias: String) -> Self {
        self.aliases.push(alias);
        self
    }

    /// The full names it has. After `type Amount = i64;`, that is `i64` and `my_app::Amount` for
    /// `price: Amount`, and only `i64` for `price: i64`.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        let aliases = self.aliases.iter().map(String::as_str);
        std::iter::once(self.name.as_str()).chain(aliases)
    }

    /// What this has in common with another type, such as `Result<User, unknown>` if two results
    /// have different errors.
    pub(crate) fn in_common(mut self, other: &Type) -> Option<Type> {
        if self.name != other.name || self.args.len() != other.args.len() {
            return None;
        }
        for (own, other) in self.args.iter_mut().zip(&other.args) {
            if own != other {
                *own = Type::unknown();
            }
        }
        Some(self)
    }

    /// Whether we know all of it.
    pub(crate) fn is_complete(&self) -> bool {
        self.with_parts().all(|ty| ty.is_known() && !ty.is_open)
    }

    /// The same type, and if it is a `Result`, nobody knows the error.
    pub(crate) fn with_another_error(mut self) -> Self {
        if let ("Result", [_, error]) = (self.name.as_str(), &mut self.args[..]) {
            *error = Type::unknown();
        }
        self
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
            (is_pointer && !ty.is_own)
                .then(|| ty.args.first())
                .flatten()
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
