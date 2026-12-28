use zeroday_ast::Place;

use crate::{Code, Sources};

/// The calls that lead to a problem.
///
/// A function that is passed on counts too, as in `list.map(f)`.
#[derive(Clone, Debug)]
pub struct Route<'a> {
    steps: Vec<Code<'a>>,
}

impl<'a> Route<'a> {
    pub(crate) fn of_calls(sources: &'a Sources<'a>, calls: Vec<Place>) -> Self {
        let calls = calls.into_iter().map(|place| Code::new(sources, place));
        Route {
            steps: calls.collect(),
        }
    }

    /// The first call.
    pub fn first(&self) -> Code<'a> {
        self.steps[0]
    }

    /// The last call.
    pub fn sink(&self) -> Code<'a> {
        self.steps[self.steps.len() - 1]
    }

    /// Every step, in order.
    pub fn steps(&self) -> &[Code<'a>] {
        &self.steps
    }
}
