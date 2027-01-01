//! Finds out which part of a variable a value is, and puts values together.

use zeroday_ast::steps::{self, Part, Shape, Spot};
use zeroday_ast::{Kind, NodeId, Span, Through, Type};

use super::reading::Reading;
use super::{Builder, FIXED};
use crate::fields::Path;
use crate::graph::{Action, Value};
use crate::library;

impl Builder<'_> {
    /// The value at some place, as `node` reads it.
    pub(super) fn read_spot(&mut self, reading: &Reading, node: NodeId, spot: &Spot) -> Value {
        let known = reading.value(spot.var);
        let is_pattern = matches!(
            self.tree.kind(node),
            Kind::Assign { .. } | Kind::Binding { .. } | Kind::Named { .. }
        );
        if is_pattern {
            return self.taken_apart(reading, node, spot, known);
        }
        // The code of the whole value has a type. For a part of a part, there is no such code.
        let mut source = reading.source(spot.var);
        spot.parts.iter().fold(known.read_at(node), |value, &part| {
            let of = source.take();
            match part {
                Part::Field(name) => self.field(of, self.text(name), value),
                Part::Number(number) => self.field(of, &number.to_string(), value),
                Part::At(index) => self.item(reading, of, index, value),
                Part::Behind | Part::Slice => {
                    of.map_or(value, |of| self.unless_changing(of, value))
                }
                // `x?`
                Part::Ok => of.map_or(value, |of| self.data_in(of, 0, value)),
                _ => value,
            }
        })
    }

    /// The `user.name` of a `user`.
    fn field(&self, of: Option<NodeId>, name: &str, value: Value) -> Value {
        match of.is_some_and(|of| self.gives_the_inside(of, name)) {
            true => value,
            false => value.part(self.about.fields.part(name)),
        }
    }

    /// The `list[index]` of a `list`.
    fn item(
        &self,
        reading: &Reading,
        of: Option<NodeId>,
        index: steps::Var,
        value: Value,
    ) -> Value {
        let Some(of) = of else {
            return value.part(Path::VAGUE);
        };
        let is_in_a_list = reading
            .source(index)
            .is_some_and(|index| self.is_in_a_list(of, index));
        if is_in_a_list {
            return self.unless_changing(of, value);
        }
        let ty = self.project.type_of(self.place(of));
        let is_map = |ty: &Type| {
            library::is_a_map(self.project.libraries(), ty) && !self.project.is_own(&ty.name)
        };
        let is_map = ty.is_some_and(|ty| ty.with_target().any(is_map));
        // The value of a pair, and not its key.
        value.part(match is_map {
            true => self.about.fields.in_tuple(1, 2),
            false => Path::VAGUE,
        })
    }

    /// What a pattern takes out of a value, such as the `x` in `Some((x, _))`.
    fn taken_apart(
        &mut self,
        reading: &Reading,
        step: NodeId,
        spot: &Spot,
        mut value: Value,
    ) -> Value {
        // In `let User { name, .. }: &User = &guard`, that is the name of `guard.user`.
        if self.is_another_type(self.statement_of(step)) {
            value = value.part(Path::VAGUE);
        }
        let mut parts = &spot.parts[..];
        // The item of a `for` is like the list to us.
        if let [Part::Some, rest @ ..] = parts
            && reading.is_an_item(spot.var)
        {
            parts = rest;
        }
        // How many `Ok(..)` and `Some(..)` are right around the part.
        let mut depth = 0;
        let mut names: Option<&[String]> = None;
        for part in parts {
            let around = std::mem::replace(&mut depth, 0);
            let case = names.take();
            let is_own =
                case.is_none_or(|names| names.iter().any(|name| self.project.is_own(name)));
            let at = |name: &str| {
                let types = case.unwrap_or_default().iter();
                self.about.fields.part_of(types, name)
            };
            value = match (*part, value) {
                (Part::Some, _) => {
                    depth = around + 1;
                    value
                }
                (Part::Ok, _) => {
                    depth = around + 1;
                    match value {
                        Value::In(_, code, _) => self.data_in(code, around, value),
                        value => value,
                    }
                }
                // For `Err(error)`, the data is in the `Ok`.
                (Part::Error, Value::In(_, code, _)) => {
                    if self.follows_errors() {
                        let statement = self.statement_of(step);
                        self.error_in(statement, code, around, value)
                    } else if self.has_harmless_error(code, around) {
                        FIXED
                    } else {
                        value
                    }
                }
                (Part::Case(path), value) => {
                    names = Some(self.file.names.globals(path));
                    value
                }
                (Part::Field(name), value) => value.part(at(self.text(name))),
                (Part::Number(number), value) if is_own => value.part(at(&number.to_string())),
                (Part::Inside, value) if is_own => value.part(at("0")),
                // `Json(user)` of a library.
                (Part::Inside, value) if case.is_some_and(|names| !names.is_empty()) => value,
                (Part::Number(_) | Part::Last(_) | Part::Inside, value) => value.part(Path::VAGUE),
                (Part::Any | Part::At(_) | Part::Slice | Part::Behind | Part::Error, value) => {
                    value
                }
            };
        }
        value
    }

    /// The input of a closure that is taken apart. If its type is there, that says what is in the
    /// fields, and the `end` in `|Head { end, .. }: Head|` is only one of those.
    pub(super) fn input_of_closure(&mut self, param: NodeId, given: Value) -> Value {
        let has_type_and_parts = self.tree.input(param).is_some_and(|input| {
            let is_name = matches!(self.tree.kind(input.pattern), Kind::Binding { .. });
            input.ty.is_some() && !is_name
        });
        if !has_type_and_parts || !self.about.through_fields {
            return given;
        }
        let input = self.new_value();
        self.set(param, input, vec![given]);
        Value::In(input, param, Path::WHOLE)
    }

    /// A list, a tuple, a range or a struct.
    pub(super) fn make_parts(
        &mut self,
        reading: &Reading,
        node: NodeId,
        what: Shape,
        parts: &[(Part, steps::Var)],
        base: Option<steps::Var>,
    ) -> Value {
        let values = parts.iter().map(|&(_, var)| reading.value(var));
        let values: Vec<Value> = values.collect();
        match (what, &values[..]) {
            (Shape::List | Shape::Result, _) => self.made_of(node, values),
            (Shape::Range, &[only]) => only,
            (Shape::Range, _) => self.mixed(node, values),
            (Shape::Tuple, _) => {
                let count = values.len();
                let parts = values.into_iter().enumerate().map(|(number, value)| {
                    let at = self.about.fields.in_tuple(number, count);
                    // Only the first few have a place of their own.
                    match at.is_vague() {
                        true => (Path::WHOLE, value.part(Path::VAGUE)),
                        false => (at, value),
                    }
                });
                let parts = parts.collect();
                self.make(node, parts)
            }
            (Shape::Type(ty), _) => {
                let types = self.file.names.globals(ty);
                let at = |part: Part| {
                    let name = match part {
                        Part::Field(name) => self.text(name).to_owned(),
                        Part::Number(number) => number.to_string(),
                        _ => String::new(),
                    };
                    self.about.fields.part_of(types.iter(), &name).all_of_it()
                };
                let fields = parts.iter().zip(values);
                let fields = fields.map(|(&(part, _), value)| (at(part), value));
                let base = base.map(|base| (Path::WHOLE, reading.value(base)));
                let all = fields.chain(base).collect();
                self.make(node, all)
            }
        }
    }

    /// Makes a struct or a tuple from its parts.
    fn make(&mut self, node: NodeId, parts: Vec<(Path, Value)>) -> Value {
        let is_fixed = |(_, part): &(Path, Value)| matches!(part, Value::Fixed(_));
        if parts.iter().all(is_fixed) {
            return FIXED;
        }
        let var = self.new_value();
        for &(at, value) in &parts {
            self.point(var, at, value);
        }
        self.step(node, Action::Make(var, parts));
        Value::In(var, node, Path::WHOLE)
    }

    /// Whether there is a `&` in the type between a pattern and its value. Only a reference
    /// can turn into one of another type.
    pub(super) fn is_a_reference(&self, pattern: NodeId, value: NodeId) -> bool {
        let [pattern, value] = [pattern, value].map(|id| self.tree.node(id).span);
        let ty = Span {
            start: pattern.end,
            end: value.start,
        };
        self.text(ty).contains('&')
    }

    /// The call and the `request` in `*request.uri_mut() = a`.
    pub(super) fn set_through_a_method(&self, target: NodeId) -> Option<(NodeId, NodeId)> {
        let (call, Through::Sign(_)) = self.tree.behind(target)? else {
            return None;
        };
        let receiver = self.tree.call(call)?.receiver?;
        let is_it = matches!(self.name_of(call), Some("uri_mut" | "url_mut"));
        is_it.then_some((call, receiver))
    }

    /// Whether this is the call in `*request.uri_mut() = a`, which runs with the `a`.
    pub(super) fn is_set_through(&self, call: NodeId) -> bool {
        let mut around = self.tree.around(call);
        let (Some(target), Some(statement)) = (around.next(), around.next()) else {
            return false;
        };
        let is_target = matches!(self.tree.kind(statement),
            Kind::Assign { target: written, .. } if *written == target);
        is_target && self.set_through_a_method(target).is_some()
    }
}
