//! What one call does.

use std::fmt;

use super::signature::ITSELF;
use crate::facts::{CallFact, InMap, Inputs, OfResult, Passes};

/// Something that a call does and that rules care about, whatever library it is from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Concept(&'static str);

impl Concept {
    /// A concept with a name of its own, such as `spend-money`.
    pub const fn new(name: &'static str) -> Self {
        Concept(name)
    }

    /// Its name.
    pub const fn name(self) -> &'static str {
        self.0
    }
}

/// Runs a command in a database.
pub const RUN_SQL: Concept = Concept::new("run-sql");
/// Opens a file or folder, and only to read it.
pub const READ_FILE: Concept = Concept::new("read-file");
/// Opens a file or folder, and can change or delete it.
pub const WRITE_FILE: Concept = Concept::new("write-file");
/// Starts a program.
pub const RUN_PROGRAM: Concept = Concept::new("run-program");
/// Sends a request to another server. The argument is the address of that server, and not what is
/// sent.
pub const SEND_REQUEST: Concept = Concept::new("send-request");

/// What one call does. Arguments count from 0. For a method, the value before the dot is argument 0,
/// so in `client.fetch(url)`, the `url` is 1.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Effect {
    /// Which arguments are in the result. `None` if nobody knows.
    #[doc(hidden)]
    pub passes: Option<Passes>,
    /// What it does with an argument that rules care about.
    #[doc(hidden)]
    pub does: Vec<(Concept, usize)>,
    /// What zeroday says that it does, but that is not so.
    #[doc(hidden)]
    pub does_not: Vec<Concept>,
    /// What its result is safe for.
    #[doc(hidden)]
    pub safe_for: Vec<Concept>,
    /// The arguments that are empty or have something new and safe in them after it.
    #[doc(hidden)]
    pub empties: Vec<usize>,
    /// The arguments that end up in another one, and that one.
    #[doc(hidden)]
    pub adds: Vec<(usize, usize)>,
    /// The type that comes out, if the name of the call does not say it.
    #[doc(hidden)]
    pub makes: Option<&'static str>,
    /// The type that comes out, see [`returns`]. Unlike `makes`, which only says where a value can
    /// be from, this is its type for everybody.
    #[doc(hidden)]
    pub returns: Option<&'static str>,
    /// What [`Effect::strict`] makes of `returns`. It can only be a reason to look closer.
    #[doc(hidden)]
    pub may_return: Option<&'static str>,
    /// What it does if the value before the dot is a map.
    #[doc(hidden)]
    pub in_map: Option<InMap>,
    /// What it does if the value before the dot is a `Result` or an `Option`.
    #[doc(hidden)]
    pub of_result: Option<OfResult>,
    /// Everything else.
    #[doc(hidden)]
    pub facts: Vec<CallFact>,
    /// See [`Effect::also_without_a_type`].
    #[doc(hidden)]
    pub without_a_type: Vec<&'static str>,
    /// See [`also_after_a_dot`].
    #[doc(hidden)]
    pub after_a_dot: bool,
}

/// A call that does something with one of its arguments. For `client.fetch(url)`, the `url` is
/// argument 1.
pub fn does(concept: Concept, argument: usize) -> Effect {
    Effect {
        does: vec![(concept, argument)],
        ..Effect::default()
    }
}

/// A call that sends a request to another server, whose address is this argument. For
/// `client.fetch(url)`, that is 1.
pub fn sends_to(argument: usize) -> Effect {
    does(SEND_REQUEST, argument)
}

/// A call that does not do this, although zeroday says so.
pub fn does_not(concept: Concept) -> Effect {
    Effect {
        does_not: vec![concept],
        ..Effect::default()
    }
}

/// A call with only this one of its arguments in the result, so `passes_on(0)` is the `text` in
/// `billing::quote(text)`. For several, combine them with [`Effect::and`].
#[track_caller]
pub fn passes_on(argument: usize) -> Effect {
    passes(Passes::Only(Inputs::one(argument)))
}

/// A call with a result that has nothing of its arguments in it, such as one that counts.
pub fn passes_nothing_on() -> Effect {
    passes(Passes::Nothing)
}

/// A call with a result that can do no harm where a program does this. A text that is safe for a
/// command in a database can still be a bad address. So for other rules, all arguments are still in
/// the result. If that is only one of them, add [`passes_on`].
pub fn safe_for(concept: Concept) -> Effect {
    Effect {
        safe_for: vec![concept],
        ..Effect::default()
    }
}

/// A call that escapes a text, so that it can only change what is after the `?` of an address. At
/// any other place of the address it is still dangerous.
pub fn safe_in_url_query() -> Effect {
    is(&[CallFact::Escapes])
}

/// A call after which nothing of a visitor is in this argument, because it empties it or puts
/// something new there. For `list.clear()`, the `list` is argument 0.
pub fn empties(argument: usize) -> Effect {
    Effect {
        empties: vec![argument],
        ..Effect::default()
    }
}

/// A call that puts this argument into another one, as in `adds(1).to(0)` for `list.push(name)`.
/// It also says that the call changes nothing else.
pub fn adds(argument: usize) -> Adds {
    Adds(argument)
}

/// See [`adds`].
#[derive(Clone, Copy, Debug)]
pub struct Adds(usize);

impl Adds {
    /// The argument that it ends up in.
    pub fn to(self, other: usize) -> Effect {
        Effect {
            adds: vec![(self.0, other)],
            ..Effect::default()
        }
    }
}

/// For a function of a type, such as `File::open(path)`. What the type makes can have a method with the
/// same name, as in `File::options().open(path)`, and that does the same.
pub fn also_after_a_dot(effect: Effect) -> Effect {
    Effect {
        after_a_dot: true,
        ..effect
    }
}

/// A call that makes a value of this type.
pub fn makes(ty: &'static str) -> Effect {
    Effect {
        makes: Some(ty),
        ..Effect::default()
    }
}

/// A call that gives a value of this type, for everybody who asks for types.
///
/// The text looks like Rust with full names, as in `Result<reqwest::Response, reqwest::Error>`.
/// These have a meaning of their own:
///
/// | Text | What it is |
/// |---|---|
/// | `_` | Something that nobody knows |
/// | `Self` | The type of the value before the dot, or the `Client` of `Client::new()` |
/// | `self` | The same value again. If that is behind a `&`, this is too |
/// | `self::Response` | A type in the same module |
/// | `Future<u8>` | What an `async fn` gives |
/// | `Iterator<u8>` | Anything that a `for` can go through |
/// | `Entry<K, V>` | What `map.entry(key)` gives |
///
/// If the type depends on the call, a part in front of a `->` gives names to the types in there:
///
/// | Text | What `T` is |
/// |---|---|
/// | `<T> -> Vec<T>` | What somebody wrote, as in `load::<User>()`, or what comes first in a macro. It can be unknown |
/// | `<.., T> -> Vec<T>` | The last one that somebody wrote |
/// | `Self<_, T> -> &T` | The second one in the type before the dot, as in `Map<Id, User>` |
/// | `Self<.., T> -> &T` | The last one in there. `Entry<..>` has all of them |
/// | `(T) -> Option<T>` | The type of the first argument |
///
/// This says nothing about a call with other types, such as `(Option<T>)` for a `u8`, or `Self<T>`
/// for a type with nothing in it. So our own files can have several entries for one call, and the
/// first one that fits answers.
pub fn returns(ty: &'static str) -> Effect {
    Effect {
        returns: Some(ty),
        ..Effect::default()
    }
}

/// A method that gives the value before the dot again, as `client.with_timeout(3)` often does. In a
/// `Result`, the error can be another one, as after `context` of `anyhow`.
///
/// This is about the type. If the other arguments are not in there, also say `passes_on(0)`. For an
/// `Option` that turns into a `Result`, write `returns("Self<T> -> Result<T, _>")`.
pub fn gives_itself() -> Effect {
    is(&[CallFact::GivesItself])
}

/// A call that has these arguments in its result.
pub fn passes(passes: Passes) -> Effect {
    Effect {
        passes: Some(passes),
        ..Effect::default()
    }
}

/// A call of which we only know single facts.
pub fn is(facts: &[CallFact]) -> Effect {
    Effect {
        facts: facts.to_vec(),
        ..Effect::default()
    }
}

/// What a method of a map does.
pub fn in_map(does: InMap) -> Effect {
    Effect {
        in_map: Some(does),
        ..Effect::default()
    }
}

/// What a method of a `Result` does.
pub fn of_result(does: OfResult) -> Effect {
    Effect {
        of_result: Some(does),
        ..Effect::default()
    }
}

impl Effect {
    /// Whether this is so for it.
    #[doc(hidden)]
    pub fn is(&self, fact: CallFact) -> bool {
        self.facts.contains(&fact)
    }

    /// Whether one of these is so for it.
    #[doc(hidden)]
    pub fn is_any(&self, facts: &[CallFact]) -> bool {
        facts.iter().any(|&fact| self.is(fact))
    }

    /// All of this, and what the other one says. With two times [`passes_on`], both arguments come
    /// out.
    ///
    /// # Panics
    ///
    /// If the two contradict each other, as `passes_nothing_on()` and `passes_on(0)` do.
    #[must_use]
    #[track_caller]
    pub fn and(mut self, other: Effect) -> Self {
        if let Some((one, another)) = self.contradiction(&other) {
            panic!("{one} and {another} contradict each other. Only write what is so");
        }
        self.join(&other);
        self
    }

    /// The name of the method is enough if nobody knows the type of the value, in a project that
    /// uses a library with one of these words in its name. Most connections to a database come out
    /// of a pool, and then nobody writes down their type.
    #[doc(hidden)]
    #[must_use]
    pub fn also_without_a_type(mut self, libraries: &[&'static str]) -> Self {
        self.without_a_type = libraries.to_vec();
        self
    }

    /// Two things in these that cannot both be so.
    fn contradiction(&self, other: &Effect) -> Option<(String, String)> {
        if let (Some(one), Some(another)) = (self.passes, other.passes)
            && one != another
            && !matches!((one, another), (Passes::Only(_), Passes::Only(_)))
        {
            return Some((passes_text(one).join(" "), passes_text(another).join(" ")));
        }
        let pairs = [(self, other), (other, self)];
        let both = pairs.iter().find_map(|(one, another)| {
            let does = one.does.iter();
            does.copied()
                .find(|(concept, _)| another.does_not.contains(concept))
        });
        if let Some((concept, number)) = both {
            let name = concept.name();
            return Some((
                format!("does({name}, {number})"),
                format!("does_not({name})"),
            ));
        }
        fn differ<T: PartialEq + fmt::Debug>(
            what: &str,
            one: &Option<T>,
            another: &Option<T>,
        ) -> Option<(String, String)> {
            let (one, another) = (one.as_ref()?, another.as_ref()?);
            let text = |value: &T| format!("{what}({value:?})");
            (one != another).then(|| (text(one), text(another)))
        }
        differ("makes", &self.makes, &other.makes)
            .or_else(|| differ("returns", &self.returns, &other.returns))
            .or_else(|| differ("in_map", &self.in_map, &other.in_map))
            .or_else(|| differ("of_result", &self.of_result, &other.of_result))
    }

    /// Adds what somebody else said about the same call. If they contradict each other, the first
    /// one counts.
    pub(super) fn join(&mut self, other: &Effect) {
        let Effect {
            passes,
            does,
            does_not,
            safe_for,
            empties,
            adds,
            makes,
            returns,
            may_return,
            in_map,
            of_result,
            facts,
            without_a_type,
            after_a_dot,
        } = other;
        self.passes = match (self.passes, *passes) {
            (Some(Passes::Only(some)), Some(Passes::Only(more))) => {
                Some(Passes::Only(some.and(more)))
            }
            (passes, other) => passes.or(other),
        };
        self.makes = self.makes.or(*makes);
        self.returns = self.returns.or(*returns);
        self.may_return = self.may_return.or(*may_return);
        self.in_map = self.in_map.or(*in_map);
        self.of_result = self.of_result.or(*of_result);
        self.does.extend(does);
        self.does_not.extend(does_not);
        self.safe_for.extend(safe_for);
        self.empties.extend(empties);
        self.adds.extend(adds);
        self.facts.extend(facts);
        self.without_a_type.extend(without_a_type);
        self.after_a_dot |= after_a_dot;
    }

    /// Only what adds issues, and hides none. A type can do both, so it only says where a dangerous
    /// call may be.
    pub(super) fn strict(self) -> Self {
        let gives_itself = self.is(CallFact::GivesItself).then_some(ITSELF);
        Effect {
            does: self.does,
            may_return: self.returns.or(gives_itself),
            without_a_type: self.without_a_type,
            after_a_dot: self.after_a_dot,
            ..Effect::default()
        }
    }

    /// Everything in it that can hide a bug if it is wrong, such as `safe_for(run-sql)`. That is all
    /// that [`Effect::strict`] leaves out.
    pub(super) fn risky(&self) -> Vec<String> {
        let Effect {
            passes,
            does: _,
            does_not,
            safe_for,
            empties,
            adds,
            makes,
            returns,
            may_return: _,
            in_map,
            of_result,
            facts,
            without_a_type: _,
            after_a_dot: _,
        } = self;
        let mut all: Vec<String> = passes.map_or(Vec::new(), passes_text);
        let concepts = |what: &str, concepts: &[Concept]| -> Vec<String> {
            let names = concepts.iter().map(|concept| concept.name());
            names.map(|name| format!("{what}({name})")).collect()
        };
        all.extend(concepts("safe_for", safe_for));
        all.extend(concepts("does_not", does_not));
        all.extend(empties.iter().map(|number| format!("empties({number})")));
        let adds = adds.iter();
        all.extend(adds.map(|(from, to)| format!("adds({from}).to({to})")));
        all.extend(makes.map(|ty| format!("makes({ty})")));
        // A number is safe everywhere, for example.
        all.extend(returns.map(|ty| format!("returns({ty})")));
        all.extend(in_map.map(|does| format!("in_map({does:?})")));
        all.extend(of_result.map(|does| format!("of_result({does:?})")));
        all.extend(facts.iter().map(|fact| match fact {
            CallFact::Escapes => "safe_in_url_query()".to_owned(),
            CallFact::GivesItself => "gives_itself()".to_owned(),
            other => format!("{other:?}"),
        }));
        all
    }

    /// Everything that it says, as somebody would write it down.
    pub(super) fn text(&self) -> Vec<String> {
        let does = self.does.iter();
        let does = does.map(|(concept, number)| format!("does({}, {number})", concept.name()));
        let mut all: Vec<String> = does.chain(self.risky()).collect();
        if !self.without_a_type.is_empty() {
            let names = self.without_a_type.join(", ");
            all.push(format!("also_without_a_type({names})"));
        }
        if self.after_a_dot {
            all.push("also_after_a_dot()".to_owned());
        }
        all
    }

    /// Whether something in it can hide a bug.
    #[doc(hidden)]
    pub fn can_hide(&self) -> bool {
        !self.risky().is_empty()
    }

    /// Something that zeroday does not read in its own files, where nobody would notice that it
    /// does nothing. `is_method` says whether the call has a value before the dot.
    pub(super) fn unread_in_ours(&self, is_method: bool) -> Option<&'static str> {
        let unread = [
            ("safe_for", !self.safe_for.is_empty()),
            ("does_not", !self.does_not.is_empty()),
            ("empties", !self.empties.is_empty()),
            ("adds", !self.adds.is_empty()),
            // What comes out of a function is only asked for by its last name. But a new request
            // can also be one out of its argument.
            (
                "passes",
                self.passes.is_some() && !is_method && !self.is(CallFact::NewRequest),
            ),
        ];
        unread
            .into_iter()
            .find_map(|(name, is_it)| is_it.then_some(name))
    }
}

/// How somebody writes down what comes out.
fn passes_text(passes: Passes) -> Vec<String> {
    match passes {
        Passes::Only(inputs) => {
            let numbers = inputs.numbers();
            numbers.map(|one| format!("passes_on({one})")).collect()
        }
        Passes::Nothing => vec!["passes_nothing_on()".to_owned()],
        other => vec![format!("passes({other:?})")],
    }
}
