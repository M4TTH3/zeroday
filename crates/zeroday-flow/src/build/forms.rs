//! Questions about a piece of code, such as whether it is a list.

use zeroday_ast::{
    CallCode, CallFact, Callable, Certainty, InMap, Kind, Literal, NodeId, PackageFact, Passes,
    Place, Span, TUPLE, Through, Type, TypeFact, macro_name, only_says_that_it_stopped,
};

use super::Builder;
use super::calls::OpenCall;
use crate::fields::{Path, makes_a_value};
use crate::foreign;
use crate::graph::Value;
use crate::lent::is_lent_to_write;
use crate::library;
use crate::shown;

impl<'a> Builder<'a> {
    /// Whether a value turns into something else by itself, as a type with a `Deref` or
    /// `Future` of your own does.
    pub(super) fn is_changing(&self, node: NodeId) -> bool {
        self.about.fields.has_changing_types() && {
            let ty = self.project.type_of(self.place(node));
            ty.is_some_and(|ty| {
                ty.with_target()
                    .any(|ty| self.about.fields.is_changing(&ty.name))
            })
        }
    }

    /// Forgets what the parts of a value are, if its type turns into something else by
    /// itself. `code` is the value before that.
    pub(super) fn unless_changing(&self, code: NodeId, value: Value) -> Value {
        match self.is_changing(code) {
            true => value.part(Path::VAGUE),
            false => value,
        }
    }

    /// Whether a value has one of the project's own types.
    fn is_own_type(&self, node: NodeId) -> bool {
        let ty = self.project.type_of(self.place(node));
        ty.is_some_and(|ty| self.project.is_own(&ty.name))
    }

    /// Whether the result of a call has the same fields as what goes in, as in
    /// `pair.clone()` or `Some(pair)`.
    pub(super) fn keeps_fields(&self, call: NodeId) -> bool {
        let Some(code) = self.tree.call(call) else {
            return false;
        };
        let (name, args) = (self.name_of(call).unwrap_or_default(), code.args);
        match code.what {
            Callable::Method => {
                let Some(receiver) = code.receiver else {
                    return false;
                };
                let effect = self.project.libraries().named_with(name, args.len() + 1);
                let runs = || effect.is(CallFact::Runs) && !self.is_own_type(receiver);
                let gives_an_item = || {
                    effect.is(CallFact::Item)
                        && match args[..] {
                            [index] => self.is_in_a_list(receiver, index),
                            _ => self.has_items(receiver),
                        }
                };
                // `pin_project` makes these for a type.
                let is_pinned = || {
                    matches!(name, "project" | "project_ref") && !self.project.calls().has_own(name)
                };
                (effect.is(CallFact::SameFields)
                    || self.gives_the_inside(receiver, name)
                    || effect.is(CallFact::WholeItem)
                    || runs()
                    || gives_an_item()
                    || is_pinned())
                    && !foreign::can_be_added(self.project, self.place(call))
                    && !(name == "collect" && self.can_be_collected(call))
                    && !self.is_changing(receiver)
            }
            Callable::Function => {
                let callee = self.tree.name_node(call);
                let names = self.file.names.globals(callee);
                let moves = |name: &String| library::moves_a_value(self.project.libraries(), name);
                self.is_wrapper(callee)
                    || self.runs(callee, args)
                    || !names.is_empty() && names.iter().all(moves)
            }
            Callable::Macro => {
                let name = self.library_macro(call);
                matches!(name, Some("dbg" | "pin" | "vec"))
            }
        }
    }

    /// The name of a macro, if it is one of a library. `None` for your own and for other code.
    pub(super) fn library_macro(&self, code: NodeId) -> Option<&'a str> {
        self.tree.call(code).filter(|call| call.is_macro())?;
        macro_name(self.project, self.file, self.tree.name_node(code))
    }

    /// Whether this is a macro of the project, which can do anything.
    pub(super) fn is_own_macro(&self, code: NodeId) -> bool {
        self.tree.call(code).is_some_and(|call| call.is_macro())
            && self.library_macro(code).is_none()
    }

    /// Where the value is that a method of a map gives, as in `map.get(&id)`. After an `entry(id)`,
    /// the `or_default()` gives the same one.
    pub(super) fn value_in_a_map(&self, call: NodeId) -> Option<Path> {
        let CallCode { receiver, args, .. } = self.tree.call(call)?;
        let (name, of) = (self.name_of(call)?, self.place(receiver?));
        if self.project.effect_of(name).is(CallFact::OnlyValue) {
            return Some(Path::WHOLE);
        }
        match library::in_map_at(self.project, of, name, args.len())?.0 {
            InMap::Entry | InMap::Values => Some(self.about.fields.in_tuple(1, 2)),
            _ => None,
        }
    }

    /// Whether a method or a field gives the `App` in a type of a library, as `state.inner()` and
    /// `state.0` do for a `State<App>`. In `Arc<App>`, it is one of the `App`.
    pub(super) fn gives_the_inside(&self, of: NodeId, way: &str) -> bool {
        // It takes time to find a type.
        self.project.libraries().opened_by(way).is_some() && {
            let ty = self.project.type_of(self.place(of));
            let is_it = |ty: &Type| {
                library::gives_the_inside(self.project.libraries(), &ty.name, way)
                    && !self.project.is_own(&ty.name)
            };
            ty.is_some_and(|ty| ty.with_target().any(is_it))
        }
    }

    /// Whether a value is a list, where all items have the same fields.
    fn has_items(&self, node: NodeId) -> bool {
        let ty = self.project.type_of(self.place(node));
        ty.is_some_and(|ty| {
            let mut names = ty.with_target().map(|ty| ty.name.rsplit("::").next());
            names.any(|last| last.is_some_and(|name| self.project.type_is(name, TypeFact::List)))
        })
    }

    /// Whether the error of a `Result` surely has none of the data that we follow. That is so
    /// for one of your own types, and for what your own function gives. An error is a message
    /// to us, so nothing in there counts as data. If a rule asks for the result itself, the
    /// error is a part of that.
    ///
    /// `depth` is how many `Ok(..)` are around the error, so 1 for `Ok(Err(error))`.
    pub(super) fn has_harmless_error(&self, result: NodeId, depth: usize) -> bool {
        /// Real code needs a few.
        const MAX_STEPS: usize = 20;

        let ty = self.result_type(result, depth);
        let error = ty.as_ref().and_then(|ty| ty.args.get(1));
        let is_own_error = error.is_some_and(|error| {
            self.project.is_own(&error.name) || only_says_that_it_stopped(&error.name)
        });
        let mut node = result;
        for _ in 0..MAX_STEPS {
            let place = self.place(node);
            if self.about.picked.contains_key(&place) || (self.about.may_be_source)(place) {
                return false;
            }
            if let Some(call) = self.tree.call(node).filter(|call| !call.is_macro()) {
                let name = self.name_of(node);
                node = match (call.receiver, name) {
                    (Some(receiver), Some("as_mut" | "as_ref" | "inspect" | "inspect_err")) => {
                        receiver
                    }
                    _ => {
                        let calls = self.project.calls();
                        let targets = calls.named_targets(self.project, place);
                        return is_own_error || !targets.is_empty();
                    }
                };
                continue;
            }
            let value = match self.tree.behind(node) {
                Some((value, Through::Ref { .. } | Through::Await)) => Some(value),
                _ => self.only_value_of(node),
            };
            node = match value {
                Some(value) => value,
                None => return is_own_error,
            };
        }
        false
    }

    /// The value of a variable that never gets another one.
    fn only_value_of(&self, name: NodeId) -> Option<NodeId> {
        let creation = self.file.only_creation(name)?;
        creation.value().filter(|_| !creation.can_change)
    }

    /// Whether `items[index]` is about a list, and not about a map. A map is asked with a
    /// `&key`, and only gives the second part of a pair.
    pub(super) fn is_in_a_list(&self, items: NodeId, index: NodeId) -> bool {
        let is_number = |id: &NodeId| match self.tree.kind(*id) {
            Kind::Literal(Literal::Number) => true,
            // `items[1..count]`
            Kind::Other { name, .. } => *name == "range",
            _ => false,
        };
        let is_map = || {
            let ty = self.project.type_of(self.place(items));
            ty.is_some_and(|ty| ty.with_target().any(|ty| ty.name.ends_with("Map")))
        };
        match is_number(&index) {
            true => !is_map(),
            false => self.has_items(items),
        }
    }

    /// Whether `collect` can make a type of yours, which has the items somewhere in it.
    fn can_be_collected(&self, call: NodeId) -> bool {
        let is_one = |ty: &str| {
            let defined = self.project.defined(&format!("{ty}::from_iter"));
            !defined.is_empty()
        };
        let all = self.project.calls().with_last_name("from_iter");
        !all.is_empty() && {
            let ty = self.project.type_of(self.place(call));
            ty.is_none_or(|ty| ty.with_parts().any(|ty| is_one(&ty.name)))
        }
    }

    /// Whether a function only puts something into a `Box` or `Some`.
    pub(super) fn is_wrapper(&self, callee: NodeId) -> bool {
        let mut names = self.file.names.globals(callee).iter();
        names.any(|name| self.project.call_is(name, CallFact::Wraps))
    }

    /// Whether a library function only runs what it gets, as in `spawn_blocking(f)`. The
    /// name is not enough, because one that we do not know can do more.
    fn runs(&self, callee: NodeId, args: &[NodeId]) -> bool {
        let is_code = |&arg: &NodeId| {
            let kind = self.tree.kind(arg);
            matches!(kind, Kind::Closure { .. } | Kind::Async { .. })
        };
        let has_code = args.iter().any(is_code);
        let names = self.file.names.globals(callee);
        let runs = |name: &String| {
            let last = name.rsplit("::").next().unwrap_or(name);
            self.project.effect_of(last).is(CallFact::Runs)
                && !self.project.is_own(name)
                && (has_code
                    || self
                        .project
                        .libraries()
                        .package_is(name, PackageFact::Runtime))
        };
        names.iter().any(runs)
    }

    /// Whether a type of the project has a method itself, and not only through a `Deref`.
    pub(super) fn has_method(&self, receiver: NodeId, method: &str) -> bool {
        self.about.fields.has_changing_types() && self.defines(receiver, method)
    }

    pub(super) fn defines(&self, receiver: NodeId, method: &str) -> bool {
        let ty = self.project.type_of(self.place(receiver));
        ty.is_some_and(|ty| {
            ty.with_target().any(|ty| {
                let defined = self.project.defined(&format!("{}::{method}", ty.name));
                !defined.is_empty()
            })
        })
    }

    /// The `store` of a `struct Guard { store: Store, name: String }` for `guard.save()`, if
    /// that is the `save` of the `Store`, and the `impl Deref for Guard` gives it.
    pub(super) fn field_with_method(&self, call: NodeId, receiver: NodeId) -> Option<Path> {
        if !self.is_changing(receiver) {
            return None;
        }
        let ty = self.project.type_of(self.place(receiver))?;
        let ty = ty.with_target().find(|ty| self.project.is_own(&ty.name))?;
        let field = self.project.field_of_deref(&ty.name)?;
        let calls = self.project.calls();
        let targets = calls.targets_of_call(self.project, self.place(call));
        // A method for any type can also be the one of the guard.
        let is_of_another = |&function: &Place| {
            let file = self.project.file(function.file);
            let Some(owner) = file.tree.node(function.node).parent else {
                return false;
            };
            let Kind::Impl { target, .. } = file.tree.kind(owner) else {
                return false;
            };
            let names = file.names.globals(file.tree.name_node(*target));
            !names.is_empty()
                && names
                    .iter()
                    .all(|name| *name != ty.name && !self.project.defined(name).is_empty())
        };
        let is_known = targets.certainty != Certainty::SameName;
        let is_it = is_known && targets.functions.iter().all(is_of_another);
        is_it.then(|| self.about.fields.part_of(std::iter::once(&ty.name), field))
    }

    /// The value of the last part, if some code is a tuple.
    pub(super) fn last_of_tuple(&self, code: NodeId, value: Value) -> Value {
        let ty = self.project.type_of(self.place(code));
        let count = ty.map_or(0, |ty| if ty.name == TUPLE { ty.args.len() } else { 0 });
        let last = count.checked_sub(1);
        last.map_or(value, |last| {
            value.part(self.about.fields.in_tuple(last, count))
        })
    }

    /// The `n` in `reader.take(n)`, for what that gives. The rest of it is what the reader has.
    pub(super) fn limit_of(&self, part: NodeId) -> Option<NodeId> {
        let made = zeroday_ast::value_of(self.file, part).unwrap_or(part);
        let call = self.tree.call(made).filter(|call| call.is_method())?;
        let &[limit] = call.args else { return None };
        let ty = self.project.outer_type_of(self.place(made))?;
        let is_part = matches!(&*ty.name, "std::io::Take" | "tokio::io::Take");
        (is_part && self.name_of(made) == Some("take")).then_some(limit)
    }

    /// What a value has in it as a text, if that only shows some of its fields.
    pub(super) fn as_text(&mut self, code: NodeId, value: Value, interface: &str) -> Option<Value> {
        let place = self.place(code);
        let paths = shown::paths_in_text(self.project, self.about.fields, place, interface)?;
        let parts = paths.into_iter().map(|path| value.part(path)).collect();
        Some(self.made_of(code, parts))
    }

    /// The names of the struct or the case in `Row(id, name)`, which makes one of them.
    pub(super) fn names_of_new(&self, node: NodeId) -> Option<Vec<String>> {
        self.tree.call(node).filter(|call| call.is_function())?;
        let names = self.file.names.globals(self.tree.name_node(node)).to_vec();
        makes_a_value(self.project, &names).then_some(names)
    }

    /// Whether a call names a function of the project.
    pub(super) fn runs_our_code(&self, call: NodeId) -> bool {
        let calls = self.project.calls();
        !calls
            .named_targets(self.project, self.place(call))
            .is_empty()
    }

    /// Whether this calls a method of the project with `&mut self`.
    pub(super) fn changes_itself(&self, call: NodeId) -> bool {
        let calls = self.project.calls();
        let targets = calls.named_targets(self.project, self.place(call));
        targets.iter().any(|target| {
            let tree = &self.project.file(target.file).tree;
            let Kind::Function { params, .. } = tree.kind(target.node) else {
                return false;
            };
            let first = params
                .first()
                .map(|&first| tree.text(tree.node(first).span));
            tree.is_method(target.node)
                && first.is_some_and(|first| first.contains('&') && first.contains("mut "))
        })
    }

    /// Whether this is a method of a connection or a client from a library that sends what it gets,
    /// as in `conn.execute(sql, params![name])`. Then the name is in the database, and not in the
    /// `conn`.
    pub(super) fn only_sends(&self, open: &OpenCall) -> bool {
        let name = self.name_of(open.node);
        name.is_some_and(library::only_sends) && {
            let ty = self.project.type_of(self.place(open.args[0]));
            ty.is_some_and(|ty| {
                let is_own = ty.with_target().any(|ty| self.project.is_own(&ty.name));
                library::does_a_job(self.project.libraries(), &ty) && !is_own
            })
        }
    }

    /// Whether this is a method of a library that gives a part of its value, or only says
    /// something about it. In `key.get_mut(&mut list)`, the part is one of the `list`.
    pub(super) fn only_gives_the_first(&self, call: NodeId) -> bool {
        let effect = self
            .name_of(call)
            .and_then(|name| library::passes(self.project.libraries(), name));
        let Some(code) = self.tree.call(call).filter(|call| call.is_method()) else {
            return false;
        };
        matches!(effect, Some(Passes::First | Passes::Nothing))
            && !code
                .args
                .iter()
                .any(|&arg| is_lent_to_write(self.project, self.file, arg))
            && !self.runs_our_code(call)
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
