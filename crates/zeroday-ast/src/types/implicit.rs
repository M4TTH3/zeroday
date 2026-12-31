//! Methods that run without a call that has their name, such as the `from` in `x.into()` and
//! in `x?`, if we know the types.

use std::collections::HashSet;

use super::{Fit, Search};
use crate::ends::macro_name;
use crate::project::{Place, Project};
use crate::ty::Type;
use crate::{Certainty, Kind, NodeId, std_types};

/// The methods that some code calls without their name.
#[derive(Debug)]
pub(crate) struct Implicit {
    /// One list for each call. If one has several, it goes to one of them.
    pub calls: Vec<Vec<Place>>,
    pub certainty: Certainty,
}

impl Implicit {
    fn sure(calls: Vec<Vec<Place>>) -> Self {
        Implicit {
            calls,
            certainty: Certainty::Sure,
        }
    }
}

/// Says if the project has an own `impl` of a trait at all. To find a type takes longer.
type Has<'h> = &'h dyn Fn(&str) -> bool;

impl Project {
    /// The methods of the project that run here, for code that does not name them.
    pub(crate) fn implicit_calls(&self, at: Place, has: Has) -> Implicit {
        let file = self.file(at.file);
        let search = Search::new(self);
        let on = |node| Place { node, ..at };
        let found = match file.tree.kind(at.node) {
            Kind::MethodCall {
                receiver,
                method,
                args,
                ..
            } if args.is_empty() => {
                search.of_method(at, on(*receiver), file.tree.text(*method), has)
            }
            Kind::Call { callee, args } if args.is_empty() && has("Default") => {
                search.of_default(at, on(*callee))
            }
            Kind::Await { value } if has("Future") || has("IntoFuture") => {
                search.of_future(on(*value))
            }
            // `spawn(driver)` awaits it too, and nobody sees that `.await`.
            Kind::Call { callee, args } if has("Future") => {
                let work = self.only_name(file.names.globals(*callee));
                let work = work.and_then(|name| std_types::work_of(name));
                let future = work.filter(|work| work.is_future());
                let future = future.and_then(|work| args.get(work.arg()));
                future.and_then(|&node| search.of_future(on(node)))
            }
            // So does `_ = &mut driver => {}` in a `select!`.
            Kind::LetCondition { value, .. } if has("Future") && search.is_branch(at) => {
                search.of_future(on(*value))
            }
            Kind::OrReturn { value } if has("From") => search.of_question_mark(at, on(*value)),
            Kind::Binary { .. } => search.of_comparison(at, has),
            Kind::For { over, .. } if has("Iterator") || has("IntoIterator") => {
                search.of_loop(on(*over))
            }
            Kind::Macro { path, args } => match macro_name(self, file, *path) {
                Some("join" | "try_join") if has("Future") => {
                    let futures = args.iter().filter_map(|&node| search.of_future(on(node)));
                    Some(Implicit::sure(futures.flat_map(|one| one.calls).collect()))
                }
                Some(name) if (has("Display") || has("Debug")) && makes_a_text(name) => {
                    Some(search.of_text(at, args))
                }
                _ => None,
            },
            _ => None,
        };
        found.unwrap_or_else(|| Implicit::sure(Vec::new()))
    }
}

impl Project {
    /// What an `x.into()` or `x.try_into()` turns the `x` into, whatever type that has.
    pub(crate) fn turned_into(&self, at: Place) -> Option<Turned> {
        let tree = &self.file(at.file).tree;
        let can_fail = matches!(
            tree.kind(at.node),
            Kind::MethodCall { method, .. } if tree.text(*method) == "try_into"
        );
        let wanted = if can_fail { "TryInto" } else { "Into" };
        let to = Search::new(self).turned_into(at, wanted)?;
        Some(Turned { to, can_fail })
    }

    /// Where that goes for an `x` of each of these types.
    pub(crate) fn converted(&self, types: &[Type], turned: &Turned) -> Vec<Implicit> {
        let (interface, function) = match turned.can_fail {
            true => ("TryFrom", "try_from"),
            false => ("From", "from"),
        };
        let converted = |from: &Type| {
            let found =
                Search::new(self).converted(Some(from.clone()), &turned.to, interface, function);
            found.unwrap_or_else(|| Implicit::sure(Vec::new()))
        };
        types.iter().map(converted).collect()
    }
}

/// What a value turns into.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Turned {
    to: Type,
    /// Whether that is a `TryFrom` and not a `From`.
    can_fail: bool,
}

impl Turned {
    /// The full name of the type that it turns into.
    pub fn name(&self) -> &str {
        &self.to.name
    }

    /// Whether a value has the right type before. Then no function of the project runs.
    pub fn is_already(&self, ty: &Type) -> bool {
        self.to.name == ty.name
    }
}

/// Whether a macro of a library puts its inputs into a text, as `format!` does.
fn makes_a_text(name: &str) -> bool {
    let name = name.strip_prefix("debug_").unwrap_or(name);
    matches!(
        name,
        "anyhow"
            | "assert"
            | "assert_eq"
            | "assert_ne"
            | "bail"
            | "debug"
            | "ensure"
            | "eprint"
            | "eprintln"
            | "error"
            | "format"
            | "format_args"
            | "info"
            | "panic"
            | "print"
            | "println"
            | "todo"
            | "trace"
            | "unimplemented"
            | "unreachable"
            | "warn"
            | "write"
            | "writeln"
    )
}

impl Search<'_> {
    /// The methods that a type of the project has from a trait of the standard library.
    fn of_trait(&self, ty: &Type, interface: &str, method: &str) -> Vec<Place> {
        let all = self.project.defined(&format!("{}::{method}", ty.name));
        let is_it = |&&way: &&Place| {
            let file = self.project.file(way.file);
            let parent = file.tree.node(way.node).parent;
            let Some(Kind::Impl {
                interface: Some(of),
                ..
            }) = parent.map(|parent| file.tree.kind(parent))
            else {
                return false;
            };
            let name = file.tree.kind(*of).name();
            let mut names = file.names.globals(*of).iter();
            name.is_some_and(|name| file.tree.text(name) == interface)
                && !names.any(|name| self.project.is_own(name))
                && self.fits(way, ty) != Fit::No
        };
        all.iter().filter(is_it).copied().collect()
    }

    fn of_comparison(&self, at: Place, has: Has) -> Option<Implicit> {
        let tree = &self.project.file(at.file).tree;
        let (interface, method, left, right) = std_types::comparison(tree, at.node)?;
        if !has(interface) {
            return None;
        }
        let ty = self.value(Place { node: left, ..at })?;
        let other = Place { node: right, ..at };
        let ways = self.own_operators(&ty, method, Some(other))?;
        Some(Implicit::sure(vec![ways]))
    }

    fn of_method(&self, at: Place, on: Place, method: &str, has: Has) -> Option<Implicit> {
        match method {
            "into" if has("From") => {
                let to = self.turned_into(at, "Into")?;
                self.converted(self.value(on), &to, "From", "from")
            }
            "try_into" if has("TryFrom") => {
                let to = self.turned_into(at, "TryInto")?;
                self.converted(self.value(on), &to, "TryFrom", "try_from")
            }
            "parse" if has("FromStr") => {
                let tree = &self.project.file(at.file).tree;
                let to = match tree.kind(at.node) {
                    Kind::MethodCall { types, .. } if !types.is_empty() => self.written(Place {
                        node: types[0],
                        ..at
                    }),
                    _ => self.wanted(at, vec![0]),
                };
                let ways = self.of_trait(&to?, "FromStr", "from_str");
                // Others also have a `parse`, and that does something else.
                let ty = self.value(on);
                let is_text = |ty: &Type| ty.with_target().any(|ty| is_text(&ty.name));
                let is_other = ty.as_ref().is_some_and(|ty| !is_text(ty));
                (!is_other).then(|| Implicit {
                    calls: vec![ways],
                    certainty: match ty {
                        Some(_) => Certainty::Sure,
                        None => Certainty::OneOfFew,
                    },
                })
            }
            "to_string" if has("Display") => Some(Implicit::sure(vec![
                self.shown(&self.value(on)?, "Display"),
            ])),
            _ => None,
        }
    }

    /// The `from` that makes one type out of another.
    fn converted(
        &self,
        from: Option<Type>,
        to: &Type,
        interface: &str,
        method: &str,
    ) -> Option<Implicit> {
        let ways = self.of_trait(to, interface, method);
        let chosen = self.chosen_for(from, &ways);
        Some(Implicit {
            calls: vec![chosen.ways],
            certainty: chosen.certainty,
        })
    }

    /// The `from` that turns an error into the one of the function. Only if we know both, or
    /// each `?` of a program could go to it. One that takes any error needs no type for that, but
    /// it does not run if the error already is the right one.
    fn of_question_mark(&self, at: Place, value: Place) -> Option<Implicit> {
        let to = std_types::error_of(&self.result_around(at)?)?;
        if self.of_trait(&to, "From", "from").is_empty() {
            return None;
        }
        let from = self.value(value).and_then(|ty| std_types::error_of(&ty));
        if from.is_some() {
            return self.converted(from, &to, "From", "from");
        }
        let way = self.only_for_any_error(&to)?;
        Some(Implicit {
            calls: vec![vec![way]],
            certainty: match self.has_error_of_library(value) {
                true => Certainty::Sure,
                false => Certainty::OneOfFew,
            },
        })
    }

    /// The `from` in `impl<E: Into<Other>> From<E> for Fault`, if there is no other one.
    fn only_for_any_error(&self, to: &Type) -> Option<Place> {
        let [way] = self.of_trait(to, "From", "from")[..] else {
            return None;
        };
        let Kind::Function { params, .. } = self.project.file(way.file).tree.kind(way.node) else {
            return None;
        };
        let input = self.value(Place {
            node: *params.first()?,
            ..way
        })?;
        input.parameter().map(|_| way)
    }

    /// The `fmt` for a value. An `Arc<User>` shows the `User`.
    fn shown(&self, ty: &Type, interface: &str) -> Vec<Place> {
        let mut ways = ty
            .with_target()
            .map(|ty| self.of_trait(ty, interface, "fmt"));
        ways.find(|ways| !ways.is_empty()).unwrap_or_default()
    }

    fn of_text(&self, at: Place, args: &[NodeId]) -> Implicit {
        let tree = &self.project.file(at.file).tree;
        let shown = tree.shown_in_macro(args).into_iter();
        let shown = shown.filter(|(_, interface)| matches!(*interface, "Debug" | "Display"));
        let ways = shown.filter_map(|(number, interface)| {
            let node = match *tree.kind(args[number]) {
                Kind::Named { value, .. } => value,
                _ => args[number],
            };
            // One long text has many values, and the steps are for all of them.
            let ty = self.value(Place { node, ..at })?;
            Some(self.shown(&ty, interface))
        });
        Implicit::sure(ways.collect())
    }

    /// The `poll` of an own future that somebody waits for. For something with an own
    /// `IntoFuture`, that is its `into_future`, and the `poll` of what that gives.
    fn of_future(&self, value: Place) -> Option<Implicit> {
        let ty = self.value(value)?;
        let poll = |ty: &Type| {
            let mut ways = ty
                .with_target()
                .map(|ty| self.of_trait(ty, "Future", "poll"));
            ways.find(|ways| !ways.is_empty())
        };
        if let Some(ways) = poll(&ty) {
            return Some(Implicit::sure(vec![ways]));
        }
        let ways = self.of_trait(&ty, "IntoFuture", "into_future");
        let made = ways.first().and_then(|&way| self.result_of(way, Some(&ty)));
        let made = made.and_then(|made| poll(&made));
        Some(Implicit::sure(std::iter::once(ways).chain(made).collect()))
    }

    /// What `.await` gives for an own future, by the `type Output` that it has.
    pub(super) fn output_of(&self, future: &Type) -> Option<Type> {
        self.own_part(self.own_future(future)?, "Output")
    }

    /// The type itself or what it points to, whatever of that is an own future.
    pub(super) fn own_future<'t>(&self, ty: &'t Type) -> Option<&'t Type> {
        let mut types = ty.with_target();
        types.find(|ty| !self.of_trait(ty, "Future", "poll").is_empty())
    }

    /// The `into_iter` and `next` of a `for`.
    fn of_loop(&self, over: Place) -> Option<Implicit> {
        let ty = self.value(over)?;
        let next = self.of_trait(&ty, "Iterator", "next");
        if !next.is_empty() {
            return Some(Implicit::sure(vec![next]));
        }
        let mut ways = self.of_trait(&ty, "IntoIterator", "into_iter");
        // There can be one for `Grid`, and others for `&Grid` and `&mut Grid`.
        ways.retain(|&way| {
            let is_borrowed = ty.is_borrowed();
            is_borrowed.is_none_or(|is| is == self.project.is_for_references(way))
        });
        let made = ways.first().and_then(|&way| self.result_of(way, Some(&ty)));
        let next = made.map(|made| self.of_trait(&made, "Iterator", "next"));
        Some(Implicit::sure(std::iter::once(ways).chain(next).collect()))
    }

    /// The own `default` of each field that a derived `Default` fills, and the one of a
    /// `Default::default()`.
    fn of_default(&self, at: Place, callee: Place) -> Option<Implicit> {
        /// Real types have far fewer in them.
        const MAX_TYPES: usize = 100;

        let file = self.project.file(at.file);
        let name = file.tree.text(file.tree.kind(callee.node).name()?);
        if name != "default" {
            return None;
        }
        let names = file.names.globals(callee.node);
        let owner = self.project.only_name(names);
        let ty = match owner.and_then(|name| self.default_of(name)) {
            Some(ty) => ty,
            None if names.iter().any(|name| self.project.is_own(name)) => return None,
            None => self.wanted(at, Vec::new())?,
        };
        let (mut calls, mut seen, mut todo) = (Vec::new(), HashSet::new(), vec![ty]);
        while let Some(ty) = todo.pop().filter(|_| seen.len() < MAX_TYPES) {
            for ty in ty.with_target() {
                let ways = self.of_trait(ty, "Default", "default");
                let is_derived = || self.default_of(&format!("{}::default", ty.name)).is_some();
                if !ways.is_empty() {
                    calls.push(ways);
                } else if is_derived() && seen.insert(ty.name.clone()) {
                    todo.extend(self.fields_of(ty));
                }
            }
        }
        Some(Implicit::sure(calls))
    }

    fn fields_of(&self, ty: &Type) -> Vec<Type> {
        let [place] = self.project.defined(&ty.name)[..] else {
            return Vec::new();
        };
        let tree = &self.project.file(place.file).tree;
        let Kind::TypeDef { parts, .. } = tree.kind(place.node) else {
            return Vec::new();
        };
        let fields = parts.iter().filter_map(|&part| match *tree.kind(part) {
            Kind::FieldDef { ty, .. } => self.written(Place { node: ty, ..place }),
            _ => None,
        });
        fields.collect()
    }
}

fn is_text(name: &str) -> bool {
    matches!(name, "String" | "str")
}
