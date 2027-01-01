//! Follows untrusted data from where it comes in to where it does harm.
//!
//! 1. `taint` is what a rule asks for. `picked` finds the code for everything else that a rule can
//!    name, such as a field. `numbers` and `outgoing` help with two such questions, which numbers
//!    come from a file and which requests go out. `pattern` reads the address of a web server.
//! 2. `build` turns the core steps of each function into a `graph`, which says what they mean for
//!    data. `fields` knows which parts of a value are apart, such as `user.name` and `user.id`, and
//!    `functions` which of them only hold functions.
//! 3. `site` works out what each call means for the rule. `yours` asks the library files of the
//!    user, and `library` ours. `origins` goes back to what made a value, such as the
//!    `Command::new` behind `command.arg(x)`, and `foreign` tells which values a library made.
//!    `clients` knows the ones that answer, such as a connection. `lent` and `shared` find what a
//!    function can change without giving it back.
//! 4. `follow` takes the data through one function. `walk` decides which part of the function comes
//!    next. `constants` knows what is `true` or `false` for sure, `fixed` finds lists that never
//!    change, and `letters` checks that only let harmless text through. `shown` says what of a value
//!    gets into a text. `marks` keeps which parts of a value are untrusted.
//! 5. `run` does this for all functions, starting with those that call no others. `filled` connects
//!    a function that fills a field with one that reads it.
//! 6. `ways` picks the shortest ones, and `route` puts the steps together for the report.
//!
//! `mistakes` and `for_nothing` look for entries in the library files of the user that do nothing.
//! `inner_text` writes down what was found out on the way, to compare two versions of zeroday.
//!
//! No language and no library is known here. Code comes as [core steps](zeroday_ast::steps), and
//! what a library does is in `zeroday-libraries`, with everything about web frameworks. A project
//! has those with it, and this crate only asks.
//!
//! What callers have to know about a function is kept in a summary, such as
//! "input 0 reaches the result". So it is not read again for each caller.

mod build;
mod clients;
mod constants;
mod fields;
mod filled;
mod fixed;
mod follow;
mod for_nothing;
mod foreign;
mod functions;
mod graph;
mod inner_text;
mod lent;
mod letters;
mod library;
mod marks;
mod mistakes;
mod numbers;
mod origins;
mod outgoing;
mod pattern;
mod picked;
mod route;
mod run;
mod shared;
mod shown;
mod site;
mod taint;
mod walk;
mod ways;
mod yours;

pub use foreign::guess;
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
