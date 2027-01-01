//! What else changes with a variable, as `name` does after `let r = &mut name`.

use std::collections::HashSet;

use zeroday_ast::{CallFact, Kind, NodeId, Place, Type, TypeFact};

use super::{Builder, MAX_TARGETS};
use crate::fields::{Fields, Meeting, Path};
use crate::graph::{Change, Value, Var};
use crate::library;

/// What only the builder needs to know about a variable.
#[derive(Clone, Default)]
pub(super) struct Note {
    /// Whether it is declared with `mut`.
    pub is_mutable: bool,
    /// Whether it changes without `mut`, like a `Mutex`.
    pub is_shared: bool,
    /// Whether it is an input that the caller still has, such as
    /// `list: &mut Vec<u8>`.
    pub belongs_to_caller: bool,
    /// What it points to, as in `let r = &mut name`.
    pub targets: Vec<Link>,
    /// What it may be a part of, as in `let first = list.get_mut(0)`.
    pub owner: Option<Link>,
}

/// Another place that changes with a variable, or with a part of it. After
/// `let w = Worker { list: &mut user.names }`, that is so for `w.list` and
/// `user.names`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Link {
    /// The part of the variable.
    pub at: Path,
    /// The other variable, and the part of that.
    pub to: Var,
    pub part: Path,
    /// Whether it is only one of several there, such as `names[0]`. The others stay as they
    /// are if somebody writes to it.
    pub is_an_item: bool,
    /// Whether it is a field such as an `Arc<DashMap>`, which others can have too. That only
    /// changes when something writes into the map, and not in each call that gets it.
    pub is_shared: bool,
}

impl Link {
    /// Both are the same as a whole.
    pub fn whole(to: Var) -> Self {
        Link {
            at: Path::WHOLE,
            to,
            part: Path::WHOLE,
            is_an_item: false,
            is_shared: false,
        }
    }

    /// The same for somebody who only has a part of the variable.
    pub fn read(self, part: Path, fields: &Fields) -> Option<Link> {
        match fields.meet(self.at, part) {
            Meeting::Apart => None,
            Meeting::Together(rest, beyond) => Some(Link {
                at: rest.all_of_it(),
                part: self.part.then(beyond),
                ..self
            }),
        }
    }

    /// The same for a value that has this one at some place.
    pub fn inside(self, place: Path) -> Self {
        Link {
            at: place.then(self.at).all_of_it(),
            ..self
        }
    }

    /// The same for something that is made of it, but can look different.
    pub fn vague(self) -> Self {
        Link {
            at: Path::WHOLE,
            part: self.part.then(Path::VAGUE),
            ..self
        }
    }
}

impl Builder<'_> {
    /// The part that some code writes to. The type can tell which others are apart from
    /// it. `code` is what reads it.
    pub(super) fn typed(&self, code: NodeId, part: Path) -> Path {
        let mut fields = Vec::new();
        let mut node = code;
        loop {
            node = match self.tree.kind(node) {
                Kind::Field { of, name } => {
                    if !self.gives_the_inside(*of, self.text(*name)) {
                        fields.push((*of, self.text(*name)));
                    }
                    *of
                }
                Kind::Borrow { value, .. }
                | Kind::Await { value }
                | Kind::Cast { value, .. }
                | Kind::OrReturn { value }
                | Kind::Unary { value, .. } => *value,
                _ => break,
            };
        }
        let is_unsure = fields
            .iter()
            .any(|(_, name)| self.about.fields.is_unsure(name));
        if part.is_vague() || fields.len() > part.parts().len() || !is_unsure {
            return part;
        }
        let parts = fields.iter().rev().flat_map(|&(of, name)| {
            let place = Place {
                file: self.file_id,
                node: of,
            };
            let ty = self.project.type_of(place);
            let types = ty.iter().flat_map(|ty| ty.with_target()).map(|ty| &ty.name);
            self.about.fields.part_of(types, name).parts().to_vec()
        });
        let parts: Vec<_> = parts.collect();
        part.ending_with(&parts)
    }

    /// Whether some code is `&mut name`, also as a pointer.
    pub(super) fn is_borrowed(&self, code: NodeId) -> bool {
        match self.tree.kind(code) {
            Kind::Cast { value, .. } => self.is_borrowed(*value),
            Kind::Borrow { mutable, .. } => *mutable,
            _ => false,
        }
    }

    /// What a value lets others change, such as `name` for `&mut name`.
    pub(super) fn targets(&self, value: Value) -> Vec<Link> {
        let Value::In(var, node, part) = value else {
            return Vec::new();
        };
        let own = || Link {
            part: self.typed(node, part),
            is_an_item: self.is_an_item(node),
            ..Link::whole(var)
        };
        if self.is_borrowed(node) {
            return vec![own()];
        }
        let note = &self.notes[var.0 as usize];
        let targets = note.targets.iter();
        let targets = targets.filter_map(|link| link.read(part, self.about.fields));
        let is_shared = !note.is_shared && self.can_change_inside(node);
        let itself = (note.is_shared || is_shared).then(|| Link { is_shared, ..own() });
        targets.chain(itself).collect()
    }

    /// The input or variable that a value without `&mut` is a reference to.
    pub(super) fn owner_of(&self, value: Value) -> Option<Link> {
        let Value::In(var, node, part) = value else {
            return None;
        };
        let note = &self.notes[var.0 as usize];
        let owner = note
            .owner
            .and_then(|link| link.read(part, self.about.fields));
        let own = || Link {
            part: self.typed(node, part),
            is_an_item: self.is_an_item(node),
            ..Link::whole(var)
        };
        owner.or_else(|| note.belongs_to_caller.then(own))
    }

    /// Whether a value is made of others that are moved into it, as in
    /// `Worker { rx }` and `Worker::new(rx)`.
    pub(super) fn takes_in(&self, node: NodeId) -> bool {
        match self.tree.kind(node) {
            Kind::New { .. } => true,
            Kind::Call { callee, args } => {
                let is_type = match self.tree.kind(*callee) {
                    Kind::Path { segments, .. } => segments
                        .iter()
                        .rev()
                        .nth(1)
                        .is_some_and(|&ty| self.text(ty).starts_with(char::is_uppercase)),
                    _ => false,
                };
                let is_lent = |&arg: &NodeId| matches!(self.tree.kind(arg), Kind::Borrow { .. });
                is_type && !args.iter().any(is_lent)
            }
            _ => false,
        }
    }

    /// Notes that a variable now has a value in it, so writing to it can change more.
    /// `at` says which part of it that is.
    pub(super) fn point(&mut self, var: Var, at: Path, value: Value) {
        let targets = self.link_part(var, at, value);
        let Value::In(from, node, _) = value else {
            return;
        };
        // After `let b = a.clone()` for an `Arc<Mutex<A>>`, both are the same. After
        // `let b = Worker { a }`, what goes into `a` also gets into `b`.
        if self
            .name_of(node)
            .is_some_and(|name| self.project.effect_of(name).is(CallFact::SamePlace))
            || self.takes_in(node)
        {
            for target in targets {
                if target.is_shared || self.note(target.to).is_shared {
                    let back = Link {
                        at: target.part.all_of_it(),
                        to: var,
                        part: at.then(target.at),
                        is_an_item: false,
                        is_shared: target.is_shared,
                    };
                    self.point_to(target.to, vec![back]);
                }
            }
        }
        // `let mut copy = list.name()` can be changed without changing `list`.
        let is_copy = self.vars[var.0 as usize].is_named
            && self.note(var).is_mutable
            && !self.is_a_part(value);
        if from != var && !is_copy {
            let owner = self.owner_of(value);
            let owner = owner.filter(|owner| owner.to != var).map(|owner| Link {
                at: at.then(owner.at).all_of_it(),
                ..owner
            });
            let own = &mut self.note(var).owner;
            *own = owner.or(*own);
        }
    }

    /// Whether a value is still in what it came from, and not a copy.
    fn is_a_part(&self, value: Value) -> bool {
        let Value::In(_, mut node, _) = value else {
            return false;
        };
        let mut has_method = false;
        loop {
            node = match self.tree.kind(node) {
                Kind::MethodCall {
                    receiver, method, ..
                } => {
                    let name = self.text(*method);
                    if library::gives_a_part(self.project.libraries(), name)
                        || self.about.shared_types.lends(name)
                    {
                        return true;
                    }
                    if !self.project.effect_of(name).is(CallFact::SameParts) {
                        return false;
                    }
                    has_method = true;
                    *receiver
                }
                Kind::Borrow { value, .. }
                | Kind::OrReturn { value }
                | Kind::Await { value }
                | Kind::Cast { value, .. }
                | Kind::Unary { value, .. } => *value,
                _ => return !has_method,
            };
        }
    }

    /// Links a part of a variable to what its new value can point to, and gives that.
    pub(super) fn link_part(&mut self, var: Var, at: Path, value: Value) -> Vec<Link> {
        let targets = self.targets(value);
        let links = targets.iter().map(|link| link.inside(at));
        self.point_to(var, links.collect());
        targets
    }

    pub(super) fn point_to(&mut self, var: Var, targets: Vec<Link>) {
        for target in targets {
            let known = &mut self.notes[var.0 as usize].targets;
            if target.to == var || known.contains(&target) {
                continue;
            }
            match known.len() < MAX_TARGETS {
                true => known.push(target),
                false => self.is_cut = true,
            }
        }
    }

    /// Whether this is the `..` in `list[..]`.
    fn is_all_of_it(&self, index: NodeId) -> bool {
        self.text(self.tree.node(index).span) == ".."
    }

    /// Whether some code is an item of a list, or a part of one.
    pub(super) fn is_an_item(&self, mut node: NodeId) -> bool {
        loop {
            node = match self.tree.kind(node) {
                Kind::Index { of, index } if self.is_all_of_it(*index) => *of,
                Kind::Index { .. } => return true,
                Kind::Borrow { value, .. }
                | Kind::Cast { value, .. }
                | Kind::Unary { value, .. }
                | Kind::Field { of: value, .. } => *value,
                _ => return false,
            };
        }
    }

    /// The variables that change if somebody writes to a value, each with the part that
    /// does.
    pub(super) fn behind(&mut self, value: Value, is_borrowed: bool) -> Vec<Link> {
        let Value::In(var, node, part) = value else {
            return Vec::new();
        };
        let part = self.typed(node, part);
        let is_input = self.notes[var.0 as usize].belongs_to_caller;
        let note = self.note(var);
        let is_direct = is_borrowed || is_input || note.is_mutable || note.is_shared;
        let first = Link {
            part,
            is_an_item: self.is_an_item(node),
            ..Link::whole(var)
        };
        let mut found: Vec<Link> = is_direct.then_some(first).into_iter().collect();
        let mut seen = HashSet::from([(first.at, var, part)]);
        let mut todo = vec![first];
        while let Some(before) = todo.pop() {
            let note = &self.notes[before.to.0 as usize];
            let links = note.targets.iter().chain(&note.owner);
            for link in links.filter_map(|link| link.read(before.part, self.about.fields)) {
                if found.len() == MAX_TARGETS {
                    self.is_cut = true;
                    return found;
                }
                let at = before.at.then(link.at).all_of_it();
                if seen.insert((at, link.to, link.part)) {
                    let next = Link {
                        at,
                        is_an_item: before.is_an_item || link.is_an_item,
                        is_shared: before.is_shared || link.is_shared,
                        ..link
                    };
                    found.push(next);
                    todo.push(next);
                }
            }
        }
        found
    }

    /// What a call can change through one of its arguments. A part can be vague, as for
    /// `user.name_mut()`. Then the whole user gets what is written there.
    ///
    /// `writes` says that the call writes into something like a `DashMap`.
    pub(super) fn changes(
        &mut self,
        argument: usize,
        value: Value,
        is_borrowed: bool,
        writes: bool,
    ) -> Vec<Change> {
        let behind = self.behind(value, is_borrowed).into_iter();
        let behind = behind.filter(|link| writes || !link.is_shared);
        let changes = behind.map(|link| Change {
            argument,
            at: link.at,
            var: link.to,
            part: link.part,
            is_everything: !link.part.is_vague() && !link.is_an_item,
        });
        changes.collect()
    }

    /// Whether a value is a reference that can be used to change something.
    pub(super) fn is_reference(&mut self, value: Value) -> bool {
        match value {
            Value::In(var, ..) => {
                let is_input = self.notes[var.0 as usize].belongs_to_caller;
                let note = self.note(var);
                is_input || note.is_shared || !note.targets.is_empty() || note.owner.is_some()
            }
            Value::Fixed(_) => false,
        }
    }

    /// Whether a value is something like a map that others have too, and not only a struct with
    /// one in it.
    pub(super) fn is_shared_itself(&self, value: NodeId) -> bool {
        let shared_types = self.about.shared_types;
        shared_types.is_one(self.project, self.place(value)) == Some(true)
    }

    /// Whether a value has something like a `Mutex` in it.
    pub(super) fn can_change_inside(&self, value: NodeId) -> bool {
        let place = Place {
            file: self.file_id,
            node: value,
        };
        self.about.shared_types.has(self.project, place)
    }

    /// Whether a call writes into something like a `RefCell` or a `DashMap`, as in
    /// `self.names.insert(name)`. That needs no `mut`.
    pub(super) fn writes_into_a_shared_one(&self, call: NodeId) -> bool {
        let Kind::MethodCall { receiver, .. } = *self.tree.kind(call) else {
            return false;
        };
        let is_one = |ty: &Type| {
            self.project.type_is(
                ty.name.rsplit("::").next().unwrap_or(&ty.name),
                TypeFact::Shares,
            )
        };
        self.name_of(call)
            .is_some_and(|name| self.project.effect_of(name).is(CallFact::FillsShared))
            && self
                .project
                .type_of(self.place(receiver))
                .is_some_and(|ty| ty.with_target().any(is_one))
    }

    /// For `let list = Mutex::new(a)`, notes that `list` can change without
    /// `mut`. For `let (tx, rx) = channel()`, what goes into one comes out of the
    /// other.
    fn share(&mut self, step: NodeId, pattern: NodeId, code: NodeId) {
        let mut code = code;
        // The `Mutex` can be in an `Arc`, or in a type of your own.
        let name = loop {
            if self.can_change_inside(code) {
                break Some("");
            }
            let Kind::Call { callee, args } = self.tree.kind(code) else {
                break None;
            };
            let Kind::Path { segments, .. } = self.tree.kind(*callee) else {
                break None;
            };
            let mut names = segments.iter().rev().map(|&name| self.text(name));
            if let Some(name) =
                names.find(|name| library::is_shared(self.project.libraries(), name))
            {
                break Some(name);
            }
            match args.first() {
                Some(&first) => code = first,
                None => break None,
            }
        };
        let is_typed = || match self.tree.kind(step) {
            Kind::Let { ty: Some(ty), .. } => {
                let mut words = self.tree.tokens(self.tree.node(*ty).span).iter();
                words.any(|&word| library::is_shared(self.project.libraries(), self.text(word)))
            }
            _ => false,
        };
        match self.tree.kind(pattern) {
            Kind::Pattern { parts, .. } if name.is_some() => {
                let parts = parts.clone();
                let ends = parts.iter().filter_map(|&part| self.variable(part));
                let mut ends: Vec<Var> = ends.collect();
                // A channel has two.
                self.is_cut |= ends.len() > MAX_TARGETS;
                ends.truncate(MAX_TARGETS);
                for &end in &ends {
                    self.point_to(end, ends.iter().copied().map(Link::whole).collect());
                    self.note(end).is_shared = true;
                }
            }
            _ if name.is_some() || is_typed() || self.can_change_inside(pattern) => {
                if let Some(var) = self.variable(pattern) {
                    self.note(var).is_shared = true;
                }
            }
            _ => {}
        }
    }

    /// Notes that a variable only is an item of a list, as the one in a `for`.
    pub(super) fn is_one_of_several(&mut self, var: Var) {
        let note = self.note(var);
        for link in note.targets.iter_mut().chain(&mut note.owner) {
            link.is_an_item = true;
        }
    }

    /// The same as [`Builder::share`] for each part of `let (a, b) = (c, d)`.
    pub(super) fn share_all(&mut self, step: NodeId, pattern: NodeId, code: NodeId) {
        let mut todo = vec![(pattern, code)];
        while let Some((pattern, code)) = todo.pop() {
            match (self.tree.kind(pattern), self.tree.kind(code)) {
                (Kind::Pattern { path: None, parts }, Kind::List { items })
                    if parts.len() == items.len()
                        && !parts
                            .iter()
                            .any(|&part| self.text(self.tree.node(part).span) == "..") =>
                {
                    let pairs = parts.iter().copied().zip(items.iter().copied());
                    todo.extend(pairs.rev());
                }
                _ => self.share(step, pattern, code),
            }
        }
    }

    /// Whether the caller can see what a function does to this input. That is so
    /// for `&mut A`, `Option<&mut A>` and `&Mutex<A>`, and maybe for `impl Write`.
    pub(super) fn belongs_to_caller(&self, param: NodeId) -> bool {
        let Kind::Param { ty, mutable, .. } = *self.tree.kind(param) else {
            return false;
        };
        let Some(ty) = ty else {
            return mutable;
        };
        let function = self.tree.around(param).next();
        let generics = function.map_or(&[][..], |id| self.tree.generics(id));
        let is_generic = |word: &str| generics.iter().any(|&name| self.text(name) == word);
        let mut words = self.tree.tokens(self.tree.node(ty).span).iter();
        mutable
            || words.any(|&word| {
                let word = self.text(word);
                matches!(word, "mut" | "impl")
                    || library::is_shared(self.project.libraries(), word)
                    || is_generic(word)
            })
    }
}
