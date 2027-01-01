//! The type that a call of a library gives, which can depend on the types around the call.

use crate::ty::Type;

/// Stands for the type before the dot.
pub(super) const OWN: &str = "Self";
/// Stands for the value before the dot, which can be behind a `&`.
pub(super) const ITSELF: &str = "self";
/// Stands for all types in the one before the dot, as in `Entry<..>`.
pub(super) const ALL: &str = "..";

/// What one entry says about the type. Each name in it, such as `T`, is a type parameter.
#[derive(Debug)]
pub(super) struct Signature {
    /// What has to be in the type before the dot, as in `Self<K, V>`.
    pub own: Inside,
    /// What somebody can write for the call, as in `load::<User>()`.
    pub written: Inside,
    /// What the first argument has to be.
    pub first: Option<Type>,
    /// What comes out.
    pub result: Type,
}

/// The types in a `<K, V>`.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Inside {
    pub types: Vec<Type>,
    /// Whether these are the last ones, as in `<.., V>`.
    pub is_end: bool,
}

/// What we know about one call. To find out a type takes time, so this only asks for those that
/// matter.
pub(crate) struct Call<'a> {
    /// How many types somebody wrote for it, as in `load::<User>()`.
    pub types: usize,
    /// One of them, by number.
    pub written: &'a dyn Fn(usize) -> Option<Type>,
    /// The type of its first argument.
    pub first: &'a dyn Fn() -> Option<Type>,
}

/// The types that the names in a [`Signature`] stand for.
type Names<'s> = Vec<(&'s str, Type)>;

impl Inside {
    /// Each type, and the number of the one that it is about if there are `count`.
    fn numbered(&self, count: usize) -> impl Iterator<Item = (&Type, Option<usize>)> {
        self.types.iter().enumerate().map(move |(at, ty)| {
            let number = match self.is_end {
                true => (count + at).checked_sub(self.types.len()),
                false => Some(at),
            };
            (ty, number.filter(|&number| number < count))
        })
    }
}

impl Signature {
    /// Whether nobody asks a later one for the same call, because this one fits whenever that
    /// does.
    pub fn hides(&self, later: &Signature) -> bool {
        let is_for_all = self.own.types.is_empty() && self.first.is_none();
        let is_same = (&self.own, &self.first) == (&later.own, &later.first);
        is_for_all || is_same
    }

    /// What the names stand for in a call on this type, or `None` if this is about other types.
    pub fn names(&self, owner: &Type, call: &Call) -> Option<Names<'_>> {
        let mut names = Vec::new();
        for (wanted, number) in self.own.numbered(owner.args.len()) {
            collect(wanted, &owner.args[number?], &mut names)?;
        }
        for (wanted, number) in self.written.numbered(call.types) {
            // Most people leave them out, and only the compiler knows them.
            if let Some(number) = number.filter(|_| wanted.is_known()) {
                let written = (call.written)(number).unwrap_or_else(Type::unknown);
                collect(wanted, &written, &mut names)?;
            }
        }
        if let Some(wanted) = &self.first {
            let is_found = |name| names.iter().any(|(known, _)| *known == name);
            if !wanted.parameter().is_some_and(is_found) {
                let first = (call.first)().unwrap_or_else(Type::unknown);
                collect(wanted, &first, &mut names)?;
            }
        }
        Some(names)
    }

    /// The type that comes out, or `None` if it depends on an argument that nobody knows.
    pub fn result(&self, owner: &Type, names: &Names) -> Option<Type> {
        let mut result = self.result.clone();
        let mut todo = vec![&mut result];
        while let Some(ty) = todo.pop() {
            if let [all] = &ty.args[..]
                && all.parameter() == Some(ALL)
            {
                ty.args.clone_from(&owner.args);
                continue;
            }
            let value = match ty.parameter() {
                None => None,
                // In `Self<T>`, something else is in it.
                Some(OWN) if !ty.args.is_empty() => {
                    ty.name.clone_from(&owner.name);
                    None
                }
                Some(OWN) => Some(owner.clone().owned()),
                Some(ITSELF) => Some(owner.clone()),
                Some(name) => Some(self.value(name, names)?),
            };
            match value {
                Some(value) if ty.is_borrowed() == Some(true) => *ty = value.lent(),
                Some(value) => *ty = value,
                None => todo.extend(&mut ty.args),
            }
        }
        Some(result)
    }

    fn value(&self, name: &str, names: &Names) -> Option<Type> {
        let value = names.iter().find(|(known, _)| *known == name);
        let value = value.map_or_else(Type::unknown, |(_, ty)| ty.clone());
        let has_it = |ty: &Type| ty.with_parts().any(|ty| ty.parameter() == Some(name));
        let mut others = self.own.types.iter().chain(&self.written.types);
        (value.is_known() || others.any(has_it)).then_some(value)
    }
}

/// Finds what each name in a type stands for. `None` if `given` is another type.
fn collect<'s>(wanted: &'s Type, given: &Type, names: &mut Names<'s>) -> Option<()> {
    let mut todo = vec![(wanted, given)];
    while let Some((wanted, given)) = todo.pop() {
        if let Some(name) = wanted.parameter() {
            names.push((name, given.clone()));
        } else if wanted.is_known() {
            // A short name such as `Arc` is good for every `Arc`.
            let is_it = given.name == wanted.name || given.is_one_of(&[&wanted.name]);
            is_it.then_some(())?;
            todo.extend(wanted.args.iter().zip(&given.args));
        }
    }
    Some(())
}
