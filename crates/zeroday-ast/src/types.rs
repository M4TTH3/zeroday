//! Finds the type of a value when somebody wrote it down.
//!
//! The compiler can work out every type. We only use the ones in the code, such
//! as `id: i64` or `parse::<i64>()`. For the rest the answer is `None`.

use crate::names::VariableId;
use crate::project::{File, Place, Project};
use crate::{Kind, Literal, NodeId};

/// How many steps to take from a value to its type.
const MAX_STEPS: usize = 32;

/// A type such as `Option<i64>`. References are left out.
#[derive(Clone, Debug, PartialEq)]
pub struct Type {
    /// The full name, such as `my_app::User`.
    pub name: String,
    /// The types in the brackets.
    pub args: Vec<Type>,
}

impl Type {
    fn plain(name: &str) -> Self {
        Type {
            name: name.to_owned(),
            args: Vec::new(),
        }
    }

    /// The `T` of an `Option<T>` or `Result<T, E>`.
    fn inside(self) -> Option<Type> {
        let last = self.name.rsplit("::").next();
        matches!(last, Some("Option" | "Result"))
            .then(|| self.args.into_iter().next())
            .flatten()
    }
}

impl Project {
    /// The type of a value, or `None` if it is not written anywhere.
    pub fn type_of(&self, place: Place) -> Option<Type> {
        self.value(place, MAX_STEPS)
    }

    fn value(&self, place: Place, steps: usize) -> Option<Type> {
        let steps = steps.checked_sub(1)?;
        let file = self.file(place.file);
        let at = |node| Place { node, ..place };
        match file.tree.kind(place.node) {
            Kind::NamedType { .. } => self.written(place, steps),
            Kind::Literal(Literal::Text) => Some(Type::plain("str")),
            Kind::Literal(Literal::Bool) => Some(Type::plain("bool")),
            Kind::Literal(Literal::Char) => Some(Type::plain("char")),
            Kind::Path { .. } | Kind::Binding { .. } => {
                let variable = file.names.variable(place.node)?;
                self.variable(place, variable, steps)
            }
            Kind::Borrow { value, .. } | Kind::Await { value } => self.value(at(*value), steps),
            Kind::Cast { ty, .. } | Kind::New { ty, .. } => self.written(at(*ty), steps),
            Kind::Try { value } => self.value(at(*value), steps)?.inside(),
            Kind::Field { of, name } => {
                let owner = self.value(at(*of), steps)?;
                self.field(&owner, file.tree.text(*name), steps)
            }
            Kind::Call { callee, .. } => self.result(file.names.globals(*callee), steps),
            Kind::MethodCall {
                receiver,
                method,
                types,
                ..
            } => match (file.tree.text(*method), &types[..]) {
                // `parse` gives a `Result`, which `?` and `unwrap` then open.
                ("parse", [ty]) => Some(Type {
                    name: "Result".to_owned(),
                    args: vec![self.written(at(*ty), steps)?],
                }),
                ("unwrap" | "expect" | "unwrap_or" | "unwrap_or_default", _) => {
                    self.value(at(*receiver), steps)?.inside()
                }
                _ => self.result(file.names.globals(place.node), steps),
            },
            _ => None,
        }
    }

    /// A type as somebody wrote it.
    fn written(&self, place: Place, steps: usize) -> Option<Type> {
        let steps = steps.checked_sub(1)?;
        let file = self.file(place.file);
        let Kind::NamedType { types, .. } = file.tree.kind(place.node) else {
            return None;
        };
        // After `use a::*` there can be several names. We cannot tell which.
        let [name] = file.names.globals(place.node) else {
            return None;
        };
        if let [Place { file, node }] = self.defined(name)[..]
            && let Kind::TypeAlias { ty, .. } = self.file(file).tree.kind(node)
        {
            return self.written(Place { file, node: *ty }, steps);
        }
        let args = types.iter().map(|&node| {
            let unknown = || Type::plain("unknown");
            self.written(Place { node, ..place }, steps)
                .unwrap_or_else(unknown)
        });
        Some(Type {
            name: name.clone(),
            args: args.collect(),
        })
    }

    /// The type of a field, if the type it is in is part of the project.
    fn field(&self, owner: &Type, name: &str, steps: usize) -> Option<Type> {
        let [place] = self.defined(&owner.name)[..] else {
            return None;
        };
        let tree = &self.file(place.file).tree;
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
        self.written(Place { node: ty, ..place }, steps)
    }

    /// What one of the project's own functions gives back.
    fn result(&self, names: &[String], steps: usize) -> Option<Type> {
        let [name] = names else {
            return None;
        };
        let [place] = self.defined(name)[..] else {
            return None;
        };
        match self.file(place.file).tree.kind(place.node) {
            Kind::Function {
                result: Some(ty), ..
            } => self.written(Place { node: *ty, ..place }, steps),
            _ => None,
        }
    }

    fn variable(&self, place: Place, variable: VariableId, steps: usize) -> Option<Type> {
        let file = self.file(place.file);
        let binding = file.names.created_at(variable);
        let at = |node| Place { node, ..place };
        // Go out from the variable to where its whole pattern is used.
        let mut steps_out = vec![binding];
        for around in file.tree.around(binding) {
            let whole = match file.tree.kind(around) {
                Kind::Param { ty: Some(ty), .. } | Kind::Let { ty: Some(ty), .. } => {
                    self.written(at(*ty), steps)?
                }
                Kind::Let {
                    value: Some(value), ..
                }
                | Kind::LetCondition { value, .. } => self.value(at(*value), steps)?,
                Kind::Param { ty: None, .. } if file.tree.is_self_name(binding) => {
                    return self.own_type(file, around);
                }
                Kind::Pattern { .. } | Kind::Named { .. } => {
                    steps_out.push(around);
                    continue;
                }
                _ => return None,
            };
            return self.take_apart(file, whole, &steps_out, steps);
        }
        None
    }

    /// Follows a pattern from the outside in, down to one variable.
    fn take_apart(
        &self,
        file: &File,
        whole: Type,
        steps_out: &[NodeId],
        steps: usize,
    ) -> Option<Type> {
        let mut current = whole;
        for pair in steps_out.windows(2).rev() {
            let (inner, outer) = (pair[0], pair[1]);
            current = match file.tree.kind(outer) {
                Kind::Named { name, .. } => self.field(&current, file.tree.text(*name), steps)?,
                // The parts of `User { id }` are handled one step further in.
                Kind::Pattern { .. } if matches!(file.tree.kind(inner), Kind::Named { .. }) => {
                    current
                }
                // `Path(id): Path<i64>` and `Some(x)`, which hold one value.
                Kind::Pattern {
                    path: Some(path),
                    parts,
                } if parts[..] == [inner] => {
                    let [name] = file.names.globals(*path) else {
                        return None;
                    };
                    let is_same = current.name == *name;
                    match name.as_str() {
                        "Some" | "Ok" => current.inside()?,
                        _ if is_same && current.args.len() == 1 => current.args.remove(0),
                        _ if is_same => self.field(&current, "0", steps)?,
                        _ => return None,
                    }
                }
                _ => return None,
            };
        }
        Some(current)
    }

    /// What `self` is in a method.
    fn own_type(&self, file: &File, inside: NodeId) -> Option<Type> {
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
}
