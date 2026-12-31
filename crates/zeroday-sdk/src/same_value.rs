//! Whether two pieces of code stand for the same value.

mod types;

use zeroday_ast::{Gives, Literal};

use crate::maximums::start;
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

/// The methods that say how long a `Duration` is, in billionths of a second.
const UNITS: &[(&str, u128)] = &[
    ("as_nanos", 1),
    ("as_micros", 1_000),
    ("as_millis", 1_000_000),
    ("as_secs", 1_000_000_000),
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

/// Two values that have to be the same.
struct Pair<'a> {
    a: Code<'a>,
    b: Code<'a>,
    /// Whether the whole value is another one if these are.
    is_exact: bool,
    /// Whether they are for values of two types. Then `Table::new()` is something else for each.
    has_two_types: bool,
}

impl<'a> Pair<'a> {
    /// Whether these are not two numbers of different types. `7 / 2` and `7.0 / 2.0` are not the
    /// same, and `0.1_f32 as f64` has lost more than `0.1_f64 as f64`.
    fn fits_numbers(&self, a: Code<'a>, b: Code<'a>) -> bool {
        let is_whole = |code: Code| code.whole_number().is_some();
        let is_number = |code: Code| is_whole(code) || code.fraction().is_some();
        if !is_number(a) || !is_number(b) {
            return true;
        }
        let ty = |code: Code<'a>, fixed: Code<'a>| {
            let ty = code.type_of().or_else(|| fixed.type_of());
            ty.map(|ty| ty.name)
        };
        let (own, others) = (ty(self.a, a), ty(self.b, b));
        match (is_whole(a), is_whole(b)) {
            // `add(b' ')` and `add(32)` are the same.
            (true, true) => own.is_none() || others.is_none() || own == others,
            (false, false) => own == others,
            _ => false,
        }
    }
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
    ///
    /// The types count too. Nobody knows if `size_of::<Head>()` and `size_of::<Foot>()` are the same,
    /// so that is `None`. For a plain number they make no difference, so `1_u8` and `1_u32` are the
    /// same. That is not so if something is computed with it: `0.1_f32 as f64` and
    /// `0.1_f64 as f64` are `None`, and so is `1 << 31` in an `i32` and in a `u32`.
    pub fn is_same_value(self, other: Code<'a>) -> Option<bool> {
        let mut todo = vec![Pair {
            a: self,
            b: other,
            is_exact: true,
            has_two_types: false,
        }];
        let mut is_known = true;
        for _ in 0..MAX_PARTS {
            let Some(pair) = todo.pop() else {
                return is_known.then_some(true);
            };
            let (a, names) = pair.a.fixed_with_names();
            let (b, other_names) = pair.b.fixed_with_names();
            let is_one_of = |name: &Code<'a>, all: &[Code<'a>]| {
                all.iter().any(|other| name.is_same_fixed_variable(*other))
            };
            if names.iter().any(|name| is_one_of(name, &other_names)) {
                continue;
            }
            let types = pair.a.declared_type().zip(pair.b.declared_type());
            let has_two_types = types.map_or(pair.has_two_types, |(a, b)| !a.has_same_types(b));
            let compared = match pair.is_exact || pair.fits_numbers(a, b) {
                true => compare(a, b, has_two_types),
                false => Compared::Unknown,
            };
            match compared {
                Compared::Same => {}
                Compared::Different if pair.is_exact => return Some(false),
                Compared::Different | Compared::Unknown => is_known = false,
                Compared::Parts { pairs, is_exact } => {
                    let is_exact = is_exact && pair.is_exact;
                    todo.extend(pairs.into_iter().map(|(a, b)| Pair {
                        a,
                        b,
                        is_exact,
                        has_two_types,
                    }));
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
                    [value] if value.is_in_trait() || value.has_open_types() => None,
                    [value] if at.is_whole_value() => Some(value),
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
        self.number()
            .or_else(byte)
            .or_else(|| self.count_of_duration())
    }

    /// The same with whether it is below zero, for a `-1`.
    fn whole_number(self) -> Option<(bool, u128)> {
        let (is_negative, number) = self.without_minus();
        let number = number.number_or_byte()?;
        Some((is_negative && number > 0, number))
    }

    /// The number in `0.5`, `1e3` or `-0.5`.
    fn fraction(self) -> Option<f64> {
        let (is_negative, number) = self.without_minus();
        if !matches!(number.kind(), Kind::Literal(Literal::Number)) {
            return None;
        }
        let text = number.text().replace('_', "");
        let text = text.trim_end_matches("f32").trim_end_matches("f64");
        let number = text.parse::<f64>().ok()?;
        Some(if is_negative { -number } else { number })
    }

    fn without_minus(self) -> (bool, Code<'a>) {
        match *self.kind() {
            Kind::Unary { op, value } if self.text_of(op) == "-" => (true, self.at(value).fixed()),
            _ => (false, self),
        }
    }

    /// What is in a `b"ab"`.
    fn bytes(self) -> Option<String> {
        let is_text = matches!(self.kind(), Kind::Literal(Literal::Text));
        let text = self
            .quoted()
            .filter(|_| is_text && self.text().starts_with('b'))?;
        Some(match self.text().starts_with("br") {
            true => text.to_owned(),
            false => crate::texts::unescape(text),
        })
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
        // A `static` can have something like an `AtomicU8`, or a `LazyLock`.
        last.is_some_and(|code| {
            matches!(code.kind(), Kind::Global { mutable: false, .. }) && !code.is_static()
        })
    }

    /// Whether this is a `static`, also a `pub(crate) static`.
    fn is_static(self) -> bool {
        let words = self.source().tree.tokens(self.span()).iter();
        let mut words = words.map(|word| self.text_of(*word));
        words.find(|word| matches!(*word, "const" | "static")) == Some("static")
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

    /// The number in `Duration::from_secs(5).as_millis()`.
    fn count_of_duration(self) -> Option<u128> {
        let receiver = self.receiver()?;
        let mut units = UNITS.iter();
        let (_, unit) = units.find(|(name, _)| *name == self.name())?;
        Some(receiver.fixed().duration()? / unit)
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

fn compare<'a>(a: Code<'a>, b: Code<'a>, has_two_types: bool) -> Compared<'a> {
    let known = |is_same: bool| match is_same {
        true => Compared::Same,
        false => Compared::Different,
    };
    let numbers = (a.whole_number(), b.whole_number());
    if let (Some(own), Some(other)) = numbers {
        return match has_two_types && (a.needs_type() || b.needs_type()) {
            true => Compared::Unknown,
            false => known(own == other),
        };
    }
    if let (Some(a), Some(b)) = (a.fraction(), b.fraction()) {
        // There is a `-0.0` too, and somebody can see the difference.
        return match a == b && a.is_sign_negative() != b.is_sign_negative() {
            true => Compared::Unknown,
            false => known(a == b),
        };
    }
    if let (Some(a), Some(b)) = (a.duration(), b.duration()) {
        return known(a == b);
    }
    let texts = a.only_text().zip(b.only_text());
    if let Some((a, b)) = texts.or_else(|| a.bytes().zip(b.bytes())) {
        return known(a == b);
    }
    match (a.kind(), b.kind()) {
        (Kind::Literal(one), Kind::Literal(other)) => match one == other {
            true => compare_literals(a, b, one),
            false => Compared::Different,
        },
        (Kind::List { .. }, Kind::List { .. }) => parts(a.parts(), b.parts(), true),
        (Kind::Repeat { item, count }, Kind::Repeat { item: i, count: c }) => {
            let codes = |code: Code<'a>, all: [_; 2]| all.map(|node| code.at(node)).to_vec();
            parts(codes(a, [*item, *count]), codes(b, [*i, *c]), true)
        }
        (Kind::Unary { op, value }, Kind::Unary { op: o, value: v })
            if a.text_of(*op) == b.text_of(*o) =>
        {
            compare_signs(a.text_of(*op), a.at(*value), b.at(*v))
        }
        (Kind::Cast { value, .. }, Kind::Cast { value: v, .. }) if a.has_same_types(b) => {
            parts(vec![a.at(*value)], vec![b.at(*v)], false)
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
            // A `1 << 31` is no number for an `i32`, and it is one for a `u32`.
            let has_one_type = !has_two_types && numbers == (None, None);
            match is_fixed && has_one_type {
                true => parts(
                    vec![a.at(*left), a.at(*right)],
                    vec![b.at(*l), b.at(*r)],
                    false,
                ),
                false => Compared::Unknown,
            }
        }
        (Kind::New { .. }, Kind::New { .. }) => compare_structs(a, b),
        (Kind::Path { .. }, Kind::Path { .. }) => compare_names(a, b, has_two_types),
        (Kind::Call { .. }, Kind::Call { .. }) => compare_calls(a, b, has_two_types),
        (Kind::MethodCall { .. }, Kind::MethodCall { .. }) => compare_methods(a, b, has_two_types),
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

fn parts<'a>(a: Vec<Code<'a>>, b: Vec<Code<'a>>, is_exact: bool) -> Compared<'a> {
    match a.len() == b.len() {
        true => Compared::Parts {
            pairs: a.into_iter().zip(b).collect(),
            is_exact,
        },
        false if is_exact => Compared::Different,
        false => Compared::Unknown,
    }
}

fn compare_calls<'a>(a: Code<'a>, b: Code<'a>, has_two_types: bool) -> Compared<'a> {
    let is_exact = a.is_made_of_parts() && b.is_made_of_parts();
    let is_new = |code: Code| {
        let mut names = ["String", "Vec"].iter();
        code.args().is_empty() && names.any(|ty| code.is_named(&format!("{ty}::new")))
    };
    let is_empty = is_new(a) && is_new(b);
    let is_fixed = is_exact || a.is_in_constant() || b.is_in_constant() || is_empty;
    match a.is_same_name(b) {
        Some(true) if is_exact || is_empty => parts(a.args(), b.args(), is_exact),
        Some(true) if is_fixed && a.fits_types(b, has_two_types) => {
            parts(a.args(), b.args(), false)
        }
        Some(false) if is_exact => Compared::Different,
        _ => Compared::Unknown,
    }
}

/// For `SET.add(b' ')` and `Duration::from_secs(5).as_secs_f64()`.
fn compare_methods<'a>(a: Code<'a>, b: Code<'a>, has_two_types: bool) -> Compared<'a> {
    let (Some(own), Some(other)) = (a.receiver(), b.receiver()) else {
        return Compared::Unknown;
    };
    let is_duration = |code: Code| code.fixed().duration().is_some();
    let is_fixed =
        a.is_in_constant() || b.is_in_constant() || is_duration(own) && is_duration(other);
    // The `leading_zeros()` of a `u8` and of a `u32` are not the same.
    let is_number = |code: Code| code.fixed().whole_number().is_some();
    let is_clear = !is_number(own) || own.type_of().is_some() && other.type_of().is_some();
    let is_same = a.name() == b.name() && a.definitions() == b.definitions();
    match is_fixed && is_clear && is_same && a.fits_types(b, has_two_types) {
        true => {
            let with = |receiver: Code<'a>, call: Code<'a>| [vec![receiver], call.args()].concat();
            parts(with(own, a), with(other, b), false)
        }
        false => Compared::Unknown,
    }
}

impl<'a> Code<'a> {
    /// Whether the types make no difference for two calls or names with one definition. A
    /// `Table::new()` gives something else for each type, also if only the constant around it says
    /// which one.
    fn fits_types(self, other: Code<'a>, has_two_types: bool) -> bool {
        let definitions = self.definitions();
        if !definitions.is_empty() && !definitions.iter().any(|one| one.is_for_many_types()) {
            return true;
        }
        let name = |code: Code<'a>| match *code.kind() {
            Kind::Call { callee, .. } => code.at(callee),
            _ => code,
        };
        let inputs = |code: Code<'a>| code.receiver().into_iter().chain(code.args());
        let mut inputs = inputs(self).zip(inputs(other));
        let is_same = |(a, b): (Code, Code)| match (a.type_of(), b.type_of()) {
            (Some(a), Some(b)) => a == b,
            _ => true,
        };
        !has_two_types
            && name(self).has_same_owner(name(other))
            && self.has_same_types(other)
            && inputs.all(is_same)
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

/// For what is no number and no text: `true` and `'a'`.
fn compare_literals<'a>(a: Code, b: Code, kind: &Literal) -> Compared<'a> {
    let is_same = match kind {
        Literal::Bool => Some(a.text() == b.text()),
        // `b'a'` and `'a'` are of other types.
        Literal::Char if a.is_byte() != b.is_byte() => None,
        Literal::Char => a.letter().zip(b.letter()).map(|(a, b)| a == b),
        // One of them has something in it that we cannot read.
        Literal::Number | Literal::Text => (a.text() == b.text()).then_some(true),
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
fn compare_names<'a>(a: Code<'a>, b: Code<'a>, has_two_types: bool) -> Compared<'a> {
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
        (false, false) => {
            let is_same = a.is_same_name(b);
            is_same.filter(|is| !is || a.fits_types(b, has_two_types))
        }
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

    /// Whether nothing can change a variable or a part of one.
    pub(crate) fn is_fixed_variable(self) -> bool {
        let start = start(self);
        start.is_same_fixed_variable(start)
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
