//! What is in the `Err` of a `Result`, for a rule with
//! [`Taint::through_errors`](crate::Taint::through_errors).
//!
//! For us, a `Result` is like the value in its `Ok`. The error has a place of its own next to
//! that, which is [`Path::ERROR`].

use std::borrow::Cow;
use std::collections::HashSet;

use zeroday_ast::steps;
use zeroday_ast::{NodeId, OfResult, Place, Through, Type, only_says_that_it_stopped};

use super::calls::OpenCall;
use super::reading::Reading;
use super::{Builder, Exit, FIXED, LastError};
use crate::fields::Path;
use crate::graph::{About, Action, Value};
use crate::library;

impl Builder<'_> {
    pub(super) fn follows_errors(&self) -> bool {
        self.about.errors.is_some()
    }

    /// The type of the `Result` that some code gives. With a `depth` of 1, that is the one in
    /// `Ok(Err(error))`.
    pub(super) fn result_type(&self, code: NodeId, depth: usize) -> Option<Type> {
        let ty = self.project.type_of(self.place(code));
        let mut ty = ty.filter(is_result);
        for _ in 0..depth {
            let inner = ty.and_then(|ty| ty.args.into_iter().next());
            ty = inner.filter(is_result);
        }
        ty
    }

    fn is_option(&self, code: NodeId) -> bool {
        let ty = self.project.type_of(self.place(code));
        ty.is_some_and(|ty| {
            let mut all = ty.with_target();
            all.any(|ty| ty.name.rsplit("::").next() == Some("Option"))
        })
    }

    /// What is in the `Ok`. For `depth`, see [`Builder::result_type`].
    pub(super) fn data_in(&self, code: NodeId, depth: usize, value: Value) -> Value {
        // In `Some(load())?`, the error is still in what comes out.
        if !self.follows_errors() || depth == 0 && self.is_option(code) {
            return value;
        }
        // In `timeout(time, load()).await??`, only the second `?` is about the error of `load`.
        let has_another = match self.result_type(code, depth) {
            Some(ty) if ty.args.first().is_none_or(Type::is_known) => {
                ty.args.first().is_some_and(has_an_error)
            }
            _ => self.is_opened_twice(code),
        };
        match has_another {
            true => value,
            false => value.part(Path::FINE),
        }
    }

    /// Whether there is a `?` after what opens some code, as in `all.next().unwrap()?`. In
    /// `one.map_err(..)?`, nothing else opens it.
    fn is_opened_twice(&self, code: NodeId) -> bool {
        /// Real code needs a few.
        const MAX_STEPS: usize = 20;

        let (mut inner, mut is_open) = (code, false);
        for node in self.tree.around(code).take(MAX_STEPS) {
            let receiver = self.tree.call(node).and_then(|call| call.receiver);
            match self.tree.behind(node) {
                Some((_, Through::Await)) => {}
                Some((_, Through::OrLeave)) if is_open => return true,
                Some((_, Through::OrLeave)) => is_open = true,
                None if receiver == Some(inner) => {
                    let name = self.name_of(node).unwrap_or_default();
                    match self.project.effect_of(name).of_result {
                        // The `?` after an `ok()` is about the `None` that comes out of that.
                        _ if name == "ok" => return false,
                        Some(OfResult::Data | OfResult::InsteadOfError) => is_open = true,
                        Some(OfResult::Error | OfResult::Both) | None => return false,
                        Some(_) => {}
                    }
                }
                _ => return false,
            }
            inner = node;
        }
        false
    }

    /// What is in the `Err`. For a function that we cannot read, that can be all that went in.
    pub(super) fn error_in(
        &mut self,
        node: NodeId,
        code: NodeId,
        depth: usize,
        value: Value,
    ) -> Value {
        let Value::In(var, ..) = value else {
            return FIXED;
        };
        let ty = self.result_type(code, depth);
        if self.only_stops(ty.as_ref()) || depth == 0 && self.is_option(code) {
            return FIXED;
        }
        let error = value.part(Path::ERROR);
        // Those of the standard library say what went wrong, and not with which text.
        let is_plain = ty.is_some_and(|ty| {
            let error = ty.args.get(1).unwrap_or(&ty);
            error.name.starts_with("std::")
        });
        if is_plain || self.has_harmless_error(code, depth) {
            return error;
        }
        if let Some(last) = &self.last_error
            && (last.block, last.by, last.result) == (self.current, node, value)
        {
            return last.error;
        }
        let all = self.made_of(node, vec![error, value.part(Path::FINE)]);
        if let Value::In(new, ..) = all {
            // It is still about the same call, if that was a check.
            self.vars[new.0 as usize].call = self.vars[var.0 as usize].call;
        }
        self.last_error = Some(LastError {
            block: self.current,
            by: node,
            result: value,
            error: all,
        });
        all
    }

    fn only_stops(&self, result: Option<&Type>) -> bool {
        let error = result.and_then(|ty| ty.args.get(1));
        error.is_some_and(|error| only_says_that_it_stopped(&error.name))
    }

    /// What `code?` gives back if there is an error. `None` if nobody asks for that.
    pub(super) fn error_to_return(&self, reading: &Reading, result: steps::Var) -> Option<Value> {
        let code = reading.source(result)?;
        if !self.follows_errors() {
            return None;
        }
        // Only what somebody put into an error counts. A library could do that with all that it
        // gets, but few do, and there is a `?` after most calls.
        let ty = self.result_type(code, 0);
        let is_plain = self.only_stops(ty.as_ref()) || self.is_option(code);
        (!is_plain).then(|| reading.value(result).part(Path::ERROR))
    }

    /// Adds an error to what the function gives.
    pub(super) fn fail_with(&mut self, node: NodeId, error: Value) {
        let is_wanted = |errors: &HashSet<Place>| errors.contains(&self.place(node));
        let error = match self.about.errors.is_some_and(is_wanted) {
            true => self.ask_about(node, vec![error], About::Error),
            false => error,
        };
        if let Some(&Exit { result, .. }) = self.exits.last() {
            self.step(node, Action::Add(result, Path::ERROR, error));
        }
    }

    /// Whether this is the `Err` in `Err(error)`.
    pub(super) fn is_err(&self, callee: NodeId) -> bool {
        let names = self.file.names.globals(callee);
        let is_it = |name: &String| name == "Err" || name.ends_with("Result::Err");
        self.follows_errors()
            && !names.is_empty()
            && names
                .iter()
                .all(|name| is_it(name) && !self.project.is_own(name))
    }

    /// What `Err` gives if another function calls it, as in `text.map_or(Ok(1), Err)`.
    pub(super) fn new_error(&mut self, node: NodeId, error: Value) -> Value {
        let made = self.new_value();
        self.set(node, made, Vec::new());
        self.with_error(node, Value::In(made, node, Path::WHOLE), error)
    }

    /// Adds the error to a value that is already there.
    pub(super) fn with_error(&mut self, node: NodeId, value: Value, error: Value) -> Value {
        if let (Value::In(var, ..), Value::In(..)) = (value, error) {
            self.point(var, Path::ERROR, error);
            self.step(node, Action::Add(var, Path::ERROR, error));
        }
        value
    }

    /// What a method does with a `Result`, if it surely is one of a library.
    pub(super) fn of_result(
        &self,
        node: NodeId,
        receiver: NodeId,
        args: &[NodeId],
    ) -> Option<OfResult> {
        if !self.follows_errors() {
            return None;
        }
        let name = self.name_of(node)?;
        let is_result = || self.result_type(receiver, 0).is_some();
        let way = match name {
            // A list has these too, and then the function gets each `Result`.
            "map" | "filter_map" | "flat_map" if !is_result() => {
                let opens = args.first().is_some_and(|&arg| self.opens_a_result(arg));
                opens.then_some(OfResult::Data)
            }
            "flatten" if !is_result() => Some(OfResult::Data),
            _ => self.project.effect_of(name).of_result,
        }?;
        let calls = self.project.calls();
        let is_own = !calls
            .named_targets(self.project, self.place(node))
            .is_empty();
        let has_error = way == OfResult::AddsError || !self.is_option(receiver);
        (!is_own && has_error).then_some(way)
    }

    /// Whether this is the function in `all.filter_map(Result::ok)`.
    fn opens_a_result(&self, function: NodeId) -> bool {
        let mut names = self.file.names.globals(function).iter();
        names.any(|name| {
            let mut parts = name.rsplit("::");
            matches!(parts.next(), Some("expect" | "ok" | "unwrap"))
                && parts.next() == Some("Result")
        })
    }

    /// The part of a `Result` that a method works with.
    pub(super) fn before_method(
        &mut self,
        node: NodeId,
        receiver: NodeId,
        way: Option<OfResult>,
        value: Value,
    ) -> Value {
        match way {
            None | Some(OfResult::Both | OfResult::AddsError) => value,
            Some(OfResult::Data | OfResult::WithData) => self.data_in(receiver, 0, value),
            Some(
                OfResult::Error
                | OfResult::InsteadOfError
                | OfResult::OtherError
                | OfResult::SeesError,
            ) => self.error_in(node, receiver, 0, value),
        }
    }

    /// Adds the part that a method leaves as it is. `before` is what the method is called on, and
    /// `made` is what came out.
    pub(super) fn after_method(
        &mut self,
        node: NodeId,
        receiver: NodeId,
        way: OfResult,
        before: Value,
        made: Value,
    ) -> Value {
        let Value::In(to, ..) = made else {
            return made;
        };
        let data = self.data_in(receiver, 0, before);
        let step = self.vars[to.0 as usize].call;
        match way {
            OfResult::Data | OfResult::Error | OfResult::Both => made,
            OfResult::SeesError => before.read_at(node),
            // The error of the outer one is not the one that we see here.
            OfResult::WithData if data == before => made,
            OfResult::WithData => self.with_error(node, made, before.part(Path::ERROR)),
            OfResult::InsteadOfError => {
                self.add(node, to, data);
                made
            }
            OfResult::OtherError => {
                let all = self.new_value();
                self.set(node, all, vec![data]);
                // Somebody can still ask what a check says after `is_fine(x).map_err(..)`.
                self.vars[all.0 as usize].call = step;
                self.with_error(node, Value::In(all, node, Path::WHOLE), made)
            }
            OfResult::AddsError => {
                let action = step.map(|step| &self.steps[step.0 as usize].action);
                let error = match action {
                    Some(Action::Call(call)) => call.args.get(1).copied(),
                    _ => None,
                };
                self.with_error(node, made, error.unwrap_or(FIXED))
            }
        }
    }

    /// What a method can give to the closure in one argument. `map_or_else` has one for the error
    /// and one for the data.
    pub(super) fn given_to<'g>(
        &mut self,
        open: &OpenCall,
        number: usize,
        given: &'g [Value],
    ) -> Cow<'g, [Value]> {
        let (Some(&receiver), Some(&first)) = (open.receiver(), given.first()) else {
            return Cow::Borrowed(given);
        };
        // The `a` in `map_or(a, |x| ..)` is for when there is no `x`. For a function of your own,
        // its body says what the closure gets.
        if number == 2 && self.name_of(open.node) == Some("map_or") {
            return Cow::Owned(vec![first]);
        }
        if self.of_result(open.node, receiver, &open.args[1..]) != Some(OfResult::Both) {
            return Cow::Borrowed(given);
        }
        let mut given = given.to_vec();
        given[0] = match number {
            1 => self.error_in(open.node, receiver, 0, first),
            _ => self.data_in(receiver, 0, first),
        };
        Cow::Owned(given)
    }
}

/// Whether this is a `Result`, or an `Option` with one in it.
fn has_an_error(ty: &Type) -> bool {
    let mut inside = std::iter::successors(Some(ty), |ty| {
        ty.args.first().filter(|_| library::is_an_option(&ty.name))
    });
    inside.any(|ty| is_result(ty) && !library::is_an_option(&ty.name))
}

fn is_result(ty: &Type) -> bool {
    library::is_a_result(&ty.name)
}
