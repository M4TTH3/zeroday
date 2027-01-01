//! Puts values into variables, as `let`, `x = y` and the inputs of a function do.

use std::collections::HashSet;

use zeroday_ast::steps::{EndKind, Is, Part, Sign, Spot, StepKind, Test, Var};
use zeroday_ast::{Kind, NodeId, Span};

use super::Cutter;

/// How many parts a spot has before we make a reference to it. Real code has up to 8. Each name in a
/// deep pattern has all the parts above it, so without a limit a small file can need a lot of memory.
const MAX_PARTS: usize = 16;

impl Cutter<'_> {
    /// Says that a pattern was looked at, and every part before all of it.
    pub(super) fn read(&mut self, pattern: NodeId) {
        match self.can_be_missing(pattern) {
            true => {
                self.conditional(pattern, |cutter| {
                    cutter.read_always(pattern);
                    None
                });
            }
            false => self.read_always(pattern),
        }
    }

    /// The same for a pattern that is there for sure, also with a `#[cfg]`.
    pub(super) fn read_always(&mut self, pattern: NodeId) {
        match self.tree.kind(pattern) {
            Kind::Path { .. } | Kind::Literal(_) => {}
            Kind::Binding { inner, .. } => inner.iter().for_each(|&inner| self.read(inner)),
            Kind::Pattern { parts, .. } | Kind::AnyOf { options: parts } => {
                parts.iter().for_each(|&part| self.read(part));
            }
            Kind::Named { value, .. } => self.read(*value),
            // `t!("for")` in `t!("for") => a()` is no code that runs.
            Kind::Macro { .. } => {}
            _ => {
                self.steps_of(pattern);
                return;
            }
        }
        self.done(pattern);
    }

    /// Puts a value into the variables of a pattern. `step` is the code that does it.
    pub(super) fn bind(&mut self, step: NodeId, pattern: NodeId, from: &Spot) {
        match self.tree.kind(pattern) {
            Kind::Binding { inner, .. } => {
                if let Some(to) = self.variable(pattern) {
                    let from = from.clone();
                    let kind = match self.is_reference(pattern) {
                        Some(is_mutable) => StepKind::Ref {
                            to,
                            of: from,
                            is_mutable,
                        },
                        None => StepKind::Copy { to, from },
                    };
                    self.out.made(pattern, kind);
                    self.out.has_value(pattern, to);
                }
                inner.iter().for_each(|&inner| self.bind(step, inner, from));
            }
            Kind::AnyOf { options } => self.bind_one_of(step, options, from),
            Kind::Pattern { path, parts } => self.bind_parts(step, pattern, *path, parts, from),
            _ => {}
        }
    }

    /// Only one of these fits. So `Named(x) | Known(x)` gives `x` one of the two, and the second one
    /// does not replace the first.
    fn bind_one_of(&mut self, step: NodeId, options: &[NodeId], from: &Spot) {
        let has_names = |&option: &NodeId| {
            let mut inside = self.tree.inside(option);
            inside.any(|id| matches!(self.tree.kind(id), Kind::Binding { .. }))
        };
        if !options.iter().any(has_names) {
            return;
        }
        let blocks: Vec<_> = options.iter().map(|_| self.out.block()).collect();
        let after = self.out.block();
        self.out.any_of(step, blocks.clone());
        for (&option, block) in options.iter().zip(blocks) {
            self.out.start(block);
            self.bind(step, option, from);
            self.out.goto(step, after);
        }
        self.out.start(after);
    }

    fn bind_parts(
        &mut self,
        step: NodeId,
        pattern: NodeId,
        path: Option<NodeId>,
        parts: &[NodeId],
        from: &Spot,
    ) {
        let list = from;
        let (from, has_one) = match path {
            Some(path) => self.inside(path, from),
            None if self.text_of(pattern).starts_with('[') => (from.part(Part::Any), true),
            None => (from.clone(), self.is_in_brackets(pattern, parts)),
        };
        let from = self.short(pattern, from);
        let places = self.places(parts, path.is_some());
        for (&part, place) in parts.iter().zip(places) {
            let (part, at) = match *self.tree.kind(part) {
                Kind::Named { name, value } => {
                    let from = from.part(self.field(name));
                    let field = self.made(part, |to| StepKind::Copy { to, from });
                    self.out.has_value(part, field);
                    (value, field.into())
                }
                Kind::Binding {
                    inner: Some(inner), ..
                } if self.text_of(inner) == ".." => (part, list.part(Part::Slice)),
                _ if has_one => (part, from.clone()),
                _ => (part, from.part(place)),
            };
            self.bind(step, part, &at);
        }
    }

    /// Whether a pattern is `(a)`, which is the same as `a`. But `(a,)` has one part.
    fn is_in_brackets(&self, pattern: NodeId, parts: &[NodeId]) -> bool {
        let end = self.tree.node(pattern).span.end;
        let after = |&only: &NodeId| Span {
            start: self.tree.node(only).span.end,
            end,
        };
        matches!(parts, [only] if !self.text(after(only)).contains(','))
    }

    /// What is in something with this name, such as the `Circle` of `Circle(size)`. `Ok` and `Some`
    /// have one value, and the others can have several.
    fn inside(&self, name: NodeId, from: &Spot) -> (Spot, bool) {
        let is = |std: &str| self.is_of_std(name, &[std]);
        match name {
            _ if is("Ok") => (from.part(Part::Ok), true),
            _ if is("Some") => (from.part(Part::Some), true),
            _ if is("Err") => (from.part(Part::Error), true),
            _ => (from.part(Part::Case(name)), false),
        }
    }

    /// Where each of the parts of `(a, .., b)` or `Circle(size)` is.
    fn places(&self, parts: &[NodeId], has_name: bool) -> Vec<Part> {
        let rest = parts.iter().position(|&part| self.text_of(part) == "..");
        let places = (0..parts.len()).map(|number| match rest {
            _ if parts.len() == 1 && has_name => Part::Inside,
            Some(rest) if number > rest => Part::Last((parts.len() - 1 - number) as u32),
            _ => Part::Number(number as u32),
        });
        places.collect()
    }

    /// The same spot with only a few parts.
    fn short(&mut self, node: NodeId, spot: Spot) -> Spot {
        if spot.parts.len() < MAX_PARTS {
            return spot;
        }
        let to_it = self.made(node, |to| StepKind::Ref {
            to,
            of: spot,
            is_mutable: false,
        });
        to_it.into()
    }

    /// Whether a variable is made with `ref name`, or with `ref mut name`. Then it is a reference to
    /// the value, and not a copy. Gives whether there is a `mut`.
    fn is_reference(&self, binding: NodeId) -> Option<bool> {
        let start = self.tree.node(binding).span.start as usize;
        let before = self.tree.source()[..start].trim_end();
        let without = before.strip_suffix("mut").map(str::trim_end);
        let is_mutable = without.is_some();
        let before = without.unwrap_or(before);
        // A comment in the line above can end with the same word.
        let line = before.rsplit('\n').next().unwrap_or_default();
        let is_reference = before.ends_with("ref") && !line.contains("//");
        is_reference.then_some(is_mutable)
    }

    // Statements

    /// The inputs of a function.
    pub(super) fn inputs(&mut self, params: &[NodeId]) {
        // After `#[cfg(unix)] a: A`, an input can have another number.
        let mut conditional = 0;
        for (number, &param) in (0..).zip(params) {
            let numbers = (number - conditional, number);
            conditional += u32::from(self.tree.is_conditional(param));
            match self.can_be_missing(param) {
                true => {
                    self.conditional(param, |cutter| {
                        cutter.input(param, numbers);
                        None
                    });
                }
                false => self.input(param, numbers),
            }
        }
    }

    fn input(&mut self, param: NodeId, (first, last): (u32, u32)) {
        let Kind::Param { pattern, .. } = *self.tree.kind(param) else {
            self.steps_of(param);
            return;
        };
        let is_name = matches!(self.tree.kind(pattern), Kind::Binding { inner: None, .. });
        let name = match is_name && self.is_reference(pattern).is_none() {
            true => self.variable(pattern),
            false => None,
        };
        let to = name.unwrap_or_else(|| self.out.var());
        self.out.made(param, StepKind::Input { to, first, last });
        self.out.has_value(param, to);
        if name.is_some() {
            self.out.has_value(pattern, to);
        }
        self.read(pattern);
        if name.is_none() {
            self.bind(param, pattern, &to.into());
        }
        self.done(param);
    }

    /// `let pattern = value else { .. }`
    pub(super) fn create(
        &mut self,
        node: NodeId,
        pattern: NodeId,
        value: Option<NodeId>,
        otherwise: Option<NodeId>,
    ) {
        let Some(value) = value else {
            self.declare(node);
            self.read(pattern);
            return self.done(node);
        };
        let from = match self.tree.kind(pattern) {
            Kind::Binding { .. } if self.is_reference(pattern).is_none() => self.something(value),
            _ if self.sets_what_it_reads(pattern, value) => self.something(value),
            _ => self.reference(value),
        };
        if let Some(otherwise) = otherwise {
            let (yes, no) = (self.out.block(), self.out.block());
            let is = Is::Like(pattern);
            let kind = EndKind::Branch {
                test: Some(Test { on: from, is }),
                ways: vec![yes, no],
            };
            self.out.end(node, kind);
            self.out.start(no);
            self.says(node, false, false);
            self.value(otherwise);
            // It always leaves.
            self.out.end(otherwise, EndKind::Never);
            self.out.start(yes);
            self.says(node, false, true);
        }
        self.read(pattern);
        self.bind_code(node, pattern, value, from);
        self.done(node);
    }

    /// Whether this is `#[cfg(unix)] let (a, b) = a;` with an `a` from before. For us, both are the
    /// same variable. So a reference to the old one would lead to the new one.
    fn sets_what_it_reads(&self, pattern: NodeId, value: NodeId) -> bool {
        let names = &self.file.names;
        let first = |id| Some(names.first_version(names.variable(id)?));
        let set: HashSet<_> = self.tree.inside(pattern).filter_map(first).collect();
        let mut read = self.tree.inside(value).filter_map(first);
        read.any(|variable| set.contains(&variable))
    }

    /// Like [`Cutter::bind`], for the code of a value. Takes `(a, b) = (c, d)` apart.
    fn bind_code(&mut self, step: NodeId, pattern: NodeId, code: NodeId, from: Var) {
        if let (Kind::Pattern { path: None, parts }, Kind::List { items }) =
            (self.tree.kind(pattern), self.tree.kind(code))
        {
            let is_rest = |&part: &NodeId| self.text_of(part) == "..";
            if parts.len() == items.len() && !parts.iter().any(is_rest) {
                for (&part, &item) in parts.iter().zip(items) {
                    if let Some(from) = self.out.value_of(item) {
                        self.bind_code(step, part, item, from);
                    }
                }
                return;
            }
        }
        self.bind(step, pattern, &from.into());
    }

    /// `target = value`, or with an operator as in `target += value`.
    pub(super) fn assign(&mut self, node: NodeId, target: NodeId, op: Option<Span>, value: NodeId) {
        let from = self.something(value);
        if let Some(sign) = op {
            let at = self.reference(target).into();
            let sign = Some(Sign::Written(sign));
            return self.out.done_by(node, StepKind::Add { at, sign, from });
        }
        let mut changes = Vec::new();
        self.targets(node, target, from.into(), &mut changes);
        if let [_] = changes[..]
            && let Some(only) = changes.pop()
        {
            return self.out.done_by(node, only);
        }
        for change in changes {
            self.out.made(node, change);
        }
        self.done(node);
    }

    /// Finds what `(a, b.c) = value` changes. All that a pattern can look like can be there, but to
    /// the parser it is `Circle(size)` as a call and `User { name }` as a new value.
    fn targets(&mut self, node: NodeId, target: NodeId, from: Spot, changes: &mut Vec<StepKind>) {
        let tree = self.tree;
        match tree.kind(target) {
            _ if matches!(self.text_of(target), "_" | "..") => self.done(target),
            Kind::List { items } => {
                let from = self.short(target, from);
                let is_tuple = self.text_of(target).starts_with('(');
                let places = self.places(items, false);
                for (&item, place) in items.iter().zip(places) {
                    let part = if is_tuple { place } else { Part::Any };
                    self.targets(node, item, from.part(part), changes);
                }
                self.done(target);
            }
            Kind::Call { callee, args } if matches!(tree.kind(*callee), Kind::Path { .. }) => {
                let (from, has_one) = self.inside(*callee, &from);
                let from = self.short(target, from);
                let places = self.places(args, true);
                for (&arg, place) in args.iter().zip(places) {
                    let from = if has_one {
                        from.clone()
                    } else {
                        from.part(place)
                    };
                    self.targets(node, arg, from, changes);
                }
                self.done(target);
            }
            Kind::New { ty, fields, .. } => {
                let from = self.short(target, from.part(Part::Case(*ty)));
                for &field in fields {
                    let name = tree.kind(field).name();
                    let from = from.part(name.map_or(Part::Any, |name| self.field(name)));
                    match *tree.kind(field) {
                        Kind::Named { value, .. } => {
                            self.targets(node, value, from, changes);
                            self.done(field);
                        }
                        _ => self.targets(node, field, from, changes),
                    }
                }
                self.done(target);
            }
            Kind::Path { .. } if let Some(to) = self.variable(target) => {
                self.done(target);
                self.out.has_value(target, to);
                changes.push(StepKind::Copy { to, from });
            }
            _ => {
                let at = self.reference(target).into();
                let from = match from.parts.is_empty() {
                    true => from.var,
                    false => self.made(node, |to| StepKind::Copy { to, from }),
                };
                changes.push(StepKind::Replace { at, from });
            }
        }
    }
}
