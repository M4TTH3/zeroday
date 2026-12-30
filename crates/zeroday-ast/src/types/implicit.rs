//! Methods that run without a call that has their name, such as the `from` in `x.into()` and
//! in `x?`, if we know the types.

use std::collections::HashSet;

use super::{Fit, Search};
use crate::ends::macro_name;
use crate::project::{Place, Project};
use crate::ty::Type;
use crate::{Kind, NodeId, std_types};

/// The methods that some code calls without their name.
#[derive(Debug, Default)]
pub(crate) struct Implicit {
    /// One list for each call. If one has several, it goes to one of them.
    pub calls: Vec<Vec<Place>>,
    /// Whether the types do not say enough to be sure.
    pub is_unsure: bool,
}

impl Implicit {
    fn sure(calls: Vec<Vec<Place>>) -> Self {
        Implicit {
            calls,
            is_unsure: false,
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
            Kind::OrReturn { value } if has("From") => search.of_question_mark(at, on(*value)),
            Kind::Binary { op, left, right } => {
                let (interface, method) = match file.tree.text(*op) {
                    "==" | "!=" => ("PartialEq", "eq"),
                    "<" | "<=" | ">" | ">=" => ("PartialOrd", "partial_cmp"),
                    _ => return Implicit::default(),
                };
                let ty = has(interface).then(|| search.value(on(*left))).flatten();
                let ways = ty.and_then(|ty| search.own_operators(&ty, method, Some(on(*right))));
                ways.map(|ways| Implicit::sure(vec![ways]))
            }
            Kind::For { over, .. } if has("Iterator") || has("IntoIterator") => {
                search.of_loop(on(*over))
            }
            Kind::Macro { path, args } if has("Display") || has("Debug") => {
                let is_text = macro_name(self, file, *path).is_some_and(makes_a_text);
                is_text.then(|| search.of_text(at, args))
            }
            _ => None,
        };
        found.unwrap_or_default()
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
                    is_unsure: ty.is_none(),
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
        /// Nobody writes so many without a macro.
        const MAX_WAYS: usize = 100;

        // A type can always be made out of itself, and then nothing happens.
        if from.as_ref() == Some(to) {
            return None;
        }
        let ways = self.of_trait(to, interface, method);
        let Some(from) = from.filter(Type::is_known) else {
            return Some(Implicit {
                calls: vec![ways],
                is_unsure: true,
            });
        };
        let (mut same, mut maybe, mut all) = (Vec::new(), Vec::new(), Vec::new());
        for &way in ways.iter().take(MAX_WAYS) {
            let tree = &self.project.file(way.file).tree;
            let Kind::Function { params, .. } = tree.kind(way.node) else {
                continue;
            };
            let input = params.first();
            let input = input.and_then(|&node| self.value(Place { node, ..way }));
            match input {
                Some(input) if input.parameter().is_some() => all.push(way),
                Some(input) if input.name != from.name => {}
                Some(input) if input == from => {
                    let is_borrowed = input.is_borrowed().zip(from.is_borrowed());
                    if is_borrowed.is_none_or(|(input, from)| input == from) {
                        same.push(way);
                    }
                }
                Some(input) if input.is_complete() && from.is_complete() => {}
                _ => maybe.push(way),
            }
        }
        let is_unsure = same.is_empty() && !maybe.is_empty() || !from.is_clear();
        let ways = [same, maybe, all].into_iter().find(|ways| !ways.is_empty());
        Some(Implicit {
            calls: ways.into_iter().collect(),
            is_unsure,
        })
    }

    /// The `from` that turns an error into the one of the function. Only if we know both, or
    /// each `?` of a program could go to it.
    fn of_question_mark(&self, at: Place, value: Place) -> Option<Implicit> {
        let to = std_types::error_of(&self.result_around(at)?)?;
        if self.of_trait(&to, "From", "from").is_empty() {
            return None;
        }
        let from = std_types::error_of(&self.value(value)?)?;
        self.converted(Some(from), &to, "From", "from")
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

    /// What the function or closure around some code gives. For an `async fn`, that is what
    /// somebody gets after the `.await`.
    fn result_around(&self, at: Place) -> Option<Type> {
        let tree = &self.project.file(at.file).tree;
        let result = tree
            .around(at.node)
            .find_map(|around| match *tree.kind(around) {
                Kind::Function { result, .. } | Kind::Closure { result, .. } => Some(result),
                Kind::Async { .. } | Kind::Global { .. } => Some(None),
                _ => None,
            });
        self.written(Place {
            node: result??,
            ..at
        })
    }

    /// The type that some code has to have because of where it is, as in `let x: Money = ..`.
    ///
    /// `inside` says which part of that type somebody asks for, from the outside in. For the
    /// `T` of a `Result<T, E>` that is a 0.
    fn wanted(&self, at: Place, mut inside: Vec<usize>) -> Option<Type> {
        let tree = &self.project.file(at.file).tree;
        let on = |node| Place { node, ..at };
        let mut node = at.node;
        let ty = loop {
            let parent = tree.node(node).parent?;
            match *tree.kind(parent) {
                Kind::Let { ty: Some(ty), .. } | Kind::Global { ty: Some(ty), .. } => {
                    break self.written(on(ty));
                }
                Kind::Function { result, .. } | Kind::Closure { result, .. } => {
                    break self.written(on(result?));
                }
                Kind::Return { .. } => break self.result_around(on(parent)),
                Kind::Assign {
                    target, op: None, ..
                } => break self.value(on(target)),
                Kind::Block { value, .. } if value == Some(node) => {}
                Kind::Arm { body, .. } if body == node => {}
                Kind::If { condition, .. } if condition != node => {}
                Kind::Match { on, .. } if on != node => {}
                Kind::New { ref fields, .. } if !fields.contains(&node) => {
                    break self.value(on(parent));
                }
                Kind::Named { name, .. } => {
                    break self.field_type(on(parent), tree.text(name));
                }
                // This takes the value out again.
                Kind::OrReturn { .. } => _ = inside.pop().filter(|&part| part == 0)?,
                Kind::MethodCall {
                    receiver, method, ..
                } if receiver == node => match tree.text(method) {
                    "map_err" | "ok" | "or_else" => _ = inside.last().filter(|&&part| part == 0)?,
                    "expect" | "unwrap" | "unwrap_or" | "unwrap_or_default" | "unwrap_or_else" => {
                        _ = inside.pop().filter(|&part| part == 0)?;
                    }
                    _ => return None,
                },
                Kind::Call { callee, .. } if callee == node => return None,
                Kind::Call { callee, .. } => match tree.text(tree.node(callee).span) {
                    "Ok" | "Some" | "Arc::new" | "Box::new" | "Rc::new" => inside.push(0),
                    "Err" => inside.push(1),
                    _ => break self.input_type(on(parent), node),
                },
                Kind::MethodCall { .. } => break self.input_type(on(parent), node),
                _ => return None,
            }
            node = parent;
        };
        let part = |ty: Type, &part: &usize| ty.args.into_iter().nth(part);
        let ty = inside.iter().rev().try_fold(ty?, part)?;
        Some(ty).filter(Type::is_known)
    }

    /// The type of the field in `Page { owner: x }`.
    fn field_type(&self, field: Place, name: &str) -> Option<Type> {
        let tree = &self.project.file(field.file).tree;
        let node = tree.node(field.node).parent?;
        let Kind::New { ty, .. } = *tree.kind(node) else {
            return None;
        };
        let owner = self.value(Place { node, ..field })?;
        let case = tree.kind(ty).name().map(|name| tree.text(name));
        self.field(&owner, name)
            .or_else(|| self.field_of(&owner, case, name))
    }

    /// The type of the input that an argument is for.
    fn input_type(&self, call: Place, arg: NodeId) -> Option<Type> {
        let file = self.project.file(call.file);
        let (args, callee) = match file.tree.kind(call.node) {
            Kind::Call { callee, args } => (args, Some(*callee)),
            Kind::MethodCall { args, .. } => (args, None),
            _ => return None,
        };
        let number = args.iter().position(|&id| id == arg)?;
        if args.iter().any(|&id| file.tree.is_conditional(id)) {
            return None;
        }
        if let Some(place) = self.called(call) {
            let tree = &self.project.file(place.file).tree;
            if let Kind::Function { params, .. } = tree.kind(place.node) {
                let is_after = callee.is_none() && tree.is_method(place.node);
                let node = *params.get(number + usize::from(is_after))?;
                if params.iter().any(|&id| tree.is_conditional(id)) {
                    return None;
                }
                let ty = self.value(Place { node, ..place })?;
                return self.without_generics(ty, place, None);
            }
        }
        // `Id(x)` for a `struct Id(Money)`, or a case such as `Price::Fixed(x)`.
        let name = self.project.only_name(file.names.globals(callee?))?;
        let field = number.to_string();
        match self.enum_of(name) {
            Some(owner) => {
                let case = name.rsplit("::").next();
                self.field_of(&owner, case, &field)
            }
            None => self.field(&Type::plain(name), &field),
        }
    }
}

fn is_text(name: &str) -> bool {
    matches!(name, "String" | "str")
}
