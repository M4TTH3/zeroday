//! Which entry of a library file says the type that a call gives.

use std::cell::OnceCell;
use std::collections::HashMap;

use super::pattern::{Pattern, last_of};
use super::signature::{Call, ITSELF, OWN, Signature};
use super::{Entry, Libraries, Library, reader};
use crate::ty::Type;

/// Everything that library files say about types.
#[derive(Debug, Default)]
pub(super) struct Results {
    /// The entries with each last name.
    by_name: HashMap<(Form, &'static str), Vec<Known>>,
    /// Those with a name such as `open*`, by the last name of their type.
    by_owner: HashMap<(Form, &'static str), Vec<Known>>,
    /// What a name such as `rusqlite::Result` means.
    aliases: HashMap<&'static str, Vec<Signature>>,
    /// The usual names of what comes with a prelude.
    preludes: HashMap<&'static str, &'static str>,
    problems: Vec<String>,
}

/// How somebody calls it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Form {
    Function,
    Method,
    Macro,
}

/// One entry with a type.
#[derive(Debug)]
struct Known {
    /// The type or module that has the call.
    owner: &'static str,
    /// The same, if that stands for many.
    pattern: Option<Pattern>,
    /// How its name starts, if the rest can be anything.
    start: &'static str,
    signature: Signature,
}

/// The module that an owner is or is in, if we know all of it. `..::tokio::sync` counts as one of
/// `tokio` itself.
fn module_around(owner: &'static str) -> Option<&'static str> {
    let name = owner.strip_prefix("..::").unwrap_or(owner);
    if name.contains("..") || name.contains('*') {
        return None;
    }
    match last_of(name).starts_with(char::is_uppercase) {
        true => Some(name.rsplit_once("::")?.0),
        false => Some(name),
    }
}

impl Known {
    fn is_in(&self, owner: &str) -> bool {
        match &self.pattern {
            Some(pattern) => pattern.fits(owner),
            None => self.owner == owner,
        }
    }
}

impl Results {
    /// What is wrong with the types in here.
    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    pub fn add(&mut self, entry: &Entry) {
        let Some(text) = entry.effect.returns else {
            return;
        };
        let (form, name) = match entry.name.strip_suffix('!') {
            Some(name) => (Form::Macro, name),
            None if entry.is_method => (Form::Method, entry.name),
            None => (Form::Function, entry.name),
        };
        let owner = entry.owner.unwrap_or("..");
        let signature = match reader::read(text, module_around(owner)) {
            Ok(signature) => signature,
            Err(error) => return self.report(entry.owner, entry.name, text, &error),
        };
        let last = last_of(owner);
        let (start, all) = match name.strip_suffix('*') {
            Some(_) if matches!(last, ".." | "*") => {
                let error = "with a `*` in its name, it needs the name of its type";
                return self.report(entry.owner, entry.name, text, error);
            }
            Some(start) => (start, self.by_owner.entry((form, last)).or_default()),
            None => (name, self.by_name.entry((form, name)).or_default()),
        };
        let mut before = all.iter().filter(|known| known.start == start);
        if before.any(|known| known.owner == owner && known.signature.hides(&signature)) {
            let error = "an entry before it always answers";
            return self.report(entry.owner, entry.name, text, error);
        }
        all.push(Known {
            owner,
            pattern: Pattern::new(owner),
            start,
            signature,
        });
    }

    /// Whether some call gives this type, or something that has it inside.
    fn gives(&self, name: &str) -> bool {
        let all = self.by_name.values().chain(self.by_owner.values());
        let mut results = all.flatten().map(|known| &known.signature.result);
        self.aliases.contains_key(name)
            || results.any(|ty| ty.with_parts().any(|ty| ty.name == name))
    }

    pub fn add_names(&mut self, library: &Library) {
        for &(name, text) in &library.aliases {
            match reader::read(text, module_around(name)) {
                Ok(signature) => self.aliases.entry(name).or_default().push(signature),
                Err(error) => self.report(None, name, text, &error),
            }
        }
        self.preludes.extend(library.preludes.iter().copied());
    }

    fn report(&mut self, owner: Option<&str>, name: &str, text: &str, error: &str) {
        let owner = owner.map_or_else(String::new, |owner| format!("{owner}::"));
        let problem = format!("`{owner}{name}` cannot give `{text}`, because {error}");
        self.problems.push(problem);
    }

    /// What the entries for one call say, in their order.
    fn of<'a>(
        &'a self,
        form: Form,
        owner: &'a str,
        name: &'a str,
    ) -> impl Iterator<Item = &'a Signature> {
        let by_name = self.by_name.get(&(form, name)).into_iter().flatten();
        let by_owner = self.by_owner.get(&(form, last_of(owner)));
        let by_owner = by_owner.into_iter().flatten();
        by_name
            .chain(by_owner.filter(move |known| name.starts_with(known.start)))
            .filter(move |known| known.is_in(owner))
            .map(|known| &known.signature)
    }
}

/// What the first one that fits gives.
fn first_of<'s>(
    mut all: impl Iterator<Item = &'s Signature>,
    owner: &Type,
    call: &Call,
) -> Option<Type> {
    // Several entries can ask for it, and to find it can take long.
    let first = OnceCell::new();
    let call = Call {
        first: &|| first.get_or_init(call.first).clone(),
        ..*call
    };
    let (signature, names) = all.find_map(|one| Some((one, one.names(owner, &call)?)))?;
    signature.result(owner, &names)
}

/// The names of all types in what an entry gives. The error in a `Result` is not in there, because
/// most code never names it.
pub(super) fn types_in(text: &str, owner: Option<&'static str>) -> Vec<String> {
    let Ok(Signature { result, .. }) = reader::read(text, module_around(owner.unwrap_or("..")))
    else {
        return Vec::new();
    };
    let mut all = Vec::new();
    let mut todo = vec![&result];
    while let Some(ty) = todo.pop() {
        match (ty.parameter(), owner) {
            (None, _) if ty.is_known() => all.push(ty.name.clone()),
            (Some(OWN | ITSELF), Some(owner)) => all.push(owner.to_owned()),
            _ => {}
        }
        let parts = match ty.name.as_str() {
            "Result" => ty.args.get(..1).unwrap_or_default(),
            _ => &ty.args[..],
        };
        todo.extend(parts.iter().rev());
    }
    all
}

impl Libraries {
    /// Whether one of our own files says something about this type, by its full name.
    pub fn knows_type(&self, name: &str) -> bool {
        self.rust.has_type(name) || self.rust.results.gives(name)
    }

    /// What is wrong with the types in library files. Entries with a mistake do nothing.
    pub fn problems(&self) -> &[String] {
        self.rust.results.problems()
    }

    /// What the entries for one call say. Those of the user go first.
    fn results_of<'a>(
        &'a self,
        form: Form,
        owner: &'a str,
        name: &'a str,
    ) -> impl Iterator<Item = &'a Signature> {
        let all = [&self.your_results, &self.rust.results].into_iter();
        all.flat_map(move |all| all.of(form, owner, name))
    }

    /// The type that a function gives, by its full name.
    pub(crate) fn type_of_function(&self, name: &str, call: &Call) -> Option<Type> {
        let (owner, name) = name.rsplit_once("::")?;
        let mut all = self.results_of(Form::Function, owner, name).peekable();
        // Most functions have no entry, and need no type to ask for it.
        all.peek()?;
        first_of(all, &Type::plain(owner), call)
    }

    /// The type that a method gives for a value of the type `owner`. The method is in `place`, which
    /// is the name of that type or of a trait.
    pub(crate) fn type_of_method(
        &self,
        place: &str,
        owner: &Type,
        name: &str,
        call: &Call,
    ) -> Option<Type> {
        let mut yours = self.your_methods(name).iter();
        let known = first_of(self.results_of(Form::Method, place, name), owner, call);
        known.or_else(|| {
            let is_same = yours.any(|one| one.gives_itself && one.owner == place);
            is_same.then(|| owner.clone().with_another_error())
        })
    }

    /// The type that a macro gives, by its full name. `first` finds the type that comes first in
    /// it, as in `query_as!(User, "..")`.
    pub(crate) fn type_of_macro(
        &self,
        name: &str,
        first: impl Fn() -> Option<Type>,
    ) -> Option<Type> {
        let (owner, name) = name.rsplit_once("::")?;
        let call = Call {
            types: 1,
            written: &|_| first(),
            first: &|| None,
        };
        let all = self.results_of(Form::Macro, owner, name);
        first_of(all, &Type::plain(owner), &call)
    }

    /// The `Result<User, rusqlite::Error>` that `rusqlite::Result<User>` stands for.
    pub(crate) fn type_behind(&self, ty: &Type) -> Option<Type> {
        let all = self.rust.results.aliases.get(ty.name.as_str())?;
        let call = Call {
            types: 0,
            written: &|_| None,
            first: &|| None,
        };
        let behind = first_of(all.iter(), ty, &call)?;
        Some(behind.also_called(ty.name.clone()))
    }

    /// The usual name of something that came with a prelude.
    pub(crate) fn usual_name(&self, name: &str) -> Option<&'static str> {
        self.rust.results.preludes.get(name).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Facts, gives_itself, makes, returns};
    use super::*;
    use crate::facts::TypeFact;

    /// A type as somebody would write it, such as `&Vec<u8>`.
    fn shown(ty: &Type) -> String {
        let lent = if ty.is_borrowed() == Some(true) {
            "&"
        } else {
            ""
        };
        let args: Vec<String> = ty.args.iter().map(shown).collect();
        match args.is_empty() {
            true => format!("{lent}{}", ty.name),
            false => format!("{lent}{}<{}>", ty.name, args.join(", ")),
        }
    }

    /// The same for an answer, which is `-` if there is none.
    fn answer(ty: Option<Type>) -> String {
        ty.map_or_else(|| "-".to_owned(), |ty| shown(&ty))
    }

    fn of_text(text: &'static str, owner: &Type, written: &[Type], first: Option<Type>) -> String {
        let file = Library::rust("bank").method("bank::Account::get", returns(text));
        let all = Libraries::new([file]);
        assert!(all.problems().is_empty(), "{:?}", all.problems());
        let call = Call {
            types: written.len(),
            written: &|number| written.get(number).cloned(),
            first: &|| first.clone(),
        };
        answer(all.type_of_method(&owner.name, owner, "get", &call))
    }

    fn account() -> Type {
        let args = ["u8", "String"].map(Type::plain);
        Type::new("bank::Account", args.to_vec())
    }

    #[test]
    fn a_type_reads_like_rust() {
        for (text, expected) in [
            ("u8", "u8"),
            ("bank::a::Page<_, u8>", "bank::a::Page<unknown, u8>"),
            ("()", "(tuple)"),
            (
                " ( &str,[ Vec<u8> ] , () ) ",
                "(tuple)<&str, (list)<Vec<u8>>, (tuple)>",
            ),
            ("&mut [u8]", "&(list)<u8>"),
            ("self::Page", "bank::Page"),
            (
                "Future<Iterator<Entry<u8, bool>>>",
                "std::future::Future<Iterator<Entry<u8, bool>>>",
            ),
            (
                "Result<Self, self::Error>",
                "Result<bank::Account<u8, String>, bank::Error>",
            ),
            ("&Self", "&bank::Account<u8, String>"),
            ("self", "bank::Account<u8, String>"),
        ] {
            assert_eq!(of_text(text, &account(), &[], None), expected, "{text}");
        }
        let lent = account().lent();
        for (text, expected) in [
            ("Self", "bank::Account<u8, String>"),
            ("self", "&bank::Account<u8, String>"),
        ] {
            assert_eq!(of_text(text, &lent, &[], None), expected, "{text}");
        }
    }

    #[test]
    fn a_type_can_depend_on_the_call() {
        let none = Type::plain("bank::Account");
        let plain = ["bool", "char"].map(Type::plain);
        for (text, written, first, expected) in [
            ("<T> -> Option<T>", &plain[..], None, "Option<bool>"),
            ("<_, T> -> &T", &plain, None, "&char"),
            ("<_, T> -> T", &plain[..1], None, "unknown"),
            ("<.., T> -> T", &plain, None, "char"),
            ("<.., T> -> T", &plain[..1], None, "bool"),
            ("<T> -> (T, T)", &[], None, "(tuple)<unknown, unknown>"),
            // What somebody wrote comes first.
            ("<T>(T) -> T", &plain, Some("f64"), "bool"),
            ("<T>(T) -> T", &[], Some("f64"), "f64"),
            ("<T>(T) -> T", &[], None, "unknown"),
            ("(T) -> Vec<T>", &plain, Some("f64"), "Vec<f64>"),
            ("(T) -> Vec<T>", &plain, None, "-"),
            ("Self<K, V> -> (V, K)", &[], None, "(tuple)<String, u8>"),
            ("Self<K> -> K", &[], None, "u8"),
            ("Self<.., V> -> &V", &[], None, "&String"),
            ("Self<_, String> -> bool", &[], None, "bool"),
            ("Self<String> -> bool", &[], None, "-"),
            ("Self<_, _, _> -> bool", &[], None, "-"),
            ("Self<_> -> Entry<..>", &[], None, "Entry<u8, String>"),
            ("(T) -> Self<T>", &[], Some("f64"), "bank::Account<f64>"),
        ] {
            let first = first.map(Type::plain);
            let given = of_text(text, &account(), written, first);
            assert_eq!(given, expected, "{text} with {written:?}");
        }
        assert_eq!(of_text("Self<_> -> u8", &none, &[], None), "-");
        assert_eq!(of_text("u8", &none, &[], None), "u8");

        let arc = |ty| Type::new("std::sync::Arc", vec![Type::plain(ty)]);
        for (text, first, expected) in [
            ("(Arc<T>) -> T", arc("u8"), "u8"),
            ("(Arc<T>) -> T", Type::plain("u8"), "-"),
            // It is an `Arc`, but nobody knows of what.
            ("(Arc<T>) -> T", arc("unknown"), "-"),
            ("(Arc<T>) -> T", Type::plain("Arc"), "-"),
            ("(std::sync::Arc<_>) -> bool", arc("u8"), "bool"),
            ("(sync::Arc<_>) -> bool", arc("u8"), "-"),
        ] {
            let given = of_text(text, &account(), &[], Some(first));
            assert_eq!(given, expected, "{text}");
        }
    }

    #[test]
    fn a_mistake_says_what_is_wrong() {
        let sizes = "the number of types before";
        for (text, error) in [
            ("", "there should be a type at the end"),
            ("Option<", "there should be a type at the end"),
            ("Option<u8", "there should be a `>` at the end"),
            ("(u8, bool>", "there should be a `)` at `>`"),
            ("Option<u8>>", "`>` does not belong there"),
            ("&'a str", "there should be a type at `'a str`"),
            ("[u8; 4]", "there should be a `]` at `; 4]`"),
            ("[u8, u8]", &format!("{sizes} `]` is wrong")),
            ("(u8)", &format!("{sizes} `)` is wrong")),
            ("bank:Page", "there should be a type at `bank:Page`"),
            ("bank::", "there should be a type at `bank::`"),
            ("Option<Page>", "nobody says what `Page` is"),
            ("T<u8>", "nobody says what `T` is"),
            ("<T> -> Option<K>", "nobody says what `K` is"),
            ("<T, K> -> T", "nothing uses `K`, so write `_` for it"),
            ("<T -> T", "there should be a `>` before the `->`"),
            ("Self -> u8", "there should be a `<` before the `->`"),
            ("T -> Option<T>", "`T` does not belong there"),
            ("(u8, T) -> T", "there should be a `)` at `, T)`"),
            ("<T> -> ", "there should be a type at the end"),
            ("<T> -> T -> T", "`-> T` does not belong there"),
        ] {
            let file = Library::rust("bank").method("bank::Account::get", returns(text));
            let all = Libraries::new([file]);
            let start = format!("`bank::Account::get` cannot give `{text}`, because {error}");
            let [problem] = all.problems() else {
                panic!("{text}: {:?}", all.problems());
            };
            assert!(problem.starts_with(&start), "{problem}");
            // The rest of the file still counts.
            let call = Call {
                types: 0,
                written: &|_| None,
                first: &|| None,
            };
            assert!(
                all.type_of_method("bank::Account", &account(), "get", &call)
                    .is_none()
            );
        }
        let file = Library::rust("bank")
            .calls(&["a::..::b"], &["get"], returns("self::Page"))
            .calls(&["bank::.."], &["*"], returns("u8"))
            .call("bank::get", returns("Self"))
            .call("bank::get", returns("(u8) -> u8"))
            .alias("bank::Result", "Result<u8");
        let all = Libraries::new([file]);
        let problems: Vec<&str> = all.problems().iter().map(String::as_str).collect();
        assert_eq!(
            problems,
            [
                "`bank::Result` cannot give `Result<u8`, because there should be a `>` at the end",
                "`a::..::b::get` cannot give `self::Page`, because nobody knows what `self::` is here",
                "`bank::..::*` cannot give `u8`, because with a `*` in its name, it needs the name of its type",
                "`bank::get` cannot give `(u8) -> u8`, because an entry before it always answers",
            ]
        );
    }

    #[test]
    fn a_library_knows_its_types() {
        let file = Library::rust("bank")
            .method("bank::Account::get", returns("Option<bank::Page>"))
            .methods(&["bank::..::Vault"], &["open"], returns("u8"))
            .types(&["Coin", "*Map", "bank::Key"], TypeFact::NoText);
        let all = Libraries::new([file]);
        for name in [
            "bank::Account",
            "bank::Page",
            "bank::a::Vault",
            "bank::Coin",
            "bank::FastMap",
            "bank::Key",
        ] {
            assert!(all.knows_type(name), "{name}");
        }
        for name in ["bank::Acount", "bank::Vault2", "other::Key", "bank::get"] {
            assert!(!all.knows_type(name), "{name}");
        }
    }

    #[test]
    fn only_types_that_can_be_wrong_matter() {
        for (text, expected) in [
            ("u8", &[][..]),
            ("Option<std::fs::File>", &[]),
            ("bank::Page<bank::Row>", &["bank::Page", "bank::Row"]),
            ("self::Page", &["bank::Page"]),
            ("Result<bank::Page, bank::Error>", &["bank::Page"]),
            ("<T> -> bank::Page<T>", &["bank::Page"]),
            ("Self", &["bank::Account"]),
        ] {
            let file = Library::rust("bank").method("bank::Account::get", returns(text));
            assert_eq!(file.described()[0].types_that_matter(), expected, "{text}");
        }
    }

    #[test]
    fn what_a_user_says_counts_first() {
        let file = |ty| Library::rust("bank").method("bank::Account::get", returns(ty));
        let call = Call {
            types: 0,
            written: &|_| None,
            first: &|| None,
        };
        let get =
            |all: &Libraries| answer(all.type_of_method("bank::Account", &account(), "get", &call));
        let ours = || Libraries::new([file("u8")]);
        assert_eq!(get(&ours()), "u8");
        assert_eq!(get(&ours().with_yours(vec![file("bool")]).unwrap()), "bool");
        // This one is for other types.
        let yours = vec![file("(u8) -> bool")];
        assert_eq!(get(&ours().with_yours(yours).unwrap()), "u8");
        let error = ours().with_yours(vec![file("bool>")]).unwrap_err();
        assert_eq!(
            error,
            "`bank::Account::get` cannot give `bool>`, because `>` does not belong there"
        );
    }

    #[test]
    fn a_method_can_give_the_same_value() {
        let file = Library::rust("bank")
            .method("bank::Account::get", gives_itself())
            .method("bank::Explain::get", gives_itself());
        let all = Libraries::none().with_yours(vec![file]).unwrap();
        let call = Call {
            types: 0,
            written: &|_| None,
            first: &|| None,
        };
        let get = |place: &str, ty: &Type| answer(all.type_of_method(place, ty, "get", &call));
        let same = "bank::Account<u8, String>";
        assert_eq!(get("bank::Account", &account()), same);
        // Only the error can be another one.
        let error = Type::plain("bank::Error");
        let result = Type::new("Result", vec![Type::plain("u8"), error]);
        assert_eq!(get("bank::Explain", &result), "Result<u8, unknown>");
        assert_eq!(get("bank::Other", &account()), "-");
    }

    #[test]
    fn a_call_gets_the_right_entry() {
        let file = Library::rust("bank")
            .calls(&["..::bank::io"], &["open*"], returns("self::File"))
            .calls(&["..::bank::io"], &["open_all"], returns("Vec<self::File>"))
            .call("bank::query!", returns("<T> -> Option<T>"))
            .call("bank::query", returns("bool"))
            .call("bank::Account::from", returns("(Option<T>) -> Self<T>"))
            .call("bank::Account::from", returns("(T) -> Self<T>"))
            .methods(&["bank::..::Account"], &["close"], returns("u8"))
            .methods(&["bank::Account"], &["*"], returns("Self"))
            .call("bank::page", makes("bank::Page"))
            .alias("bank::Result", "Self<T, E> -> Result<T, E>")
            .alias("bank::Result", "Self<T> -> Result<T, bank::Error>")
            .prelude("bank::prelude::Result", "bank::Result");
        let all = Libraries::new([file]);
        assert!(all.problems().is_empty(), "{:?}", all.problems());
        let option = |ty| Type::new("Option", vec![ty]);
        let call = |first: &'static str| {
            let first = Type::plain(first);
            move || Some(first.clone())
        };
        for (name, first, expected) in [
            ("bank::io::open", "u8", "bank::io::File"),
            ("other::bank::io::open_one", "u8", "bank::io::File"),
            ("mybank::io::open", "u8", "-"),
            ("bank::io::file::open", "u8", "-"),
            ("bank::io::ope", "u8", "-"),
            // The whole name wins.
            ("bank::io::open_all", "u8", "Vec<bank::io::File>"),
            ("bank::query", "u8", "bool"),
            ("bank::Account::from", "u8", "bank::Account<u8>"),
            // One of these is only for methods, and one does not say a type for everybody.
            ("bank::Account::close", "u8", "-"),
            ("bank::page", "u8", "-"),
            ("open", "u8", "-"),
        ] {
            let asked = Call {
                types: 0,
                written: &|_| None,
                first: &call(first),
            };
            assert_eq!(
                answer(all.type_of_function(name, &asked)),
                expected,
                "{name}"
            );
        }
        let asked = Call {
            types: 0,
            written: &|_| None,
            first: &|| Some(option(Type::plain("u8"))),
        };
        let made = all.type_of_function("bank::Account::from", &asked);
        assert_eq!(answer(made), "bank::Account<u8>");
        for (owner, name, expected) in [
            ("bank::a::b::Account", "close", "u8"),
            ("bank::Account", "close", "u8"),
            ("bank::Account", "other", "bank::Account"),
            ("bank::a::Account", "other", "-"),
            ("banks::Account", "close", "-"),
        ] {
            let given = all.type_of_method(owner, &Type::plain(owner), name, &asked);
            assert_eq!(answer(given), expected, "{owner}::{name}");
        }
        let query = all.type_of_macro("bank::query", call("u8"));
        assert_eq!(answer(query), "Option<u8>");
        assert_eq!(answer(all.type_of_macro("bank::page", || None)), "-");

        let alias = |args: &[&str]| {
            let args = args.iter().map(|name| Type::plain(name)).collect();
            all.type_behind(&Type::new("bank::Result", args))
        };
        assert_eq!(answer(alias(&["u8"])), "Result<u8, bank::Error>");
        assert_eq!(answer(alias(&["u8", "bool"])), "Result<u8, bool>");
        assert_eq!(answer(alias(&[])), "-");
        let result = alias(&["u8"]).unwrap();
        assert_eq!(
            result.names().collect::<Vec<_>>(),
            ["Result", "bank::Result"]
        );
        assert_eq!(
            all.usual_name("bank::prelude::Result"),
            Some("bank::Result")
        );
        assert_eq!(all.usual_name("bank::Result"), None);
    }
}
