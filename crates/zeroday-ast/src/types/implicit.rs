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
    /// The field that gets the old value in `x?`, `x.into()`, `Fault::from(x)` and
    /// `map_err(Fault::from)`, if a macro wrote that `from`, as for `Load(#[from] io::Error)`. Has
    /// the full name of the struct or case, and the name or number of the field.
    pub fn field_of_derived_from(&self, at: Place) -> Option<(String, String)> {
        let file = self.file(at.file);
        let search = Search::new(self);
        let on = |node| Place { node, ..at };
        let error = |place| std_types::error_of(&search.value(place)?);
        let owner = |name| {
            let name = self.only_name(file.names.globals(name))?;
            Some(Type::plain(name.strip_suffix("::from")?))
        };
        // Few types have one, and the type of the old value takes longer to find.
        let fields = |to: Option<Type>| {
            let fields = search.fields_with_from(&to?);
            Some(fields).filter(|fields| !fields.is_empty())
        };
        let (fields, from) = match file.tree.kind(at.node) {
            Kind::OrReturn { value } => {
                let to = std_types::error_of(&search.result_around(at)?);
                (fields(to)?, error(on(*value))?)
            }
            Kind::MethodCall { receiver, .. } => {
                let to = search.wanted(at, Vec::new());
                (fields(to)?, search.value(on(*receiver))?)
            }
            Kind::Call { callee, args } => {
                (fields(owner(*callee))?, search.value(on(*args.first()?))?)
            }
            Kind::Path { .. } => {
                let fields = fields(owner(at.node))?;
                match file.tree.kind(file.tree.node(at.node).parent?) {
                    Kind::MethodCall {
                        receiver, method, ..
                    } if file.tree.text(*method) == "map_err" => (fields, error(on(*receiver))?),
                    _ => return None,
                }
            }
            _ => return None,
        };
        let mut fitting: Vec<_> = fields
            .iter()
            .filter(|(_, ty)| ty.name == from.name)
            .collect();
        if fitting.len() > 1 {
            fitting.retain(|(_, ty)| *ty == from);
        }
        match fitting[..] {
            [(field, _)] => Some(field.clone()),
            _ => None,
        }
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
                let to = self.wanted(at, Vec::new())?;
                self.converted(self.value(on), &to, "From", "from")
            }
            "try_into" if has("TryFrom") => {
                let to = self.wanted(at, vec![0])?;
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

    /// The fields of a type that a macro of `thiserror` or `derive_more` writes a `from` for, each
    /// with the full name of the struct or case, and its type.
    fn fields_with_from(&self, to: &Type) -> Vec<((String, String), Type)> {
        let mut found = Vec::new();
        for &place in self.project.defined(&to.name) {
            let file = self.project.file(place.file);
            let tree = &file.tree;
            let Kind::TypeDef { parts, .. } = tree.kind(place.node) else {
                continue;
            };
            let derived = tree.derived(place.node).into_iter();
            let mut derived = derived.flat_map(|name| file.names.globals(name));
            let derives_from = derived.any(|name| name == "derive_more::From");
            let is_from = |attribute: NodeId| {
                let name = tree.kind(tree.name_node(attribute)).name();
                name.is_some_and(|name| tree.text(name) == "from")
            };
            let cases = parts.iter().filter_map(|&part| match tree.kind(part) {
                Kind::Variant { name, parts } => {
                    Some((format!("{}::{}", to.name, tree.text(*name)), parts))
                }
                _ => None,
            });
            for (owner, fields) in cases.chain([(to.name.clone(), parts)]) {
                for (number, &field) in fields.iter().enumerate() {
                    let Kind::FieldDef { name, ty } = *tree.kind(field) else {
                        continue;
                    };
                    let is_marked = || tree.attributes(field).into_iter().any(is_from);
                    if !(derives_from && fields.len() == 1 || is_marked()) {
                        continue;
                    }
                    let name = name.map_or(number.to_string(), |name| tree.text(name).to_owned());
                    let ty = self.written(Place { node: ty, ..place });
                    let field = (owner.clone(), name);
                    if let Some(ty) = ty.filter(|_| found.iter().all(|(known, _)| *known != field))
                    {
                        found.push((field, ty));
                    }
                }
            }
        }
        found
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
        let mut types = future.with_target();
        let own = types.find(|ty| !self.of_trait(ty, "Future", "poll").is_empty())?;
        self.own_part(own, "Output")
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
