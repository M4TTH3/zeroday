//! Clears false alarms by asking a small AI model called Jev.
//!
//! Jev answers yes or no questions with a number from 0 to 1. [`Triage`] takes
//! each finding through these steps:
//!
//! 1. `evidence` collects the code Jev needs to see.
//! 2. `helpers` lists the project's own functions, macros and types that this code uses.
//! 3. `request` turns both into questions, always in the same form.
//! 4. `cache` looks for saved answers.
//! 5. `jev` asks, if there are none.
//! 6. `verdict` turns the numbers into a status.
//!
//! If the answer depends on a helper, its code is added, and steps 2 to 5 run again.
//! `reading` does this for one finding, and `queue` asks for all of them.

mod cache;
mod cost;
mod evidence;
mod helpers;
mod inputs;
mod jev;
mod macros;
mod print;
mod queue;
mod reading;
mod request;
mod triage;
mod verdict;

pub use cache::Cache;
pub use cost::Cost;
pub use jev::Jev;
pub use request::{Answers, Request};
pub use triage::{Case, Triage, Triaged};
pub use verdict::{EvidenceInfo, HelperInfo, Missing, Status, Verdict};

/// Something that answers questions. [`Jev`] is the real one.
pub trait Judge: Sync {
    /// Asks all questions in a request.
    fn ask(&self, request: &Request) -> Result<Reply, Failure>;
}

/// What came back for a [`Request`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reply {
    /// The answers to all of its questions.
    pub answers: Answers,
    /// What they cost.
    pub cost: Cost,
}

/// Why there is no answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    /// What went wrong.
    pub what: String,
    /// Whether every other question would fail too, as with a wrong key.
    pub is_final: bool,
}
