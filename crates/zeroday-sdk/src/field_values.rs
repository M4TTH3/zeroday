use std::collections::HashSet;

use zeroday_ast::{ExitKind, NodeId};

use crate::{Code, Kind};

/// How many values, calls and names to look at. Real code has a few.
const MAX_STEPS: usize = 200;

/// Some code that makes a struct, and the calls that lead into the functions around it.
struct Made<'a> {
    code: Code<'a>,
    /// Each call with the function that it goes to. The last one is the closest.
    calls: Vec<(Code<'a>, Code<'a>)>,
}

impl<'a> Code<'a> {
    /// What a field has in the struct that this code makes. For `Limits { delay: x }` and `delay`,
    /// that is the `x`. For a constructor of your own such as `Limits::new(x)`, it is also the `x`
    /// if `new` puts its input into that field, or else the code in `new`, such as the `60` in
    /// `Self { delay: 60 }`.
    ///
    /// ```
    /// use zeroday_sdk::{Code, ProjectCx};
    ///
    /// /// Every `serve(Limits::new(0))` that never stops a slow request.
    /// fn endless<'a>(cx: &ProjectCx<'a>) -> Vec<Code<'a>> {
    ///     let is_endless = |limits: Code| {
    ///         let mut waits = limits.field_values("wait").into_iter();
    ///         waits.any(|wait| wait.number() == Some(0))
    ///     };
    ///     let mut all = cx.calls("crate::serve");
    ///     all.retain(|serve| serve.arg(0).is_some_and(is_endless));
    ///     all
    /// }
    /// ```
    ///
    /// There can be several, for each branch of the constructor and for each `#[cfg(..)]`. It goes
    /// through variables without `mut`, `Ok(..)`, `Some(..)`, `Box::new(..)`, `Arc::new(..)`, `?` and `..base`. It is empty if
    /// it does not know all of them, as for a `..Default::default()` from a derive, a constructor
    /// that changes the struct before it returns it, and one of a library. For a struct with
    /// numbers, the name is `0` or `1`.
    pub fn field_values(self, field: &str) -> Vec<Code<'a>> {
        let mut found = Vec::new();
        let mut todo = vec![Made {
            code: self,
            calls: Vec::new(),
        }];
        for _ in 0..MAX_STEPS {
            let Some(made) = todo.pop() else {
                found.dedup();
                return found;
            };
            let Some(step) = made.step(field) else {
                break;
            };
            found.extend(step.values);
            todo.extend(step.next.into_iter().rev());
        }
        Vec::new()
    }

    /// What this gives at its end, without the ways that give an error. `None` for a function that
    /// we cannot follow.
    fn given_values(self) -> Option<Vec<Code<'a>>> {
        let mut found = Vec::new();
        let mut known = HashSet::new();
        for exit in self.exits_without(|_| false) {
            let value = match (exit.kind, exit.code.kind()) {
                (ExitKind::Panic | ExitKind::Error, _) => continue,
                (ExitKind::Return, Kind::Return { value }) => exit.code.at((*value)?),
                _ => exit.code,
            };
            let others = match exit.kind {
                ExitKind::End => value.ends_of_other_builds(),
                _ => Vec::new(),
            };
            for value in others.into_iter().chain([value]) {
                if value.is_for_good() != Some(false) && known.insert(value) {
                    found.push(value);
                }
            }
        }
        (!found.is_empty()).then_some(found)
    }

    /// If this is a last value of the function, those in the same place for other systems, as the `a`
    /// for the `b` in `{ #[cfg(unix)] { a } #[cfg(windows)] { b } }`.
    fn ends_of_other_builds(self) -> Vec<Code<'a>> {
        let mut found = Vec::new();
        let mut last = self;
        for around in self.around() {
            match *around.kind() {
                Kind::Function { .. } | Kind::Closure { .. } => break,
                Kind::Block { value, .. } if value == Some(last.place.node) => {
                    let ends = around.ends_of_block().into_iter();
                    found.extend(ends.filter(|end| *end != last));
                }
                _ => {}
            }
            last = around;
        }
        found
    }

    /// The last value of a block, and before it the ones for other systems.
    fn ends_of_block(self) -> Vec<Code<'a>> {
        let Kind::Block {
            ref body,
            value: Some(last),
            ..
        } = *self.kind()
        else {
            return Vec::new();
        };
        let tree = &self.source().tree;
        let mut ends = Vec::new();
        if tree.is_conditional(last) {
            // Without a `;`, only these can be a value.
            let has_value = |&node: &NodeId| match tree.kind(node) {
                Kind::Block { value, .. } => value.is_some(),
                Kind::If { otherwise, .. } => otherwise.is_some(),
                Kind::Match { .. } => true,
                _ => false,
            };
            let others = body
                .iter()
                .copied()
                .filter(|&node| tree.is_conditional(node));
            ends.extend(others.filter(has_value));
        }
        ends.push(last);
        ends.into_iter().map(|node| self.at(node)).collect()
    }

    /// The `x` in `Ok(x)`, `Box::new(x)`, `x?` and `&x`.
    fn without_boxes(self) -> Code<'a> {
        let mut at = self;
        loop {
            let args = at.args();
            let is_box = || {
                ["Arc", "Box", "Rc"].iter().any(|name| {
                    at.is_named(&format!("std::{}::{name}::new", module_of(name)))
                        || at.text().starts_with(&format!("{name}::new("))
                })
            };
            let is_call = matches!(at.kind(), Kind::Call { .. });
            at = match args[..] {
                [only] if is_call && (at.is_for_good() == Some(true) || is_box()) => only,
                _ => match at.unwrapped_once() {
                    Some(inside) => inside,
                    None => return at,
                },
            };
        }
    }
}

fn module_of(name: &str) -> &'static str {
    match name {
        "Arc" => "sync",
        "Rc" => "rc",
        _ => "boxed",
    }
}

#[derive(Default)]
struct Step<'a> {
    /// What the field gets.
    values: Vec<Code<'a>>,
    /// All of these have the field too.
    next: Vec<Made<'a>>,
}

impl<'a> Step<'a> {
    fn go(next: Vec<Made<'a>>) -> Self {
        Step {
            next,
            ..Step::default()
        }
    }
}

impl<'a> Made<'a> {
    fn step(self, field: &str) -> Option<Step<'a>> {
        let code = self.code.without_boxes();
        let same = |next: Code<'a>, calls| Step::go(vec![Made { code: next, calls }]);
        Some(match *code.kind() {
            // A way that gives an error makes no struct.
            _ if code.is_for_good() == Some(false) => Step::default(),
            Kind::New {
                ref fields, base, ..
            } => {
                let tree = &code.source().tree;
                let mut values = Vec::new();
                // With `#[cfg(..)]`, there can be several with this name.
                let mut has_always = false;
                for &node in fields {
                    let (name, value) = code.at(node).name_and_value();
                    if name == field {
                        values.push(self.outside(value));
                        has_always |= !tree.is_conditional(node);
                    }
                }
                let next = match base {
                    Some(base) if !has_always => same(code.at(base), self.calls).next,
                    None if values.is_empty() => return None,
                    _ => Vec::new(),
                };
                Step { values, next }
            }
            // Who knows what somebody wrote into it before.
            Kind::Path { .. } if code.is_mutable_reference() => return None,
            Kind::Path { .. } => match self.given(code) {
                Some((given, calls)) => same(given, calls),
                None => same(code.only_value()?, self.calls),
            },
            Kind::If {
                then,
                otherwise: Some(otherwise),
                ..
            } => self.each(code, &[then, otherwise]),
            Kind::Match { ref arms, .. } => {
                let bodies = arms.iter().filter_map(|&arm| code.at(arm).body());
                let bodies: Vec<_> = bodies.map(|body| body.place.node).collect();
                self.each(code, &bodies)
            }
            Kind::Block {
                label: None,
                value: Some(_),
                ..
            } => {
                let ends = code.ends_of_block().into_iter();
                let ends: Vec<_> = ends.map(|end| end.place.node).collect();
                self.each(code, &ends)
            }
            // `Pair(1, 2)`
            Kind::Call { .. } if code.makes_numbered_struct() => {
                let value = code.arg(field.parse().ok()?)?;
                Step {
                    values: vec![self.outside(value)],
                    ..Step::default()
                }
            }
            Kind::Call { .. } | Kind::MethodCall { .. } => {
                let functions = code.sure_targets();
                let is_known =
                    !functions.is_empty() && functions.iter().all(|f| f.body().is_some());
                if !is_known {
                    return None;
                }
                let mut next = Vec::new();
                for function in functions {
                    // A function that calls itself has no end here.
                    if self.calls.iter().any(|(_, other)| *other == function) {
                        return None;
                    }
                    for value in function.given_values()? {
                        let mut calls = self.calls.clone();
                        calls.push((code, function));
                        next.push(Made { code: value, calls });
                    }
                }
                Step::go(next)
            }
            // A branch with a `return` gives nothing here.
            _ if code.always_leaves() => Step::default(),
            _ => return None,
        })
    }

    fn each(self, code: Code<'a>, nodes: &[NodeId]) -> Step<'a> {
        let next = nodes.iter().map(|&node| Made {
            code: code.at(node),
            calls: self.calls.clone(),
        });
        Step::go(next.collect())
    }

    /// If some code is an input of the function that it is in, what the call gives for that.
    fn given(&self, code: Code<'a>) -> Option<(Code<'a>, Vec<(Code<'a>, Code<'a>)>)> {
        let ((call, function), rest) = self.calls.split_last()?;
        let input = code.created_by()?;
        let is_all = match *input.kind() {
            Kind::Param { pattern, .. } => {
                let pattern = input.at(pattern).kind();
                matches!(
                    pattern,
                    Kind::Binding { mutable: false, .. } | Kind::Path { .. }
                )
            }
            _ => false,
        };
        if !is_all {
            return None;
        }
        let mut pairs = call.args_for(*function).into_iter();
        let (_, given) = pairs.find(|(one, _)| *one == input)?;
        Some((given, rest.to_vec()))
    }

    /// Where a value comes from, if functions only pass it on.
    fn outside(&self, value: Code<'a>) -> Code<'a> {
        let mut at = Made {
            code: value,
            calls: self.calls.clone(),
        };
        let mut found = value;
        for _ in 0..MAX_STEPS {
            let code = at.code.unwrapped();
            // What the function wrote into it is only known in there.
            if code.is_mutable_reference() {
                break;
            }
            if let Some((given, calls)) = at.given(code) {
                found = given;
                at = Made { code: given, calls };
            } else if let Some(value) = code.only_value() {
                at.code = value;
            } else {
                break;
            }
        }
        found
    }
}

impl Code<'_> {
    /// Whether this makes a struct such as `Pair(1, 2)`.
    fn makes_numbered_struct(self) -> bool {
        let definitions = self.definitions();
        let is_struct = |code: &Code| matches!(code.kind(), Kind::TypeDef { .. });
        !definitions.is_empty() && definitions.iter().all(is_struct)
    }
}
