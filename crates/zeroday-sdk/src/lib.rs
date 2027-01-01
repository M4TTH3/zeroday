//! Everything needed to write a zeroday rule.
//!
//! A rule is a type that implements [`Plugin`]. It gets the code through a
//! [`FileCx`] or [`ProjectCx`] and reports what it finds to [`Findings`].
//!
//! ```
//! use zeroday_sdk::{FileCx, Findings, Plugin};
//!
//! struct NoExit;
//!
//! impl Plugin for NoExit {
//!     fn id(&self) -> &'static str {
//!         "no-exit"
//!     }
//!
//!     fn check_file(&self, cx: &FileCx, out: &mut Findings) {
//!         for call in cx.calls("std::process::exit") {
//!             out.report(call, "return an error instead of stopping the program");
//!         }
//!     }
//! }
//! ```
//!
//! To follow data from one place to another, use [`ProjectCx::taint`]. If the name of a
//! function is not enough to say what you mean, look for the code with
//! [`ProjectCx::find`] and use [`any_of`].
//!
//! For anything the methods here do not cover, [`Code::kind`] gives direct
//! access to the tree. [`Code::outline`] shows what the tree of some code looks
//! like.
//!
//! The `zeroday` crate has all of this as `zeroday::sdk`, so a rule only needs
//! that one. Test it with `zeroday::check`.

mod about;
mod after_answer;
mod allowed;
mod always;
mod any_of;
mod arms;
mod callers;
mod code;
mod compared;
mod comparison;
mod context;
mod endpoint;
mod error_end;
mod example;
mod failed;
mod field_values;
mod findings;
mod limits;
mod macro_checks;
mod macro_version;
mod maximums;
mod named;
mod names;
mod number;
mod order;
mod origin;
mod package;
mod parts;
mod plugin;
mod route;
mod run;
mod same_value;
mod scope;
#[doc(hidden)]
pub mod secrets;
mod sources;
mod statuses;
mod text;
mod texts;
mod value_ends;
mod walk;
mod words;

pub use about::on_windows;
pub use after_answer::AfterAnswer;
pub use allowed::Checks;
pub use always::Always;
pub use any_of::{any_of, inputs_of, value_of};
pub use code::Code;
pub use comparison::{Comparison, Sign};
pub use context::{FileCx, ProjectCx};
pub use endpoint::Endpoint;
pub use example::Example;
pub use findings::{Finding, Findings, Found, Question, Spot, Step};
pub use limits::Limits;
pub use macro_version::MacroVersion;
pub use maximums::{Maximum, Minimum};
pub use order::{Condition, Exit};
pub use package::Package;
pub use plugin::{Plugin, Trust};
pub use route::Route;
#[doc(hidden)]
pub use run::{Notes, RuleRun};
#[doc(hidden)]
pub use scope::Scope;
#[doc(hidden)]
pub use sources::{Opened, Sources};
pub use text::{TextHit, Texts};
pub use texts::UNKNOWN;
pub use value_ends::ValueEnd;
pub use walk::{Walk, Ways};
pub use words::words;
#[doc(hidden)]
pub use zeroday_ast::check_name;
pub use zeroday_ast::{
    Adds, Concept, Effect, Library, READ_FILE, RUN_PROGRAM, RUN_SQL, SEND_REQUEST, WRITE_FILE,
    adds, does, does_not, empties, gives_itself, passes_nothing_on, passes_on, returns, safe_for,
    safe_in_url_query, sends_to,
};
pub use zeroday_ast::{
    Certainty, ExitKind, FormatPart, HttpMethod, Kind, Literal, NodeId, Span, Type, ValueEndKind,
};
pub use zeroday_flow::{
    Argument, CallsThat, Cleaner, Function, NumbersRead, Sink, Source, Taint, ValueOf, call,
    calls_that, field, input_of_type, method, numbers_read, parse_to_number, public_inputs,
    web_request_params,
};
#[doc(hidden)]
pub use zeroday_flow::{Mistake, Options, Wrong, guess, mistakes};
