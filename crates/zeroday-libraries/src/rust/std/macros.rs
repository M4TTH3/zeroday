//! The macros of Rust itself.

use zeroday_ast::steps::Difference;
use zeroday_ast::{CallFact, Facts, Library, Passes, is, makes, passes};

/// Macros that act like a function.
pub(super) fn add(library: Library) -> Library {
    let shows = || is(&[CallFact::OnlyLooks, CallFact::ShowsInputs]);
    library
        .named(
            &["format!"],
            passes(Passes::All)
                .and(makes("String"))
                .and(shows())
                .and(is(&[CallFact::OnlyFromStd, CallFact::RunsInputs])),
        )
        .named(
            &["format_args!"],
            passes(Passes::All)
                .and(shows())
                .and(is(&[CallFact::RunsInputs])),
        )
        .named(
            &["concat!"],
            passes(Passes::All).and(is(&[CallFact::OnlyLooks])),
        )
        .named(
            &["vec!"],
            passes(Passes::All).and(is(&[
                CallFact::KeepsInputs,
                CallFact::ListsInputs,
                CallFact::OnlyFromStd,
                CallFact::OnlyLooks,
                CallFact::RunsInputs,
            ])),
        )
        .named(
            &["dbg!"],
            passes(Passes::All).and(is(&[
                CallFact::KeepsInputs,
                CallFact::OnlyLooks,
                CallFact::RunsInputs,
            ])),
        )
        .named(
            &["write!", "writeln!"],
            passes(Passes::All).and(is(&[
                CallFact::BorrowsInputs,
                CallFact::RunsInputs,
                CallFact::ShowsInputs,
            ])),
        )
        .named(
            &["pin!"],
            passes(Passes::All).and(is(&[CallFact::KeepsInputs, CallFact::RunsInputs])),
        )
        .named(
            &["try!"],
            passes(Passes::All).and(is(&[CallFact::RunsInputs])),
        )
        .named(
            &["print!", "println!", "eprint!", "eprintln!"],
            passes(Passes::Nothing)
                .and(shows())
                .and(is(&[CallFact::RunsInputs])),
        )
        .named(
            &["matches!"],
            passes(Passes::Nothing).and(is(&[
                CallFact::OnlyFromStd,
                CallFact::OnlyLooks,
                CallFact::RunsInputs,
            ])),
        )
        .named(
            &["addr_of!", "addr_of_mut!"],
            is(&[CallFact::BorrowsInputs, CallFact::RunsInputs]),
        )
        .named(
            &[
                "cfg!",
                "column!",
                "env!",
                "file!",
                "include_bytes!",
                "include_str!",
                "line!",
                "module_path!",
                "option_env!",
                "stringify!",
            ],
            passes(Passes::Nothing),
        )
        .named(
            &["panic!", "todo!", "unreachable!"],
            passes(Passes::Nothing).and(shows()).and(is(&[
                CallFact::OnlyFromStd,
                CallFact::Panics,
                CallFact::RunsInputs,
            ])),
        )
        .named(
            &["unimplemented!"],
            passes(Passes::Nothing).and(is(&[
                CallFact::OnlyFromStd,
                CallFact::Panics,
                CallFact::RunsInputs,
                CallFact::ShowsInputs,
            ])),
        )
        .named(
            &["assert!", "debug_assert!"],
            passes(Passes::Nothing)
                .and(shows())
                .and(is(&[CallFact::OnlyFromStd])),
        )
        .named(
            &[
                "assert_eq!",
                "assert_ne!",
                "debug_assert_eq!",
                "debug_assert_ne!",
            ],
            passes(Passes::Nothing).and(shows()),
        )
}

/// Macros that stand for a check. With `==`, both readers ask if the sides are the same, and with
/// `!=` if they are not, so the answer after the macro is always a yes.
pub(super) fn checks(library: Library) -> Library {
    let only_order = Some(Difference::AssertEqual);
    library
        .macro_anywhere(
            "assert!($ok, $message..)",
            "if !$ok { panic!($message) }",
            None,
        )
        .macro_anywhere(
            "assert_eq!($left, $right, $message..)",
            "if !($left == $right) { panic!($message) }",
            only_order,
        )
        .macro_anywhere(
            "assert_ne!($left, $right, $message..)",
            "if !($left != $right) { panic!($message) }",
            only_order,
        )
        // The value and its pattern are one input, as in `matches!`.
        .macro_anywhere(
            "assert_matches!($fits, $message..)",
            "if !$fits { panic!($message) }",
            only_order,
        )
        .macro_anywhere(
            "debug_assert!($ok, $message..)",
            "if cfg!(debug_assertions) { if !$ok { panic!($message) } }",
            only_order,
        )
        .macro_anywhere(
            "debug_assert_eq!($left, $right, $message..)",
            "if cfg!(debug_assertions) { if !($left == $right) { panic!($message) } }",
            only_order,
        )
        .macro_anywhere(
            "debug_assert_ne!($left, $right, $message..)",
            "if cfg!(debug_assertions) { if !($left != $right) { panic!($message) } }",
            only_order,
        )
        .macro_anywhere(
            "debug_assert_matches!($fits, $message..)",
            "if cfg!(debug_assertions) { if !$fits { panic!($message) } }",
            only_order,
        )
}
