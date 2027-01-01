//! One shape for code from any language.
//!
//! A [`Tree`] holds one file. Every piece of code in it is a [`Node`] with a
//! [`Kind`]. Rules work with these, so they never see a parser.
//!
//! [`Names`] says what each name in a file refers to, and a [`Project`] connects
//! all files.
//!
//! For what a function does, there are [core steps](steps), a small form of code that every language
//! is turned into. What runs before what comes from those, see [`Order`]. For a single piece of
//! code, the tree answers questions that mean the same everywhere, such as [`Tree::call`],
//! [`Tree::behind`], [`Tree::creation`] and [`Tree::input`].
//!
//! To add a language, start with [`steps::Language`].

mod arc_swap;
mod behind;
mod call_code;
mod calls;
mod circles;
mod condition;
mod creation;
mod definitions;
mod derefs;
mod derived;
mod docs;
mod dominators;
mod ends;
mod exports;
mod facts;
mod for_others;
mod format;
mod framework;
mod from_outside;
mod futures;
mod hidden;
mod holds;
mod imported;
mod inner;
mod kept;
mod kind;
mod known;
mod last_changes;
mod leaving;
mod libraries;
mod library_traits;
mod life;
mod macro_inputs;
mod macro_versions;
mod macro_words;
mod made;
mod made_types;
mod modules;
mod name;
mod names;
mod needs;
mod order;
mod order_of_steps;
mod order_text;
mod orders;
mod passed;
mod passed_on;
mod passing_macros;
mod project;
mod reach;
mod rule_for;
mod same;
mod std_io;
mod std_methods;
mod std_names;
mod std_types;
pub mod steps;
mod sure_macros;
mod together;
mod tree;
mod ty;
mod types;
mod unseen;
mod uses;
mod value_ends;
mod values;
mod ways_out;

pub use arc_swap::is_swap;
pub use behind::Through;
pub use call_code::{CallCode, Callable};
pub use calls::{
    Caller, Calls, Certainty, Guess, Leads, MAX_TARGETS, Targets, Walk, also_has_those_of,
    is_text_or_list,
};
pub use circles::{Circles, Use};
pub use condition::{Ask, BuildCondition, Choice, ConditionId};
pub use creation::{CreatedFrom, Creation, Takes};
pub use definitions::{InputCode, Lent};
pub use docs::is_docs;
pub use ends::{ExitKind, can_be_select, ends, fits_end, is_select, is_select_name, macro_name};
pub use facts::{CallFact, InMap, Inputs, OfResult, PackageFact, Passes, TypeFact};
pub use format::{FormatPart, holes, shown_by_text};
pub use framework::{Endpoint, Framework, HttpMethod, UNKNOWN, Visitors};
pub use futures::{Listed, Waits, is_task, listed, waits};
pub use hidden::Hidden;
pub use inner::{Inner, name_in_text, types_in_text};
pub use kind::{Kind, Literal};
pub use known::{KnownMethods, NameAt};
pub use last_changes::LastChanges;
pub use leaving::{Leaving, LeavingMacros};
pub use libraries::{
    Adds, Concept, Described, Effect, Entry, Facts, Fits, Libraries, Library, MacroMeaning,
    PlainCode, PlainPattern, PlainQuestion, READ_FILE, RUN_PROGRAM, RUN_SQL, SEND_REQUEST,
    WRITE_FILE, adds, also_after_a_dot, can_be_several, does, does_not, empties, gives_itself,
    in_map, is, makes, of_result, passes, passes_nothing_on, passes_on, returns, safe_for,
    safe_in_url_query, sends_to,
};
pub use life::{keeps_it, while_alive};
pub use macro_inputs::MacroInputs;
pub use macro_versions::MacroVersion;
pub use modules::{Package, Written, clean_path};
pub use name::check_name;
pub use names::{Meaning, Names, VariableId};
pub use order::{After, Answer, Before, Known, Order};
pub use passed::{Passed, Values};
pub use project::{File, FileId, Place, Project};
pub use same::{Gives, gives, is_of_other_enum};
pub use std_methods::{can_change_by_name, has_method, is_common, only_looks_at, takes_a_number};
pub use std_types::only_says_that_it_stopped;
pub use together::together;
pub use tree::{Marks, Node, NodeId, Span, Tree, TreeBuilder, Unread, Why};
pub use ty::{FUTURE, LIST, POINTER, TUPLE, Type, UNKNOWN_ERROR};
pub use value_ends::{ValueEndKind, ValueEnds, value_ends};
pub use values::{all_values, first_value, is_nothing, last_value, value_of, values_of};
