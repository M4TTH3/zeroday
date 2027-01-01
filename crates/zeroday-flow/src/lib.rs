//! Follows untrusted data from where it comes in to where it does harm.
//!
//! 1. `taint` is what a rule asks for. `picked` finds the code for everything else
//!    that a rule can name, such as a field.
//! 2. `build` cuts each function into a `graph` of simple steps. `fields` knows which
//!    parts of a value are apart, such as `user.name` and `user.id`, and `functions`
//!    which of them only hold functions.
//! 3. `site` works out what each call means for the rule. `origins` goes back to what
//!    made a value, such as the `Command::new` behind `command.arg(x)`. `library` knows
//!    common libraries, and `foreign` tells which values they made. `visitors`
//!    finds the inputs that a web framework fills in. `shared` finds the types
//!    that can change without `mut`.
//! 4. `follow` takes the data through one function. `walk` decides which part of
//!    the function comes next. `constants` knows what is `true` or `false` for
//!    sure, and `fixed` finds lists that never change. `marks` keeps which parts of
//!    a value are untrusted.
//! 5. `run` does this for all functions, starting with those that call no
//!    others.
//! 6. `ways` picks the shortest ones, and `route` puts the steps together for the
//!    report. `inner_text` writes down what was found out on the way, to compare two
//!    versions of zeroday.
//!
//! For rules about a web server, `endpoints` finds each function that answers requests, with
//! its address and what is around it. `handlers` knows which code is given to a server, and
//! `visitors` uses that too. `routers` follows a router from there to the outside, and
//! `outside` puts together what is on the way. `behind` tells whether a layer is a login.
//! `chains` reads what a router already has, `addresses` a text such as `"/users/{id}"`,
//! `warp` its filters, and `values` what a variable stands for.
//!
//! What callers have to know about a function is kept in a summary, such as
//! "input 0 reaches the result". So it is not read again for each caller.

mod addresses;
mod behind;
mod build;
mod chains;
mod clients;
mod constants;
mod endpoints;
mod fields;
mod filled;
mod fixed;
mod follow;
mod foreign;
mod functions;
mod graph;
mod handlers;
mod inner_text;
mod lent;
mod letters;
mod library;
mod marks;
mod mistakes;
mod numbers;
mod origins;
mod outgoing;
mod outside;
mod own_routes;
mod pattern;
mod picked;
mod route;
mod routers;
mod run;
mod shared;
mod shown;
mod site;
mod taint;
mod values;
mod visitors;
mod walk;
mod warp;
mod ways;
mod yours;

pub use addresses::UNKNOWN;
pub use behind::{has_input, is_behind};
pub use endpoints::{Endpoint, find_endpoints};
pub use foreign::guess;
pub use handlers::HttpMethod;
pub use library::is_only_a_note;
pub use mistakes::{Mistake, Wrong, mistakes};
pub use numbers::{NumbersRead, numbers_read};
pub use pattern::pattern_of;
pub use route::{Route, Stop};
pub use run::{Options, Outcome, find_routes, unused_names};
pub use taint::{
    Argument, CallsThat, Cleaner, Function, Sink, Source, Taint, ValueOf, any_of, call, calls_that,
    field, input_of_type, inputs_of, method, parse_to_number, public_inputs, value_of,
    web_request_params,
};
