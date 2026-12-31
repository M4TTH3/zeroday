//! Whether two pieces of code stand for the same value.

use zeroday_ast::{Gives, Literal};

use crate::{Code, Kind};

/// How many parts to compare. Real values have a few.
const MAX_PARTS: usize = 1_000;

/// What each function of `Duration` counts in, in billionths of a second.
const DURATIONS: &[(&str, u128)] = &[
    ("from_nanos", 1),
    ("from_micros", 1_000),
    ("from_millis", 1_000_000),
    ("from_secs", 1_000_000_000),
    ("from_mins", 60_000_000_000),
    ("from_hours", 3_600_000_000_000),
];

/// What is known about two values without a look at their parts.
enum Compared<'a> {
    Same,
    Different,
    Unknown,
    /// They are the same if all of these are. If `is_exact`, they are different if one of them is.
    Parts {
        pairs: Vec<(Code<'a>, Code<'a>)>,
        is_exact: bool,
    },
}

impl<'a> Code<'a> {
    /// Whether this code always gives the same value as some other code. It looks up constants and
    /// variables without `mut`, so `Duration::from_secs(60)`, `Duration::from_secs(MINUTE)` and a
    /// constant with one of them are the same. `None` if nobody can know.
    ///
    /// ```
    /// use zeroday_sdk::{Code, Kind, ProjectCx};
    ///
    /// /// Constants with the same name in several files that do not say the same.
    /// fn drifted<'a>(cx: &ProjectCx<'a>) -> Vec<(Code<'a>, Code<'a>)> {
    ///     let all = cx.find(|code| matches!(code.kind(), Kind::Global { .. }));
    ///     let pairs = all.iter().flat_map(|a| all.iter().map(move |b| (*a, *b)));
    ///     pairs
    ///         .filter(|(a, b)| a.name() == b.name() && a.is_same_value(*b) == Some(false))
    ///         .collect()
    /// }
    /// ```
    ///
    /// It knows numbers, texts, letters, variants, structs, tuples and arrays, and `&`, `*` and
    /// `.clone()` make no difference. What somebody can change, such as a `static mut`, is `None`.
    ///
    /// A call can give something else each time, so two calls of `now()` are `None`. Only what a
    /// constant is made with, `Duration` and `String::new()` always give the same. After
    /// `let start = now(); let first = &start;`, `first` and `start` are the same, because that is one
    /// call.
    pub fn is_same_value(self, other: Code<'a>) -> Option<bool> {
        let mut todo = vec![(self, other, true)];
        let mut is_known = true;
        for _ in 0..MAX_PARTS {
            let Some((a, b, is_exact)) = todo.pop() else {
                return is_known.then_some(true);
            };
            let ((a, names), (b, other_names)) = (a.fixed_with_names(), b.fixed_with_names());
            let is_one_of = |name: &Code<'a>, all: &[Code<'a>]| {
                all.iter().any(|other| name.is_same_fixed_variable(*other))
            };
            if names.iter().any(|name| is_one_of(name, &other_names)) {
                continue;
            }
            match compare(a, b) {
                Compared::Same => {}
                Compared::Different if is_exact => return Some(false),
                Compared::Different | Compared::Unknown => is_known = false,
                Compared::Parts {
                    pairs,
                    is_exact: is_exact_here,
                } => {
                    let is_exact = is_exact && is_exact_here;
                    todo.extend(pairs.into_iter().map(|(a, b)| (a, b, is_exact)));
                }
            }
        }
        None
    }

    /// What a constant or a variable stands for, without `&` and `.clone()`. It stops at a name with
    /// several values, such as one for each system.
    fn fixed(self) -> Code<'a> {
        self.fixed_with_names().0
    }

    /// The same, with all variables that have this value on the way.
    fn fixed_with_names(self) -> (Code<'a>, Vec<Code<'a>>) {
        /// How many names to go through. Real code has a few.
        const MAX: usize = 50;

        let mut at = self;
        let mut to_string = None;
        let mut names = Vec::new();
        for _ in 0..MAX {
            if to_string.is_none() && matches!(at.kind(), Kind::Path { .. }) {
                names.push(at);
            }
            let next = match *at.kind() {
                Kind::Borrow { value, .. } => Some(at.at(value)),
                Kind::Unary { op, value } if at.text_of(op) == "*" => Some(at.at(value)),
                // What is in a `RefCell` can be something else the next time.
                Kind::MethodCall { .. } if at.name() == "borrow" => None,
                Kind::MethodCall { receiver, .. } if at.gives() == Some(Gives::Same) => {
                    if at.name() == "to_string" {
                        to_string.get_or_insert(at);
                    }
                    Some(at.at(receiver))
                }
                Kind::Block {
                    value: Some(value),
                    ref body,
                    ..
                } if body.is_empty() => Some(at.at(value)),
                Kind::Global { mutable: false, .. } => at.value(),
                Kind::Path { .. } => match at.fixed_values()[..] {
                    [value] if !value.is_in_trait() && at.is_whole_value() => Some(value),
                    _ => None,
                },
                _ => None,
            };
            match next {
                Some(next) => at = next,
                None => break,
            }
        }
        // `1.to_string()` is no number any more.
        let at = match to_string {
            Some(call) if at.only_text().is_none() => call,
            _ => at,
        };
        (at, names)
    }

    /// The number of a letter such as `'a'`, `b'/'` and `'\u{61}'`.
    fn letter(self) -> Option<u32> {
        let is_letter = matches!(self.kind(), Kind::Literal(Literal::Char));
        let text = self.text().trim_start_matches('b');
        let text = text.strip_prefix('\'')?.strip_suffix('\'')?;
        let text = crate::texts::unescape(text);
        let mut letters = text.chars().map(u32::from);
        let letter = letters.next().filter(|_| is_letter)?;
        letters.next().is_none().then_some(letter)
    }

    /// The same as [`Code::number`], and also for a `b'/'`, which is a number too.
    fn number_or_byte(self) -> Option<u128> {
        let byte = || self.letter().filter(|_| self.is_byte()).map(u128::from);
        self.number().or_else(byte)
    }

    fn is_byte(self) -> bool {
        self.text().starts_with("b'")
    }

    /// Not for the `a` in `let Some(a) = b`, which is only a part of the `b`.
    fn is_whole_value(self) -> bool {
        self.created_by().is_none() || self.only_value().is_some()
    }

    /// Whether this is the value of a constant of a trait. Each type can have its own.
    pub(crate) fn is_in_trait(self) -> bool {
        let around = self.around().nth(1).map(Code::kind);
        matches!(around, Some(Kind::Interface { .. }))
    }

    /// Whether this is in a constant, where a call always gives the same.
    fn is_in_constant(self) -> bool {
        let mut around = self.around();
        let last = around.find(|code| {
            let kind = code.kind();
            matches!(
                kind,
                Kind::Global { .. } | Kind::Function { .. } | Kind::Closure { .. }
            )
        });
        last.is_some_and(|code| {
            let is_constant = matches!(code.kind(), Kind::Global { mutable: false, .. });
            // A `static` can have something like an `AtomicU8`, or a `LazyLock`.
            let start = code.text().trim_start_matches("pub").trim_start();
            is_constant && !start.starts_with("static")
        })
    }

    /// The only text that this can be.
    fn only_text(self) -> Option<String> {
        let is_text = matches!(
            self.kind(),
            Kind::Literal(Literal::Text) | Kind::Macro { .. } | Kind::Binary { .. }
        );
        let mut texts = match is_text {
            true => self.possible_texts(),
            false => return None,
        };
        let text = texts.pop().filter(|_| texts.is_empty())?;
        (!text.contains(crate::UNKNOWN)).then_some(text)
    }

    /// How long `Duration::from_secs(60)` is.
    fn duration(self) -> Option<u128> {
        let is_duration = || self.is_from("std::time") || self.is_from("core::time");
        let mut units = DURATIONS.iter();
        let (_, unit) = units.find(|(name, _)| *name == self.name())?;
        let number = self.arg(0).filter(|_| is_duration())?.number()?;
        number.checked_mul(*unit)
    }

    /// Whether this is a variant or a struct with something in it, such as `Some(1)`.
    fn is_made_of_parts(self) -> bool {
        if matches!(self.name(), "Err" | "Ok" | "Some") {
            return true;
        }
        let definitions = self.definitions();
        let is_type =
            |code: &Code| matches!(code.kind(), Kind::Variant { .. } | Kind::TypeDef { .. });
        !definitions.is_empty() && definitions.iter().all(is_type)
    }

    /// Whether two names stand for the same thing. `None` if nobody knows, as with an own name for
    /// something of a library.
    fn is_same_name(self, other: Code<'a>) -> Option<bool> {
        let (own, others) = (self.definitions(), other.definitions());
        if !own.is_empty() || !others.is_empty() {
            let is_variant = |code: &Code| matches!(code.kind(), Kind::Variant { .. });
            let is_sure = own.iter().chain(&others).all(is_variant);
            return match own == others {
                true => Some(true),
                false => (is_sure && !own.is_empty() && !others.is_empty()).then_some(false),
            };
        }
        let (own, others) = (self.full_names(), other.full_names());
        (own.len() == 1 && own == others).then_some(true)
    }
}

fn compare<'a>(a: Code<'a>, b: Code<'a>) -> Compared<'a> {
    let known = |is_same: bool| match is_same {
        true => Compared::Same,
        false => Compared::Different,
    };
    if let (Some(a), Some(b)) = (a.number_or_byte(), b.number_or_byte()) {
        return known(a == b);
    }
    if let (Some(a), Some(b)) = (a.duration(), b.duration()) {
        return known(a == b);
    }
    if let (Some(a), Some(b)) = (a.only_text(), b.only_text()) {
        return known(a == b);
    }
    let all = |a: Vec<Code<'a>>, b: Vec<Code<'a>>, is_exact| match a.len() == b.len() {
        true => Compared::Parts {
            pairs: a.into_iter().zip(b).collect(),
            is_exact,
        },
        false if is_exact => Compared::Different,
        false => Compared::Unknown,
    };
    match (a.kind(), b.kind()) {
        (Kind::Literal(one), Kind::Literal(other)) => match one == other {
            true => compare_literals(a, b, one),
            false => Compared::Different,
        },
        (Kind::List { .. }, Kind::List { .. }) => all(a.parts(), b.parts(), true),
        (Kind::Repeat { item, count }, Kind::Repeat { item: i, count: c }) => {
            let codes = |code: Code<'a>, all: [_; 2]| all.map(|node| code.at(node)).to_vec();
            all(codes(a, [*item, *count]), codes(b, [*i, *c]), true)
        }
        (Kind::Unary { op, value }, Kind::Unary { op: o, value: v })
            if a.text_of(*op) == b.text_of(*o) =>
        {
            compare_signs(a.text_of(*op), a.at(*value), b.at(*v))
        }
        (Kind::Cast { value, ty }, Kind::Cast { value: v, ty: t })
            if a.at(*ty).text() == b.at(*t).text() =>
        {
            all(vec![a.at(*value)], vec![b.at(*v)], false)
        }
        (
            Kind::Binary { op, left, right },
            Kind::Binary {
                op: o,
                left: l,
                right: r,
            },
        ) if a.text_of(*op) == b.text_of(*o) => {
            let is_fixed = a.is_in_constant() || b.is_in_constant();
            match is_fixed {
                true => all(
                    vec![a.at(*left), a.at(*right)],
                    vec![b.at(*l), b.at(*r)],
                    false,
                ),
                false => Compared::Unknown,
            }
        }
        (Kind::New { .. }, Kind::New { .. }) => compare_structs(a, b),
        (Kind::Path { .. }, Kind::Path { .. }) => compare_names(a, b),
        (Kind::Call { .. }, Kind::Call { .. }) => {
            let is_exact = a.is_made_of_parts() && b.is_made_of_parts();
            let is_new = |code: Code| {
                code.args().is_empty()
                    && ["String", "Vec"]
                        .iter()
                        .any(|ty| code.is_named(&format!("{ty}::new")))
            };
            let is_fixed =
                is_exact || a.is_in_constant() || b.is_in_constant() || is_new(a) && is_new(b);
            match a.is_same_name(b) {
                Some(true) if is_fixed => all(a.args(), b.args(), is_exact),
                Some(false) if is_exact => Compared::Different,
                _ => Compared::Unknown,
            }
        }
        // `Some(1)` and `None`
        (Kind::Call { .. }, Kind::Path { .. }) | (Kind::Path { .. }, Kind::Call { .. }) => {
            let is_option = |code: Code| matches!(code.name(), "None" | "Some");
            let is_other = is_option(a) && is_option(b) || a.is_same_name(b) == Some(false);
            match is_other {
                true => Compared::Different,
                false => Compared::Unknown,
            }
        }
        _ => Compared::Unknown,
    }
}

/// For the `a` and `b` in `-a` and `-b`, or with another sign.
fn compare_signs<'a>(sign: &str, a: Code<'a>, b: Code<'a>) -> Compared<'a> {
    let both = |is: fn(&Kind) -> bool| [a, b].iter().all(|side| is(side.fixed().kind()));
    let is_bool = both(|kind| matches!(kind, Kind::Literal(Literal::Bool)));
    let is_name = both(|kind| matches!(kind, Kind::Path { .. }));
    // What `!0` is depends on the type.
    match sign != "!" || is_bool || is_name {
        true => Compared::Parts {
            pairs: vec![(a, b)],
            is_exact: both(|kind| matches!(kind, Kind::Literal(_))),
        },
        false => Compared::Unknown,
    }
}

/// For what is no whole number and no text: `true`, `'a'` and `0.5`.
fn compare_literals<'a>(a: Code, b: Code, kind: &Literal) -> Compared<'a> {
    let is_same = match kind {
        Literal::Number => {
            let number = |code: Code| {
                let text = code.text().replace('_', "");
                let text = text.trim_end_matches("f32").trim_end_matches("f64");
                text.parse::<f64>().ok()
            };
            number(a).zip(number(b)).map(|(a, b)| a == b)
        }
        Literal::Bool => Some(a.text() == b.text()),
        // `b'a'` and `'a'` are of other types.
        Literal::Char if a.is_byte() != b.is_byte() => None,
        Literal::Char => a.letter().zip(b.letter()).map(|(a, b)| a == b),
        // One of them has something in it that we cannot read.
        Literal::Text => (a.text() == b.text()).then_some(true),
    };
    match is_same {
        Some(true) => Compared::Same,
        Some(false) => Compared::Different,
        None => Compared::Unknown,
    }
}

/// For `Point { x: 1, y }`, where the order of the fields does not matter.
fn compare_structs<'a>(a: Code<'a>, b: Code<'a>) -> Compared<'a> {
    let (Some(own), Some(others)) = (a.fields_of_new(), b.fields_of_new()) else {
        return Compared::Unknown;
    };
    match a.is_same_name(b) {
        Some(true) => {}
        Some(false) => return Compared::Different,
        None => return Compared::Unknown,
    }
    let pairs = own.iter().filter_map(|&(name, value)| {
        let other = others.iter().find(|(other, _)| *other == name)?;
        Some((value, other.1))
    });
    let pairs: Vec<_> = pairs.collect();
    match pairs.len() == own.len() && own.len() == others.len() {
        true => Compared::Parts {
            pairs,
            is_exact: true,
        },
        false => Compared::Unknown,
    }
}

/// For two names that nobody could look up, such as variants, variables and constants of a library.
fn compare_names<'a>(a: Code, b: Code) -> Compared<'a> {
    let is_none = |code: Code| code.name() == "None" && code.definitions().is_empty();
    if is_none(a) && is_none(b) {
        return Compared::Same;
    }
    // Somebody can write to a `static mut` in between.
    let can_change = |code: Code| {
        let is_mutable = |one: &Code| matches!(one.kind(), Kind::Global { mutable: true, .. });
        code.definitions().iter().any(is_mutable)
    };
    if can_change(a) || can_change(b) {
        return Compared::Unknown;
    }
    let is_variable = |code: Code| code.created_by().is_some();
    let is_same = match (is_variable(a), is_variable(b)) {
        (false, false) => a.is_same_name(b),
        (true, true) => a.is_same_fixed_variable(b).then_some(true),
        _ => None,
    };
    match is_same {
        Some(true) => Compared::Same,
        Some(false) => Compared::Different,
        None => Compared::Unknown,
    }
}

impl<'a> Code<'a> {
    /// Whether both are the same variable, and nothing can change it in between.
    fn is_same_fixed_variable(self, other: Code<'a>) -> bool {
        let versions = |code: Code| {
            let names = &code.source().names;
            let all = names.versions_of(code.place.node);
            all.map(|one| names.created_at(one)).collect::<Vec<_>>()
        };
        let own = versions(self);
        let is_fixed =
            |created: Code| matches!(created.kind(), Kind::Binding { mutable: false, .. });
        self.place.file == other.place.file
            && own.len() == 1
            && own == versions(other)
            && own.iter().all(|&node| is_fixed(self.at(node)))
            && !self.is_mutable_reference()
    }

    /// Each field of a `Point { x: 1, y }` with its value. `None` if there is a `..base`.
    fn fields_of_new(self) -> Option<Vec<(&'a str, Code<'a>)>> {
        let Kind::New {
            fields, base: None, ..
        } = self.kind()
        else {
            return None;
        };
        let fields = fields.iter().map(|&field| self.at(field));
        Some(fields.map(Code::name_and_value).collect())
    }

    /// The `x` and the `1` in `Point { x: 1 }`. For a short `Point { x }`, the value is the `x` too.
    pub(crate) fn name_and_value(self) -> (&'a str, Code<'a>) {
        (self.name(), self.value().unwrap_or(self))
    }
}
