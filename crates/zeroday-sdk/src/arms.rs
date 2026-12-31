//! Which arms of a `match` can take a value.

use std::collections::HashSet;

use crate::{Code, Kind};

/// One step into a pattern, such as the first part of an `Err(..)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Step<'a> {
    /// The last name of what is taken apart. Empty for a tuple.
    of: &'a str,
    part: Part<'a>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Part<'a> {
    Number(usize),
    Field(&'a str),
}

/// What a pattern has at some place.
struct Taken<'a> {
    /// The pattern there, or `None` if it takes everything.
    pattern: Option<Code<'a>>,
    /// Whether it takes everything in the other parts too. Not for the `_` in `(1, _)`.
    is_sure: bool,
}

impl<'a> Code<'a> {
    /// The arms of this `match` that can take a variant such as `crate::Error::Io`, from top to
    /// bottom. That is each arm with its name, and each with a `_` or a variable where the variant
    /// would be. It stops after an arm that takes all that is left.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx, Kind};
    ///
    /// /// Every `match` that does nothing if the disk is full.
    /// fn forgotten<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let does_nothing = |arm: &Code| arm.body().is_some_and(|body| body.text() == "{}");
    ///     cx.find(|code| {
    ///         let arms = code.arms_for("crate::Error::DiskFull");
    ///         matches!(code.kind(), Kind::Match { .. }) && arms.iter().any(does_nothing)
    ///     })
    /// }
    /// ```
    ///
    /// The variant can be deeper in, as in `Err(Error::Io)` and `(_, Error::Io)`. To know where, at
    /// least one arm has to name a variant of the same enum, or the type of what is asked has to be
    /// clear. Otherwise this is empty, as for all other code.
    pub fn arms_for(self, variant: &str) -> Vec<Code<'a>> {
        self.run.check_own_name("arms_for", variant);
        let Some((name, _)) = variant.rsplit_once("::") else {
            return Vec::new();
        };
        let is_same_enum = |code: Code<'a>| code.is_variant_of(name);
        let mut places = self.places_with(is_same_enum);
        if let Kind::Match { on, .. } = *self.kind()
            && places.is_empty()
            && self.at(on).has_type(name)
        {
            places.push(Vec::new());
        }
        self.arms_that(&places, |pattern| pattern.pattern_name().is_named(variant))
    }

    /// The arms of this `match` that take the variants that no arm names, such as `_`, `other`, and
    /// the `Err(_)` below an `Err(Error::Io)`. With one of these, nobody has to look at this `match`
    /// again after somebody adds a variant.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx};
    ///
    /// /// Every arm that hides new states of an order.
    /// fn hiding<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let asks_for_state = |code: &Code| {
    ///         code.inside().any(|part| part.is_from("crate::order::State"))
    ///     };
    ///     let all = cx.find(|code| asks_for_state(&code));
    ///     all.into_iter().flat_map(Code::arms_for_others).collect()
    /// }
    /// ```
    ///
    /// `Option` and `Result` do not count, since they never get a new variant, and neither do numbers
    /// and texts. A variant of a library counts if it is written like `ErrorKind::NotFound` or
    /// `IpAddr::V4`. What comes after a `..` in a pattern does not count, because nobody knows which
    /// part that is.
    pub fn arms_for_others(self) -> Vec<Code<'a>> {
        let places = self.places_with(|code| code.is_variant());
        self.arms_that(&places, |_| false)
    }

    /// The arms that can take something at one of these places. `is_it` says so for a pattern that
    /// does not take everything.
    fn arms_that(
        self,
        places: &[Vec<Step<'a>>],
        is_it: impl Fn(Code<'a>) -> bool,
    ) -> Vec<Code<'a>> {
        let arms = self.arms();
        let mut found = HashSet::new();
        for place in places {
            for &(arm, pattern, has_guard) in &arms {
                let taken = pattern.taken_at(place).into_iter();
                let taken = taken.filter(|one| one.pattern.is_none_or(&is_it));
                let mut is_any = false;
                let mut is_all = false;
                for one in taken {
                    is_any = true;
                    is_all |= one.is_sure && one.pattern.is_none_or(Code::has_plain_parts);
                }
                if is_any {
                    found.insert(arm);
                }
                // Nothing is left for the next ones.
                if is_all && !has_guard {
                    break;
                }
            }
        }
        let arms = arms.into_iter().map(|(arm, ..)| arm);
        arms.filter(|arm| found.contains(arm)).collect()
    }

    /// Each arm of a `match`, with its pattern and whether it has an `if`.
    fn arms(self) -> Vec<(Code<'a>, Code<'a>, bool)> {
        let Kind::Match { arms, .. } = self.kind() else {
            return Vec::new();
        };
        let arms = arms.iter().map(|&arm| self.at(arm));
        let arms = arms.filter_map(|arm| match *arm.kind() {
            Kind::Arm { pattern, guard, .. } => Some((arm, arm.at(pattern), guard.is_some())),
            _ => None,
        });
        arms.collect()
    }

    /// Where the arms of this `match` have a name that `is_it` accepts.
    fn places_with(self, is_it: impl Fn(Code<'a>) -> bool) -> Vec<Vec<Step<'a>>> {
        let mut seen = HashSet::new();
        let mut found = Vec::new();
        for (_, pattern, _) in self.arms() {
            let mut todo = vec![(pattern, Vec::new())];
            while let Some((pattern, place)) = todo.pop() {
                let pattern = pattern.without_brackets();
                match pattern.kind() {
                    Kind::AnyOf { options } => {
                        let options = options.iter().map(|&option| pattern.at(option));
                        todo.extend(options.map(|option| (option, place.clone())));
                    }
                    Kind::Binding { inner, .. } => {
                        todo.extend(inner.map(|inner| (pattern.at(inner), place)));
                    }
                    Kind::Pattern { .. } | Kind::Path { .. } => {
                        for (step, part) in pattern.steps() {
                            let mut place = place.clone();
                            place.push(step);
                            todo.push((part, place));
                        }
                        if is_it(pattern.pattern_name()) && seen.insert(place.clone()) {
                            found.push(place);
                        }
                    }
                    _ => {}
                }
            }
        }
        found
    }

    /// The parts of a pattern before a `..`, and how to get to them.
    fn steps(self) -> Vec<(Step<'a>, Code<'a>)> {
        let Kind::Pattern { path, parts } = self.kind() else {
            return Vec::new();
        };
        let of = path.map_or("", |path| self.at(path).name());
        let parts = parts.iter().map(|&part| self.at(part));
        let parts = parts.take_while(|part| part.text() != "..").enumerate();
        let parts = parts.map(|(number, part)| match *part.kind() {
            Kind::Named { value, .. } => {
                let part_name = Part::Field(part.name());
                (
                    Step {
                        of,
                        part: part_name,
                    },
                    part.at(value),
                )
            }
            _ => {
                let part_name = Part::Number(number);
                (
                    Step {
                        of,
                        part: part_name,
                    },
                    part,
                )
            }
        });
        parts.collect()
    }

    /// What this pattern has at a place. Empty if it never fits something with that place.
    fn taken_at(self, place: &[Step<'a>]) -> Vec<Taken<'a>> {
        let mut found = Vec::new();
        let mut todo = vec![(self, 0, true)];
        while let Some((pattern, depth, is_sure)) = todo.pop() {
            let pattern = pattern.without_brackets();
            match pattern.kind() {
                Kind::AnyOf { options } => {
                    let options = options.iter().map(|&option| pattern.at(option));
                    todo.extend(options.map(|option| (option, depth, is_sure)));
                }
                Kind::Binding {
                    inner: Some(inner), ..
                } => todo.push((pattern.at(*inner), depth, is_sure)),
                _ if pattern.takes_all() => found.push(Taken {
                    pattern: None,
                    is_sure,
                }),
                _ if depth == place.len() => found.push(Taken {
                    pattern: Some(pattern),
                    is_sure,
                }),
                Kind::Pattern { path, parts } => {
                    let step = place[depth];
                    if path.map_or("", |path| pattern.at(path).name()) != step.of {
                        continue;
                    }
                    let steps = pattern.steps();
                    let is_other =
                        |(other, part): &(Step, Code)| *other == step || part.takes_all();
                    let is_sure = is_sure && steps.iter().all(is_other);
                    match steps.into_iter().find(|(other, _)| *other == step) {
                        Some((_, part)) => todo.push((part, depth + 1, is_sure)),
                        // It is in the `..`. After that, nobody knows how the others are counted.
                        None if parts.iter().any(|&part| pattern.at(part).text() == "..") => {
                            let is_last = parts.last().map(|&part| pattern.at(part).text());
                            found.push(Taken {
                                pattern: None,
                                is_sure: is_sure && is_last == Some(".."),
                            });
                        }
                        None => {}
                    }
                }
                _ => {}
            }
        }
        found
    }

    /// Whether this is a `_` or a variable, also as `&_`.
    fn takes_all(self) -> bool {
        let pattern = self.without_brackets();
        let is_any = |text: &str| {
            let is_around = |one: char| one == '&' || one == '(' || one.is_whitespace();
            let inside = text.trim_start_matches(is_around);
            inside.trim_end_matches([')', ' ']) == "_"
        };
        matches!(pattern.kind(), Kind::Binding { inner: None, .. }) || is_any(pattern.text())
    }

    /// The `x` in the pattern `(x)`. `(x,)` is a tuple.
    fn without_brackets(self) -> Code<'a> {
        let mut at = self;
        while let Kind::Pattern { path: None, parts } = at.kind()
            && let [only] = parts[..]
            && let Some(inside) = at.text().strip_prefix('(')
            && let Some(inside) = inside.strip_suffix(')')
            && !inside.trim_end().ends_with(',')
            && at.at(only).text() != ".."
        {
            at = at.at(only);
        }
        at
    }

    /// Whether this takes a variant with whatever is in it, as `Io(_)` does.
    fn has_plain_parts(self) -> bool {
        self.steps().iter().all(|(_, part)| part.takes_all())
    }

    /// The name in a pattern, which is what it takes apart.
    fn pattern_name(self) -> Code<'a> {
        match *self.kind() {
            Kind::Pattern {
                path: Some(path), ..
            } => self.at(path),
            _ => self,
        }
    }

    /// Whether this name in a pattern is a variant of an enum. A struct is none, and neither is a
    /// constant.
    fn is_variant(self) -> bool {
        if !matches!(self.kind(), Kind::Path { .. } | Kind::NamedType { .. }) {
            return false;
        }
        if matches!(self.name(), "Err" | "None" | "Ok" | "Some") {
            return false;
        }
        let definitions = self.definitions();
        if !definitions.is_empty() {
            let is_variant = |code: &Code| matches!(code.kind(), Kind::Variant { .. });
            return definitions.iter().any(is_variant);
        }
        // Nobody can look into a library, so this goes by how it is written.
        let is_type =
            |name: &str| name.starts_with(char::is_uppercase) && name.contains(char::is_lowercase);
        // Such as the `V4` in `IpAddr::V4`. A constant has more letters.
        let is_version = |name: &str| {
            let digits = name.strip_prefix(char::is_uppercase).unwrap_or("");
            !digits.is_empty() && digits.chars().all(|one| one.is_ascii_digit())
        };
        let mut names = self.text().rsplit("::").map(str::trim);
        let is_variant = |name: &str| is_type(name) || is_version(name);
        names.next().is_some_and(is_variant) && names.next().is_some_and(is_type)
    }

    /// Whether this name in a pattern is a variant of the enum with this name.
    fn is_variant_of(self, name: &str) -> bool {
        if !self.is_variant() {
            return false;
        }
        let definitions = self.definitions();
        let mut enums = definitions.iter().filter_map(|variant| variant.parent());
        if !definitions.is_empty() {
            return enums.any(|one| one.is_named(name));
        }
        self.full_names().iter().any(|full| {
            let of = full.rsplit_once("::").map(|(of, _)| of);
            of.is_some_and(|of| of == name || of.ends_with(&format!("::{name}")))
        })
    }
}
