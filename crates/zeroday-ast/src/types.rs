//! Finds the type of a value when somebody wrote it down.
//!
//! The compiler can work out every type. We only use the ones in the code, such
//! as `id: i64` or `parse::<i64>()`. For the rest the answer is `None`.

use std::cell::Cell;

use crate::names::VariableId;
use crate::project::{File, Place, Project};
use crate::{Kind, Literal, NodeId, Span};

/// A type such as `Option<i64>`. References are left out.
#[derive(Clone, Debug, PartialEq)]
pub struct Type {
    /// The full name, such as `my_app::User`.
    pub name: String,
    /// The types in the brackets. One we cannot tell is called `unknown`.
    pub args: Vec<Type>,
}

const UNKNOWN: &str = "unknown";

impl Type {
    fn plain(name: &str) -> Self {
        Type {
            name: name.to_owned(),
            args: Vec::new(),
        }
    }

    fn is_known(&self) -> bool {
        self.name != UNKNOWN
    }

    /// This type, and what it points to, so `Arc<Store>` also gives `Store`.
    fn with_target(&self) -> impl Iterator<Item = &Type> {
        std::iter::successors(Some(self), |ty| {
            let last = ty.name.rsplit("::").next();
            matches!(last, Some("Box" | "Rc" | "Arc"))
                .then(|| ty.args.first())
                .flatten()
        })
    }

    /// The `T` of an `Option<T>` or `Result<T, E>`.
    fn inside(self) -> Option<Type> {
        let last = self.name.rsplit("::").next();
        matches!(last, Some("Option" | "Result"))
            .then(|| self.args.into_iter().next())
            .flatten()
            .filter(Type::is_known)
    }
}

impl Project {
    /// The type of a value, or `None` if it is not written anywhere.
    pub fn type_of(&self, place: Place) -> Option<Type> {
        let search = Search {
            project: self,
            left: Cell::new(MAX_STEPS),
        };
        search.value(place).filter(Type::is_known)
    }

    /// The full names a method can have, such as `app::Store::clean` for
    /// `store.clean()`. Empty if the type is not known.
    pub fn method_names(&self, call: Place) -> Vec<String> {
        let file = self.file(call.file);
        let known = file.names.globals(call.node);
        let Kind::MethodCall {
            receiver, method, ..
        } = file.tree.kind(call.node)
        else {
            return Vec::new();
        };
        if !known.is_empty() {
            return known.to_vec();
        }
        let place = Place {
            node: *receiver,
            ..call
        };
        let Some(ty) = self.type_of(place) else {
            return Vec::new();
        };
        let method = file.tree.text(*method);
        let types = ty.with_target().filter(|ty| ty.is_known());
        types.map(|ty| format!("{}::{method}", ty.name)).collect()
    }
}

/// How many steps to take from a value to its type. Types can contain
/// themselves, so there has to be a limit.
const MAX_STEPS: usize = 300;

/// The search for one type.
struct Search<'a> {
    project: &'a Project,
    /// How many more steps we can take.
    left: Cell<usize>,
}

impl Search<'_> {
    fn step(&self) -> Option<()> {
        self.left.set(self.left.get().checked_sub(1)?);
        Some(())
    }

    fn value(&self, place: Place) -> Option<Type> {
        self.step()?;
        let file = self.project.file(place.file);
        let at = |node| Place { node, ..place };
        match file.tree.kind(place.node) {
            Kind::NamedType { .. } => self.written(place),
            Kind::Literal(Literal::Text) => Some(Type::plain("str")),
            Kind::Literal(Literal::Bool) => Some(Type::plain("bool")),
            Kind::Literal(Literal::Char) => Some(Type::plain("char")),
            Kind::Path { .. } | Kind::Binding { .. } => {
                self.variable(place, file.names.variable(place.node)?)
            }
            Kind::Borrow { value, .. } | Kind::Await { value } => self.value(at(*value)),
            Kind::Cast { ty, .. } | Kind::New { ty, .. } => self.written(at(*ty)),
            Kind::OrReturn { value } => self.value(at(*value))?.inside(),
            Kind::Field { of, name } => {
                let owner = self.value(at(*of))?;
                self.field(&owner, file.tree.text(*name))
            }
            Kind::Call { callee, .. } => self.result(file.names.globals(*callee)),
            Kind::MethodCall {
                receiver,
                method,
                types,
                ..
            } => match (file.tree.text(*method), &types[..]) {
                // `parse` gives a `Result`, which `?` and `unwrap` then open.
                ("parse", [ty]) => Some(Type {
                    name: "Result".to_owned(),
                    args: vec![self.written(at(*ty))?],
                }),
                ("unwrap" | "expect" | "unwrap_or" | "unwrap_or_default", _) => {
                    self.value(at(*receiver))?.inside()
                }
                _ => self.result(file.names.globals(place.node)),
            },
            _ => None,
        }
    }

    /// A type as somebody wrote it.
    fn written(&self, place: Place) -> Option<Type> {
        self.step()?;
        let file = self.project.file(place.file);
        let Kind::NamedType { types, .. } = file.tree.kind(place.node) else {
            return None;
        };
        // After `use a::*` there can be several names. We cannot tell which.
        let [name] = file.names.globals(place.node) else {
            return None;
        };
        let args = types.iter().map(|&node| {
            let arg = self.written(Place { node, ..place });
            arg.unwrap_or_else(|| Type::plain(UNKNOWN))
        });
        let args: Vec<Type> = args.collect();
        if let [Place { file, node }] = self.project.defined(name)[..]
            && let tree = &self.project.file(file).tree
            && let Kind::TypeAlias { ty, .. } = tree.kind(node)
        {
            let ty = self.written(Place { file, node: *ty })?;
            return self.fill_in(ty, Place { file, node }, &args);
        }
        Some(Type {
            name: name.clone(),
            args,
        })
    }

    /// Replaces the `T` of `struct Page<T>` in a type that was written there.
    /// `args` is what is in the brackets where `Page` is used.
    fn fill_in(&self, ty: Type, definition: Place, args: &[Type]) -> Option<Type> {
        self.step()?;
        let tree = &self.project.file(definition.file).tree;
        let generics = tree.generics(definition.node);
        let is_it = |name: &Span| tree.text(*name) == ty.name;
        if let Some(index) = generics.iter().position(is_it) {
            let arg = args.get(index);
            return Some(arg.cloned().unwrap_or_else(|| Type::plain(UNKNOWN)));
        }
        let filled = ty
            .args
            .into_iter()
            .map(|arg| self.fill_in(arg, definition, args));
        Some(Type {
            name: ty.name,
            args: filled.collect::<Option<Vec<Type>>>()?,
        })
    }

    /// The type of a field, if the type it is in is part of the project.
    fn field(&self, owner: &Type, name: &str) -> Option<Type> {
        let [place] = self.project.defined(&owner.name)[..] else {
            return None;
        };
        let tree = &self.project.file(place.file).tree;
        let Kind::TypeDef { parts, .. } = tree.kind(place.node) else {
            return None;
        };
        let number: Option<usize> = name.parse().ok();
        let ty = parts.iter().enumerate().find_map(|(index, &part)| {
            let Kind::FieldDef { name: own, ty } = tree.kind(part) else {
                return None;
            };
            let is_it = match own {
                Some(own) => tree.text(*own) == name,
                None => number == Some(index),
            };
            is_it.then_some(*ty)
        })?;
        let ty = self.written(Place { node: ty, ..place })?;
        self.fill_in(ty, place, &owner.args)
    }

    /// What one of the project's own functions gives back.
    fn result(&self, names: &[String]) -> Option<Type> {
        let [name] = names else {
            return None;
        };
        let [place] = self.project.defined(name)[..] else {
            return None;
        };
        let tree = &self.project.file(place.file).tree;
        let Kind::Function {
            result: Some(ty), ..
        } = tree.kind(place.node)
        else {
            return None;
        };
        let ty = self.written(Place { node: *ty, ..place })?;
        // Only the compiler knows what `T` is in `fn load<T>() -> T`.
        let ty = self.fill_in(ty, place, &[])?;
        match tree.around(place.node).next() {
            Some(owner) => self.fill_in(
                ty,
                Place {
                    node: owner,
                    ..place
                },
                &[],
            ),
            None => Some(ty),
        }
    }

    fn variable(&self, place: Place, variable: VariableId) -> Option<Type> {
        let file = self.project.file(place.file);
        let binding = file.names.created_at(variable);
        let at = |node| Place { node, ..place };
        // Go out from the variable to where its whole pattern is used.
        let mut steps_out = vec![binding];
        for around in file.tree.around(binding) {
            let whole = match file.tree.kind(around) {
                Kind::Param { ty: Some(ty), .. } | Kind::Let { ty: Some(ty), .. } => {
                    self.written(at(*ty))?
                }
                Kind::Let {
                    value: Some(value), ..
                }
                | Kind::LetCondition { value, .. } => self.value(at(*value))?,
                Kind::Param { ty: None, .. } if file.tree.is_self_name(binding) => {
                    return own_type(file, around);
                }
                Kind::Pattern { .. } | Kind::Named { .. } => {
                    steps_out.push(around);
                    continue;
                }
                _ => return None,
            };
            return self.take_apart(file, whole, &steps_out);
        }
        None
    }

    /// Follows a pattern from the outside in, down to one variable.
    fn take_apart(&self, file: &File, whole: Type, steps_out: &[NodeId]) -> Option<Type> {
        let mut current = whole;
        for pair in steps_out.windows(2).rev() {
            let (inner, outer) = (pair[0], pair[1]);
            current = match file.tree.kind(outer) {
                Kind::Named { name, .. } => self.field(&current, file.tree.text(*name))?,
                // The parts of `User { id }` are handled one step further in.
                Kind::Pattern { .. } if matches!(file.tree.kind(inner), Kind::Named { .. }) => {
                    current
                }
                Kind::Pattern {
                    path: Some(path),
                    parts,
                } => {
                    let [name] = file.names.globals(*path) else {
                        return None;
                    };
                    let index = parts.iter().position(|&part| part == inner)?;
                    let is_rest =
                        |&part: &NodeId| file.tree.text(file.tree.node(part).span) == "..";
                    if parts[..index].iter().any(is_rest) {
                        return None;
                    }
                    let is_ours = !self.project.defined(name).is_empty();
                    match name.as_str() {
                        "Some" | "Ok" => current.inside()?,
                        _ if current.name != *name => return None,
                        _ if is_ours => self.field(&current, &index.to_string())?,
                        // `Path(id): Path<i64>`, which holds one value.
                        _ if parts.len() == 1 && current.args.len() == 1 => current.args.remove(0),
                        _ => return None,
                    }
                }
                _ => return None,
            };
        }
        Some(current)
    }
}

/// What `self` is in a method.
fn own_type(file: &File, inside: NodeId) -> Option<Type> {
    file.tree.around(inside).find_map(|id| {
        let Kind::Impl { target, .. } = file.tree.kind(id) else {
            return None;
        };
        let [name] = file.names.globals(*target) else {
            return None;
        };
        Some(Type::plain(name))
    })
}
