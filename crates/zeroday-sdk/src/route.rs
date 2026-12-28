use zeroday_ast::Place;
use zeroday_flow::Stop;

use crate::{Code, Sources};

/// The way to a problem. Either the calls that lead there, or the places that
/// untrusted data goes through.
///
/// For calls, a function that is passed on counts too, as in `list.map(f)`.
#[derive(Clone, Debug)]
pub struct Route<'a> {
    steps: Vec<Code<'a>>,
    /// What we guessed at some of the steps, by number.
    guesses: Vec<(usize, String)>,
}

impl<'a> Route<'a> {
    pub(crate) fn of_calls(sources: &'a Sources<'a>, calls: Vec<Place>) -> Self {
        let calls = calls.into_iter().map(|place| Code::new(sources, place));
        Route {
            steps: calls.collect(),
            guesses: Vec::new(),
        }
    }

    pub(crate) fn of_data(sources: &'a Sources<'a>, stops: &[Stop]) -> Self {
        let steps = stops.iter().map(|stop| Code::new(sources, stop.place));
        let guesses = stops.iter().enumerate();
        Route {
            steps: steps.collect(),
            guesses: guesses
                .filter_map(|(number, stop)| Some((number, stop.guess.clone()?)))
                .collect(),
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

    /// Every step, in order.
    pub fn steps(&self) -> &[Code<'a>] {
        &self.steps
    }

    /// What we had to guess at a step.
    pub(crate) fn note(&self, step: usize) -> Option<String> {
        let (_, function) = self.guesses.iter().find(|(number, _)| *number == step)?;
        Some(format!(
            "We cannot read {function}, so we guess that the data comes out of it."
        ))
    }
}
