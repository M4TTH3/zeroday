//! The way of a value from one place to another.

use std::sync::Arc;

use zeroday_ast::{Kind, NodeId, Place, Project};

/// One place on a route.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    /// The code.
    pub place: Place,
    /// A call there to a function that we could not read. We guess that data
    /// comes out of it unchanged.
    pub guess: Option<NodeId>,
    /// Whether some stops before this one were left out.
    pub is_after_gap: bool,
    /// Whether data can also get here through other functions, which are not on
    /// the route.
    pub has_others: bool,
}

impl Stop {
    /// A stop without anything to say about it.
    pub fn at(place: Place) -> Self {
        Stop {
            place,
            guess: None,
            is_after_gap: false,
            has_others: false,
        }
    }

    /// Adds what there is to say about another stop on the same line.
    fn add(&mut self, other: Stop) {
        self.guess = self.guess.or(other.guess);
        self.is_after_gap |= other.is_after_gap;
        self.has_others |= other.has_others;
    }
}

/// A way from a source to a sink.
#[derive(Clone, Debug, Default)]
pub struct Route {
    /// The places it goes through, in order.
    pub stops: Vec<Stop>,
    /// If the sink is in a function that was called, the call that leads there.
    /// For `save(&form.name)` that is `save(..)`.
    pub entry: Option<Place>,
    /// How many longer ways lead from the same source to the same sink. Only the last
    /// one that is shown has this number.
    pub more_ways: usize,
    /// Whether there are thousands of ways, and this is not one of the shortest.
    pub is_extra: bool,
}

/// A route while we are still looking. What happens in a function is kept once,
/// for everybody who calls it.
#[derive(Clone, Debug)]
pub struct Trail(Arc<Steps>);

#[derive(Debug)]
struct Steps {
    /// Each stop, with what happens in the function that is called there. If the
    /// first one has something inside, that is where the data comes from.
    all: Vec<(Stop, Option<Trail>)>,
    /// Where it starts and ends, with everything that is inside.
    ends: Option<(Place, Place)>,
    /// How many stops it has, with everything that is inside.
    count: usize,
}

impl Drop for Steps {
    /// Does not call itself, because a route can go through thousands of
    /// functions.
    fn drop(&mut self) {
        let mut todo = std::mem::take(&mut self.all);
        while let Some((_, inside)) = todo.pop() {
            if let Some(mut inside) = inside.and_then(|inside| Arc::into_inner(inside.0)) {
                todo.append(&mut inside.all);
            }
        }
    }
}

/// How long a route can be. The middle of a longer one is left out.
const MAX_STOPS: usize = 50;

/// How many stops to look at, half of them from each end. Several can be on one
/// line.
const MAX_LOOKED_AT: usize = 4 * MAX_STOPS;

impl Trail {
    pub fn new(steps: Vec<(Stop, Option<Trail>)>) -> Self {
        let inside = steps.iter().filter_map(|(_, inside)| inside.as_ref());
        let inside = inside.map(|trail| trail.0.count);
        let first = steps.first().map(|(stop, inside)| {
            let inside = inside.as_ref().and_then(|trail| trail.0.ends);
            inside.map_or(stop.place, |(start, _)| start)
        });
        let last = steps.last().map(|(stop, inside)| {
            let inside = inside.as_ref().and_then(|trail| trail.0.ends);
            inside.map_or(stop.place, |(_, end)| end)
        });
        Trail(Arc::new(Steps {
            ends: first.zip(last),
            count: inside.fold(steps.len(), usize::saturating_add),
            all: steps,
        }))
    }

    /// The source and the sink.
    pub fn ends(&self) -> Option<(Place, Place)> {
        self.0.ends
    }

    /// How many stops it has.
    pub fn len(&self) -> usize {
        self.0.count
    }

    /// Tells it apart from others. Only the same while we look at one function.
    pub fn id(&self) -> usize {
        Arc::as_ptr(&self.0).addr()
    }

    /// The whole route, with only its ends if it is very long.
    pub fn route(&self, project: &Project) -> Route {
        let last = self.0.all.last();
        let call = last.filter(|(_, inside)| inside.is_some());
        Route {
            stops: self.stops(project),
            entry: call.map(|(stop, _)| stop.place),
            more_ways: 0,
            is_extra: false,
        }
    }

    fn stops(&self, project: &Project) -> Vec<Stop> {
        let mut route = Builder {
            project,
            stops: Vec::new(),
        };
        let mut all = self.one_end(false);
        if all.len() > MAX_LOOKED_AT {
            all.truncate(MAX_LOOKED_AT / 2);
            let mut end = self.one_end(true);
            end.truncate(MAX_LOOKED_AT / 2);
            end.reverse();
            end[0].is_after_gap = true;
            all.extend(end);
        }
        let last = all.pop();
        all.into_iter().for_each(|stop| route.add(stop));
        last.into_iter().for_each(|stop| route.end_at(stop));
        route.finish()
    }

    /// The first stops, or the last ones from the end back. One more than allowed
    /// is enough to notice.
    fn one_end(&self, is_backwards: bool) -> Vec<Stop> {
        enum Part<'a> {
            Stop(Stop),
            Trail(&'a Trail),
        }
        let mut found = Vec::new();
        let mut todo = vec![Part::Trail(self)];
        while let Some(part) = todo.pop()
            && found.len() <= MAX_LOOKED_AT
        {
            match part {
                Part::Stop(stop) => found.push(stop),
                Part::Trail(Trail(steps)) => {
                    let start = todo.len();
                    for (index, (stop, inside)) in steps.all.iter().enumerate() {
                        let inside = inside.as_ref().map(Part::Trail);
                        // For `let name = read();`, the data starts inside of `read`.
                        let (first, second) = match (index, inside) {
                            (0, Some(inside)) => (inside, Some(Part::Stop(*stop))),
                            (_, inside) => (Part::Stop(*stop), inside),
                        };
                        todo.push(first);
                        todo.extend(second);
                    }
                    if !is_backwards {
                        todo[start..].reverse();
                    }
                }
            }
        }
        found
    }
}

/// Puts a route together. Several steps on one line, such as `format!(..)` in
/// `let q = format!(..)`, become one stop with all of the code.
struct Builder<'a> {
    project: &'a Project,
    stops: Vec<Stop>,
}

impl Builder<'_> {
    fn add(&mut self, stop: Stop) {
        if let Some(index) = self.same_line(&stop) {
            self.stops[index].add(stop);
            if self.contains(stop.place, self.stops[index].place) {
                self.stops[index].place = stop.place;
            }
        } else {
            self.stops.push(stop);
        }
    }

    /// Adds the last stop, which always stays the last one.
    fn end_at(&mut self, mut stop: Stop) {
        if let Some(index) = self.same_line(&stop) {
            stop.add(self.stops.remove(index));
        }
        self.stops.push(stop);
    }

    fn finish(mut self) -> Vec<Stop> {
        if self.stops.len() > MAX_STOPS {
            let half = MAX_STOPS / 2;
            self.stops.drain(half..self.stops.len() - half);
            self.stops[half].is_after_gap = true;
        }
        self.stops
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
