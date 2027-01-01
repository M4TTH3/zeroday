//! The way of a value from one place to another.

use std::sync::Arc;

use zeroday_ast::{CallCode, NodeId, Place, Project};

/// One place on a route.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    /// The code.
    pub place: Place,
    /// A call there to a function that we could not read. We guess that data
    /// comes out of it unchanged.
    pub guess: Option<NodeId>,
    /// Whether this is a call of something with an unknown type, so that it can also go to
    /// another function with the same name than the one that comes next.
    pub is_unsure: bool,
    /// Whether some stops before this one were left out.
    pub is_after_gap: bool,
    /// Whether data can also get here through other functions, which are not on
    /// the route.
    pub has_others: bool,
    /// Whether another function puts the data into a field, and this one reads the field. See
    /// [`Taint::through_fields`](crate::Taint::through_fields).
    pub is_through_field: bool,
    /// Whether the data is only lent to a library there, as in `lib::load(&client)`. What comes
    /// out is then an answer, and hardly the client.
    pub is_answer: bool,
}

impl Stop {
    /// A stop without anything to say about it.
    pub fn at(place: Place) -> Self {
        Stop {
            place,
            guess: None,
            is_unsure: false,
            is_after_gap: false,
            has_others: false,
            is_through_field: false,
            is_answer: false,
        }
    }

    /// Adds what there is to say about another stop on the same line.
    fn add(&mut self, other: Stop) {
        self.guess = self.guess.or(other.guess);
        self.is_unsure |= other.is_unsure;
        self.is_after_gap |= other.is_after_gap;
        self.has_others |= other.has_others;
        self.is_through_field |= other.is_through_field;
        self.is_answer |= other.is_answer;
    }
}

/// A way from a source to a sink.
#[derive(Clone, Debug, Default)]
pub struct Route {
    /// Exactly where the data comes from, such as `read()` in `run(read())`.
    pub source: Option<Place>,
    /// The places it goes through, in order.
    pub stops: Vec<Stop>,
    /// If the sink is in a function that was called, the call that leads there.
    /// For `save(&form.name)` that is `save(..)`.
    pub entry: Option<Place>,
    /// Whether it has more stops than allowed, so that some were left out. Stops can also be
    /// missing for another reason, if it goes through the same lines very often.
    pub is_long: bool,
    /// How many longer ways lead from the same source to the same sink. Only the last
    /// one that is shown has this number.
    pub more_ways: usize,
    /// Whether there are thousands of ways, and this is not one of the shortest.
    pub is_extra: bool,
    /// How many of its steps are a guess, with those that are not shown.
    pub guesses: usize,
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
    /// How many of those are a guess.
    guesses: usize,
    by_field: ByField,
}

/// What a way has to do with data in fields.
#[derive(Clone, Copy, Debug, Default)]
pub struct ByField {
    /// Whether one of the steps is through a field.
    is_through: bool,
    /// Whether it does not lead to a field from here. That is so after an answer, and after a
    /// guess about what comes out of a field.
    pub is_vague: bool,
}

impl ByField {
    /// The same with one more step, and what happens in it.
    pub fn then(self, stop: &Stop, inside: Option<&Trail>) -> Self {
        // The data comes out of what is inside, and then to this place.
        let inside = inside.map(|Trail(inside)| (inside.by_field, inside.guesses > 0));
        let (inside, has_guess) = inside.unwrap_or_default();
        let is_through = self.is_through || inside.is_through;
        let is_guess = is_a_guess(stop) && is_through || has_guess && self.is_through;
        let is_vague = is_guess || stop.is_answer;
        ByField {
            is_through: is_through || stop.is_through_field,
            is_vague: self.is_vague || inside.is_vague || is_vague,
        }
    }
}

fn is_a_guess(stop: &Stop) -> bool {
    stop.guess.is_some() || stop.is_unsure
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

impl Trail {
    pub fn new(steps: Vec<(Stop, Option<Trail>)>) -> Self {
        let inside = steps.iter().filter_map(|(_, inside)| inside.as_ref());
        let guesses = steps.iter().filter(|(stop, _)| is_a_guess(stop)).count();
        let guesses = inside
            .clone()
            .fold(guesses, |sum, trail| sum.saturating_add(trail.0.guesses));
        let by_field = steps.iter();
        let by_field = by_field.fold(ByField::default(), |way, (stop, inside)| {
            way.then(stop, inside.as_ref())
        });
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
            guesses,
            by_field,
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

    /// Whether nobody has to call the functions on it one after the other.
    pub fn is_through_field(&self) -> bool {
        self.0.by_field.is_through
    }

    /// Whether we do not know enough to say that the data is in a field after this. See
    /// [`ByField`].
    pub fn is_vague(&self) -> bool {
        self.0.by_field.is_vague
    }

    /// The way to the field that the data comes out of. `None` if it is not out of one.
    pub fn before_field(&self) -> Option<&Trail> {
        let mut trail = self;
        loop {
            // The data starts inside of the first step, if there is something.
            let (stop, inside) = trail.0.all.first()?;
            trail = inside.as_ref()?;
            if stop.is_through_field {
                return Some(trail);
            }
        }
    }

    /// Tells it apart from others. Only the same while we look at one function.
    pub fn id(&self) -> usize {
        Arc::as_ptr(&self.0).addr()
    }

    /// The whole route, with only its ends if it has more than `max_steps`.
    pub fn route(&self, project: &Project, max_steps: usize) -> Route {
        let last = self.0.all.last();
        let call = last.filter(|(_, inside)| inside.is_some());
        let (stops, is_long) = self.stops(project, max_steps);
        Route {
            source: self.0.ends.map(|(source, _)| source),
            stops,
            entry: call.map(|(stop, _)| stop.place),
            is_long,
            more_ways: 0,
            is_extra: false,
            guesses: self.0.guesses,
        }
    }

    /// The stops, and whether some are missing because there are more than `max_steps`.
    fn stops(&self, project: &Project, max_steps: usize) -> (Vec<Stop>, bool) {
        // How many to look at, half of them from each end. Several can be on one line.
        let most = 4 * max_steps;
        let mut route = Builder {
            project,
            stops: Vec::new(),
        };
        let mut all = self.one_end(false, most);
        if all.len() > most {
            all.truncate(most / 2);
            let mut end = self.one_end(true, most);
            end.truncate(most / 2);
            end.reverse();
            end[0].is_after_gap = true;
            all.extend(end);
        }
        let last = all.pop();
        all.into_iter().for_each(|stop| route.add(stop));
        last.into_iter().for_each(|stop| route.end_at(stop));
        route.finish(max_steps)
    }

    /// The first stops, or the last ones from the end back. One more than `most` is
    /// enough to notice.
    fn one_end(&self, is_backwards: bool, most: usize) -> Vec<Stop> {
        enum Part<'a> {
            Stop(Stop),
            Trail(&'a Trail),
        }
        let mut found = Vec::new();
        let mut todo = vec![Part::Trail(self)];
        while let Some(part) = todo.pop()
            && found.len() <= most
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

    fn finish(mut self, max_steps: usize) -> (Vec<Stop>, bool) {
        let is_long = self.stops.len() > max_steps;
        if is_long {
            let half = max_steps / 2;
            self.stops.drain(half..self.stops.len() - half);
            self.stops[half].is_after_gap = true;
        }
        (self.stops, is_long)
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
        // In a long chain, each call is on its own line.
        let method = tree.call(place.node).filter(CallCode::is_method);
        let name = method.and_then(|_| tree.kind(place.node).name());
        tree.line(name.unwrap_or(tree.node(place.node).span).start)
    }
}
