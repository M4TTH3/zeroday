//! Finds the type that some code has to have because of where it is, such as the `Money` for
//! the `x.into()` in `let price: Money = x.into()`.

use super::Search;
use crate::project::Place;
use crate::ty::Type;
use crate::{Kind, NodeId};

impl Search<'_> {
    /// What the function or closure around some code gives. For an `async fn`, that is what
    /// somebody gets after the `.await`.
    pub(super) fn result_around(&self, at: Place) -> Option<Type> {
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
    pub(super) fn wanted(&self, at: Place, mut inside: Vec<usize>) -> Option<Type> {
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

    /// What a method such as `into` gives, which is whatever the code around it asks for.
    pub(super) fn made_for(&self, call: Place, method: &str) -> Option<Type> {
        let result = |inside| Type::new("Result", vec![inside]);
        match method {
            "into" => self.turned_into(call, "Into"),
            "try_into" => self.turned_into(call, "TryInto").map(result),
            "parse" => self.wanted(call, vec![0]).map(result),
            _ => None,
        }
    }

    /// What `x.into()` turns the `x` into, or `x.try_into()?` for a `TryInto`.
    pub(super) fn turned_into(&self, call: Place, interface: &str) -> Option<Type> {
        let inside = if interface == "Into" { vec![] } else { vec![0] };
        let wanted = self.wanted(call, inside);
        wanted.or_else(|| self.asked_of_input(call, interface))
    }

    /// The `Id` for the `id.into()` in `fn make(id: impl Into<Id>)`. In `let id = id.into()`
    /// nobody writes it down, and the compiler takes the only one that the function asks for.
    fn asked_of_input(&self, call: Place, interface: &str) -> Option<Type> {
        let tree = &self.project.file(call.file).tree;
        let Kind::MethodCall { receiver, .. } = *tree.kind(call.node) else {
            return None;
        };
        let input = Place {
            node: receiver,
            ..call
        };
        let ty = self.value(input)?;
        if ty.is_borrowed() == Some(true) {
            return None;
        }
        let asked = match ty.parameter() {
            Some(_) => self.project.asked_traits(call, &ty.name),
            None => self.project.traits_of_input(input),
        };
        // The `Into<Id>` of a `trait Named: Into<Id>`. The `T` of a `trait Named<T>` is not known
        // here.
        let above = self.project.all_supertraits(&asked).into_iter();
        let is_clear =
            |ty: &Type| ty.is_complete() && ty.with_parts().all(|ty| ty.parameter().is_none());
        let above = above
            .filter_map(|place| self.written(place))
            .filter(is_clear);
        let written = asked.iter().filter_map(|&place| self.written(place));
        // After `let other = id`, only the type says it.
        let given = asked.is_empty().then_some(ty);
        let is_it = |ty: &Type| ty.is_one_of(&[interface]);
        let mut all = written.chain(above).chain(given).filter(is_it);
        let mut only = all
            .next()
            .filter(|first| all.all(|other| other == *first))?;
        Some(only.args.pop()?).filter(Type::is_known)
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
        if let Some(place) = self.called_with_all(call) {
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
