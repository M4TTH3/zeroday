//! The way of a value from one place to another.

use std::sync::Arc;

use zeroday_ast::{Kind, Place, Project};

/// One place on a route.
#[derive(Clone, Debug, PartialEq)]
pub struct Stop {
    /// The code.
    pub place: Place,
    /// The name of a function there that we could not read. We guess that data
    /// comes out of it unchanged.
    pub guess: Option<String>,
}

/// A route that is kept for later. It never changes.
pub type Way = Arc<[Stop]>;

/// How long a route can be. The middle of a longer one is left out.
const MAX_STOPS: usize = 50;

/// Puts a route together. Several steps on one line, such as `format!(..)` in
/// `let q = format!(..)`, become one stop with all of the code.
pub struct Builder<'a> {
    project: &'a Project,
    stops: Vec<Stop>,
}

impl<'a> Builder<'a> {
    pub fn new(project: &'a Project) -> Self {
        Builder {
            project,
            stops: Vec::new(),
        }
    }

    pub fn add(&mut self, stop: Stop) {
        if let Some(index) = self.same_line(&stop) {
            let old = &mut self.stops[index];
            old.guess = old.guess.take().or(stop.guess);
            if self.contains(stop.place, self.stops[index].place) {
                self.stops[index].place = stop.place;
            }
        } else {
            self.stops.push(stop);
        }
    }

    /// Adds the last stop, which always stays the last one.
    pub fn end_at(&mut self, mut stop: Stop) {
        if let Some(index) = self.same_line(&stop) {
            stop.guess = self.stops.remove(index).guess.or(stop.guess);
        }
        self.stops.push(stop);
    }

    pub fn finish(mut self) -> Way {
        if self.stops.len() > MAX_STOPS {
            let half = MAX_STOPS / 2;
            self.stops.drain(half..self.stops.len() - half);
        }
        self.stops.into()
    }

    /// A stop on the same line that this one is a part of, or the other way
    /// around.
    fn same_line(&self, stop: &Stop) -> Option<usize> {
        /// A line with more steps than this shows some of them twice.
        const LOOK_BACK: usize = 10;

        let line = self.line(stop.place);
        let recent = self.stops.iter().enumerate().rev().take(LOOK_BACK);
        let mut same = recent.filter(|(_, other)| {
            other.place.file == stop.place.file
                && self.line(other.place) == line
                && (self.contains(other.place, stop.place)
                    || self.contains(stop.place, other.place))
        });
        same.next().map(|(index, _)| index)
    }

    fn contains(&self, outer: Place, inner: Place) -> bool {
        let span = |place: Place| self.project.file(place.file).tree.node(place.node).span;
        span(outer).contains(span(inner))
    }

    fn line(&self, place: Place) -> usize {
        let tree = &self.project.file(place.file).tree;
        let start = match tree.kind(place.node) {
            // In a long chain, each call is on its own line.
            Kind::MethodCall { method, .. } => *method,
            _ => tree.node(place.node).span,
        };
        tree.line(start.start)
    }
}
