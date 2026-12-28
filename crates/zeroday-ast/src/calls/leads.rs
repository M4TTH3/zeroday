//! The way from a function to a wanted call.
//!
//! Rules wait for this, so nothing here may run in parallel. A waiting thread
//! could get a part of the work and wait for itself.

use std::collections::{HashMap, VecDeque};

use super::Calls;
use crate::Place;

/// The ways to some wanted calls.
#[derive(Debug)]
pub struct Leads {
    starts: HashMap<Place, usize>,
    next: HashMap<usize, Lead>,
}

/// The next step on the way to a wanted call.
#[derive(Debug)]
struct Lead {
    call: Place,
    /// The function it goes to. `None` if the call itself is wanted.
    then: Option<usize>,
}

impl Leads {
    /// The calls that lead from a function to the wanted one.
    pub fn route(&self, function: Place) -> Option<Vec<Place>> {
        let first = self.next.get(self.starts.get(&function)?);
        let steps = std::iter::successors(first, |lead| self.next.get(&lead.then?));
        Some(steps.map(|lead| lead.call).collect())
    }
}

impl Calls {
    /// Finds which functions lead to a wanted call, and how.
    pub fn leading_to(&self, wanted: impl Fn(Place) -> bool) -> Leads {
        let functions = self.functions.iter();
        let direct: Vec<Option<Place>> = functions
            .map(|function| {
                let mut places = function.places().map(|(place, _)| place);
                places.find(|&place| wanted(place))
            })
            .collect();
        let mut callers: Vec<Vec<(usize, Place)>> = vec![Vec::new(); self.functions.len()];
        for (number, function) in self.functions.iter().enumerate() {
            for (place, targets) in function.places() {
                for &target in targets {
                    callers[target].push((number, place));
                }
            }
        }
        // Go backwards from the wanted calls, so the shortest way comes first.
        let mut next: HashMap<usize, Lead> = HashMap::new();
        let mut todo = VecDeque::new();
        for (number, place) in direct.into_iter().enumerate() {
            if let Some(call) = place {
                next.insert(number, Lead { call, then: None });
                todo.push_back(number);
            }
        }
        while let Some(function) = todo.pop_front() {
            for &(caller, call) in &callers[function] {
                next.entry(caller).or_insert_with(|| {
                    todo.push_back(caller);
                    Lead {
                        call,
                        then: Some(function),
                    }
                });
            }
        }
        let numbers = self.numbers.iter();
        let starts = numbers.filter(|(_, number)| next.contains_key(number));
        Leads {
            starts: starts.map(|(&place, &number)| (place, number)).collect(),
            next,
        }
    }
}
