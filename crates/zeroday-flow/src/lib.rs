//! Follows values through functions.

mod ask;
mod build;
mod graph;
mod library;
mod route;
mod run;
mod site;
mod taint;
mod walk;

pub use ask::{
    Argument, Cleaner, Function, Sink, Source, Taint, call, input_of_type, method, parse_to_number,
    web_request_params,
};
pub use graph::*;
pub use route::{Stop, Way};
pub use run::{Outcome, run};
pub use walk::{Analysis, walk};
