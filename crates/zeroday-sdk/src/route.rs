use zeroday_ast::{Place, Use};
use zeroday_flow::Stop;

use crate::findings::{place_name, shorten};
use crate::{Code, Sources};

/// The way to a problem. Either the calls or uses that lead there, or the places
/// that untrusted data goes through.
///
/// For calls, a function that is passed on counts too, as in `list.map(f)`.
///
/// [`ProjectCx`](crate::ProjectCx) finds most of them. Use [`Route::new`] for one that your
/// rule found by itself.
#[derive(Clone, Debug)]
pub struct Route<'a> {
    steps: Vec<Code<'a>>,
    source: Code<'a>,
    /// The call that leads to the last step, if that is in another function.
    entry: Option<Code<'a>>,
    /// What there is to say about some of the steps, by number.
    notes: Vec<(usize, String)>,
    /// Whether it is about data, and not about calls or uses.
    is_data: bool,
    is_cut: bool,
    is_long: bool,
    has_others: bool,
    is_extra: bool,
    guesses: usize,
    /// The names of everything in a circle, since the first step says little about
    /// the rest.
    circle: Vec<String>,
}

impl<'a> Route<'a> {
    /// The calls that lead to a problem, with the code that has it at the end. For example,
    /// they can come from [`ProjectCx::callers`](crate::ProjectCx::callers).
    ///
    /// The first call is part of the issue ID, so that each way in has its own issue.
    ///
    /// # Panics
    ///
    /// If there is no step.
    pub fn new(steps: impl IntoIterator<Item = Code<'a>>) -> Self {
        let steps: Vec<Code> = steps.into_iter().collect();
        let first = steps.first().expect("a route needs a step");
        Route::of_calls(first.sources, steps.iter().map(|step| step.place).collect())
    }

    pub(crate) fn of_calls(sources: &'a Sources<'a>, calls: Vec<Place>) -> Self {
        let calls = calls.into_iter().map(|place| Code::new(sources, place));
        let steps: Vec<_> = calls.collect();
        Route {
            source: steps[0],
            entry: steps.first().filter(|_| steps.len() > 1).copied(),
            circle: Vec::new(),
            steps,
            notes: Vec::new(),
            is_data: false,
            is_cut: false,
            is_long: false,
            has_others: false,
            is_extra: false,
            guesses: 0,
        }
    }

    /// Calls that end where they started.
    pub(crate) fn of_circle(sources: &'a Sources<'a>, calls: Vec<Place>) -> Self {
        let mut route = Route::of_calls(sources, calls);
        // One that calls itself has nothing else in the circle.
        if route.steps.len() > 1 {
            route.circle = route.steps.iter().map(|&step| place_name(step)).collect();
        }
        route
    }

    pub(crate) fn of_uses(sources: &'a Sources<'a>, uses: &[Use]) -> Self {
        let places = uses.iter().map(|one| one.place).collect();
        let notes = uses
            .iter()
            .map(|one| format!("{} uses {}.", one.from, one.to));
        Route {
            notes: notes.enumerate().collect(),
            circle: uses.iter().map(|one| one.from.clone()).collect(),
            ..Route::of_calls(sources, places)
        }
    }

    pub(crate) fn of_data(sources: &'a Sources<'a>, route: &zeroday_flow::Route) -> Self {
        let stops = &route.stops;
        let steps = stops.iter().map(|stop| Code::new(sources, stop.place));
        let steps: Vec<_> = steps.collect();
        let notes = stops.iter().map(|stop| note(sources, stop)).enumerate();
        let mut notes: Vec<(usize, String)> = notes
            .filter_map(|(number, note)| Some((number, note?)))
            .collect();
        if route.more_ways > 0 {
            let note = match route.more_ways {
                1 => "There is 1 longer way here from the same source.".to_owned(),
                count => format!("There are {count} longer ways here from the same source."),
            };
            notes.push((stops.len() - 1, note));
        }
        Route {
            source: route
                .source
                .map_or(steps[0], |place| Code::new(sources, place)),
            steps,
            entry: route.entry.map(|place| Code::new(sources, place)),
            notes,
            is_data: true,
            is_cut: stops.iter().any(|stop| stop.is_after_gap),
            is_long: route.is_long,
            has_others: stops.iter().any(|stop| stop.has_others) || route.more_ways > 0,
            is_extra: route.is_extra,
            guesses: route.guesses,
            circle: Vec::new(),
        }
    }

    /// The first call. For data, the line that it comes from, such as all of
    /// `let name = read();`. See also [`Route::source`].
    pub fn first(&self) -> Code<'a> {
        self.steps[0]
    }

    /// Exactly where the data comes from, such as only the `read()` in `run(read())`. For
    /// calls, the first one.
    pub fn source(&self) -> Code<'a> {
        self.source
    }

    /// How many steps are only a guess. Either we cannot read a function and assume that data
    /// comes out of it, or we only know the name of a method, and not whose it is.
    ///
    /// A rule with many false alarms can leave out routes with more than one.
    pub fn guesses(&self) -> usize {
        self.guesses
    }

    /// The last call, or where the data does harm.
    pub fn sink(&self) -> Code<'a> {
        self.steps[self.steps.len() - 1]
    }

    /// Every step, in order. If untrusted data takes more than
    /// [`max_steps`](crate::Limits::max_steps), some in the middle are left out.
    pub fn steps(&self) -> &[Code<'a>] {
        &self.steps
    }

    pub(crate) fn entry(&self) -> Option<Code<'a>> {
        self.entry
    }

    pub(crate) fn circle(&self) -> &[String] {
        &self.circle
    }

    /// Whether data takes it. Calls and uses are sure, but data can take another way.
    pub(crate) fn is_data(&self) -> bool {
        self.is_data
    }

    /// Whether some steps are left out.
    pub(crate) fn is_cut(&self) -> bool {
        self.is_cut
    }

    /// Whether it has more steps than the rule allows.
    pub(crate) fn is_long(&self) -> bool {
        self.is_long
    }

    /// Whether data can also get there through functions that it does not show.
    pub(crate) fn has_others(&self) -> bool {
        self.has_others
    }

    /// Whether there are thousands of routes, and this is not one of the shortest.
    pub(crate) fn is_extra(&self) -> bool {
        self.is_extra
    }

    /// What there is to say about a step.
    pub(crate) fn note(&self, step: usize) -> Option<String> {
        let notes = self.notes.iter().filter(|(number, _)| *number == step);
        let notes: Vec<&str> = notes.map(|(_, note)| note.as_str()).collect();
        (!notes.is_empty()).then(|| notes.join(" "))
    }
}

fn note(sources: &Sources, stop: &Stop) -> Option<String> {
    let mut notes = Vec::new();
    if stop.is_after_gap {
        notes.push("Some steps before this one are left out.".to_owned());
    }
    if stop.has_others {
        notes.push("Data can also get here through other functions.".to_owned());
    }
    if stop.is_unsure {
        let call = Code::new(sources, stop.place);
        notes.push(format!(
            "We do not know the type here, so {} can also be another function.",
            shorten(call.name())
        ));
    }
    if let Some(node) = stop.guess {
        let call = Code::new(sources, Place { node, ..stop.place });
        notes.push(format!(
            "We cannot read {}, so we guess that the data comes out of it.",
            shorten(call.name())
        ));
    }
    (!notes.is_empty()).then(|| notes.join(" "))
}
