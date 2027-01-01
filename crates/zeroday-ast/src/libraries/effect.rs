//! What one call does.

use std::fmt;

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
/// Talks to another server. The argument is its address.
pub const SEND_DATA: Concept = Concept::new("send-data");

/// What one call does. For a method, argument 0 is the value before the dot.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Effect {
    /// Which arguments are in the result. `None` if nobody knows.
    pub passes: Option<Passes>,
    /// What it does with an argument that rules care about.
    pub does: Vec<(Concept, usize)>,
    /// What our own files say that it does, but that is not so.
    pub does_not: Vec<Concept>,
    /// What its result is safe for.
    pub safe_for: Vec<Concept>,
    /// The arguments that are empty or have something new and safe in them after it.
    pub empties: Vec<usize>,
    /// The arguments that end up in another one, and that one.
    pub adds: Vec<(usize, usize)>,
    /// The type that comes out, if the name of the call does not say it.
    pub makes: Option<&'static str>,
    /// What it does if the value before the dot is a map.
    pub in_map: Option<InMap>,
    /// What it does if the value before the dot is a `Result` or an `Option`.
    pub of_result: Option<OfResult>,
    /// Everything else.
    pub facts: Vec<CallFact>,
    /// See [`Effect::also_without_a_type`].
    pub without_a_type: &'static [&'static str],
    /// See [`also_after_a_dot`].
    pub after_a_dot: bool,
}

/// A call that does something with one of its arguments.
pub fn does(concept: Concept, argument: usize) -> Effect {
    Effect {
        does: vec![(concept, argument)],
        ..Effect::default()
    }
}

/// A call that sends data to another server, whose address is this argument.
pub fn sends_to(argument: usize) -> Effect {
    does(SEND_DATA, argument)
}

/// A call that does not do this, although our own files say so.
pub fn does_not(concept: Concept) -> Effect {
    Effect {
        does_not: vec![concept],
        ..Effect::default()
    }
}

/// A call with only this argument in its result. For several, combine them with [`Effect::and`].
#[track_caller]
pub fn passes_on(argument: usize) -> Effect {
    passes(Passes::Only(Inputs::one(argument)))
}

/// A call with a result that has nothing of its arguments in it, such as one that counts.
pub fn passes_nothing_on() -> Effect {
    passes(Passes::Nothing)
}

/// A call with a result that can do no harm where a program does this. A text that is safe for a
/// command in a database can still be a bad address.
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
/// something new there.
pub fn empties(argument: usize) -> Effect {
    Effect {
        empties: vec![argument],
        ..Effect::default()
    }
}

/// A call that puts this argument into another one, as in `adds(1).to(0)` for `list.push(name)`.
/// All other arguments stay as they are.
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
    pub fn is(&self, fact: CallFact) -> bool {
        self.facts.contains(&fact)
    }

    /// Whether one of these is so for it.
    pub fn is_any(&self, facts: &[CallFact]) -> bool {
        facts.iter().any(|&fact| self.is(fact))
    }

    /// All of this, and what the other one says. With two times [`passes_on`], both arguments come
    /// out. If they contradict each other, the first one counts.
    pub fn and(mut self, other: Effect) -> Self {
        self.join(&other);
        self
    }

    /// The name of the method is enough if nobody knows the type of the value, in a project that
    /// uses a library with one of these words in its name. Most connections to a database come out
    /// of a pool, and then nobody writes down their type.
    pub fn also_without_a_type(mut self, libraries: &'static [&'static str]) -> Self {
        self.without_a_type = libraries;
        self
    }

    /// Only what cannot hide a bug.
    pub(super) fn strict(self) -> Self {
        Effect {
            does: self.does,
            without_a_type: self.without_a_type,
            ..Effect::default()
        }
    }

    /// Adds what somebody else said about the same call.
    pub(super) fn join(&mut self, other: &Effect) {
        self.passes = match (self.passes, other.passes) {
            (Some(Passes::Only(some)), Some(Passes::Only(more))) => {
                Some(Passes::Only(some.and(more)))
            }
            (passes, other) => passes.or(other),
        };
        self.makes = self.makes.or(other.makes);
        self.in_map = self.in_map.or(other.in_map);
        self.of_result = self.of_result.or(other.of_result);
        self.does.extend(&other.does);
        self.does_not.extend(&other.does_not);
        self.safe_for.extend(&other.safe_for);
        self.empties.extend(&other.empties);
        self.adds.extend(&other.adds);
        self.facts.extend(&other.facts);
    }
}

/// Everything in it that can hide a bug if it is wrong, as in `passes_on(0) safe_for(run-sql)`.
impl fmt::Display for Effect {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let mut parts = Vec::new();
        match self.passes {
            Some(Passes::Only(inputs)) => {
                parts.extend(
                    inputs
                        .numbers()
                        .map(|number| format!("passes_on({number})")),
                );
            }
            Some(Passes::Nothing) => parts.push("passes_nothing_on()".to_owned()),
            Some(other) => parts.push(format!("passes({other:?})")),
            None => {}
        }
        let concepts = |what: &str, all: &[Concept]| -> Vec<String> {
            let names = all.iter().map(|concept| concept.name());
            names.map(|name| format!("{what}({name})")).collect()
        };
        parts.extend(concepts("safe_for", &self.safe_for));
        parts.extend(concepts("does_not", &self.does_not));
        let empties = self.empties.iter();
        parts.extend(empties.map(|number| format!("empties({number})")));
        let adds = self.adds.iter();
        parts.extend(adds.map(|(from, to)| format!("adds({from}).to({to})")));
        parts.extend(self.facts.iter().map(|fact| match fact {
            CallFact::Escapes => "safe_in_url_query()".to_owned(),
            other => format!("{other:?}"),
        }));
        f.write_str(&parts.join(" "))
    }
}
