use zeroday_ast::Place;
use zeroday_flow::Stop;

use crate::findings::shorten;
use crate::{Code, Sources};

/// The way to a problem. Either the calls that lead there, or the places that
/// untrusted data goes through.
///
/// For calls, a function that is passed on counts too, as in `list.map(f)`.
#[derive(Clone, Debug)]
pub struct Route<'a> {
    steps: Vec<Code<'a>>,
    /// The call that leads to the last step, if that is in another function.
    entry: Option<Code<'a>>,
    /// What there is to say about some of the steps, by number.
    notes: Vec<(usize, String)>,
    is_cut: bool,
    has_others: bool,
}

impl<'a> Route<'a> {
    pub(crate) fn of_calls(sources: &'a Sources<'a>, calls: Vec<Place>) -> Self {
        let calls = calls.into_iter().map(|place| Code::new(sources, place));
        let steps: Vec<_> = calls.collect();
        Route {
            entry: steps.first().filter(|_| steps.len() > 1).copied(),
            steps,
            notes: Vec::new(),
            is_cut: false,
            has_others: false,
        }
    }

    pub(crate) fn of_data(sources: &'a Sources<'a>, route: &zeroday_flow::Route) -> Self {
        let stops = &route.stops;
        let steps = stops.iter().map(|stop| Code::new(sources, stop.place));
        let notes = stops.iter().map(|stop| note(sources, stop)).enumerate();
        Route {
            steps: steps.collect(),
            entry: route.entry.map(|place| Code::new(sources, place)),
            notes: notes
                .filter_map(|(number, note)| Some((number, note?)))
                .collect(),
            is_cut: stops.iter().any(|stop| stop.is_after_gap),
            has_others: stops.iter().any(|stop| stop.has_others),
        }
    }

    /// The first call, or where the data comes from.
    pub fn first(&self) -> Code<'a> {
        self.steps[0]
    }

    /// The last call, or where the data does harm.
    pub fn sink(&self) -> Code<'a> {
        self.steps[self.steps.len() - 1]
    }

    /// Every step, in order. Some in the middle are left out if untrusted data
    /// takes more than 50.
    pub fn steps(&self) -> &[Code<'a>] {
        &self.steps
    }

    pub(crate) fn entry(&self) -> Option<Code<'a>> {
        self.entry
    }

    /// Whether some steps are left out.
    pub(crate) fn is_cut(&self) -> bool {
        self.is_cut
    }

    /// Whether data can also get there through functions that it does not show.
    pub(crate) fn has_others(&self) -> bool {
        self.has_others
    }

    /// What there is to say about a step.
    pub(crate) fn note(&self, step: usize) -> Option<String> {
        let mut notes = self.notes.iter();
        let (_, note) = notes.find(|(number, _)| *number == step)?;
        Some(note.clone())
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
    if let Some(node) = stop.guess {
        let call = Code::new(sources, Place { node, ..stop.place });
        notes.push(format!(
            "We cannot read {}, so we guess that the data comes out of it.",
            shorten(call.name())
        ));
    }
    (!notes.is_empty()).then(|| notes.join(" "))
}
