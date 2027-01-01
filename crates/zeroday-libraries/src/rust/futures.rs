//! `futures` and its smaller versions.

use zeroday_ast::steps::Difference;
use zeroday_ast::{CallFact, Facts, Library, OfResult, PackageFact, Passes, is, of_result, passes};

pub fn library() -> Library {
    Library::rust("futures")
        .named(&["map_ok"], of_result(OfResult::WithData))
        .named(
            &[
                "buffer_unordered",
                "buffered",
                "for_each_concurrent",
                "select_next_some",
                "try_buffer_unordered",
                "try_buffered",
            ],
            is(&[CallFact::SameFields]),
        )
        .named(&["boxed", "boxed_local"], is(&[CallFact::Runs]))
        .named_with(
            2,
            &["unbounded_send"],
            is(&[CallFact::Sends, CallFact::WholeItem]),
        )
        .calls(
            &[
                "futures::future",
                "futures_lite::future",
                "futures_util::future",
            ],
            &[
                "join",
                "join3",
                "join4",
                "join5",
                "try_join",
                "try_join3",
                "try_join4",
                "try_join5",
            ],
            is(&[CallFact::SideBySide]),
        )
        .calls(
            &[
                "futures::future",
                "futures_lite::future",
                "futures_util::future",
            ],
            &["join_all", "ready", "try_join_all"],
            is(&[CallFact::SameFields]),
        )
        .calls(
            &[
                "futures::stream",
                "futures_lite::stream",
                "futures_util::stream",
                "tokio_stream",
            ],
            &["iter"],
            is(&[CallFact::SameFields]),
        )
        .calls(
            &[
                "futures::stream",
                "futures_lite::stream",
                "futures_util::stream",
            ],
            &["once"],
            is(&[CallFact::SameFields]),
        )
        .calls(
            &[
                "futures::..::FuturesOrdered",
                "futures::..::FuturesUnordered",
                "futures_util::..::FuturesOrdered",
                "futures_util::..::FuturesUnordered",
            ],
            &["from_iter"],
            is(&[CallFact::SameFields]),
        )
        .named(
            &["join!", "try_join!"],
            passes(Passes::All).and(is(&[
                CallFact::KeepsInputs,
                CallFact::RunsInputs,
                CallFact::SideBySide,
            ])),
        )
        .named(
            &["pin_mut!"],
            is(&[CallFact::BorrowsInputs, CallFact::RunsInputs]),
        )
        .named(&["ready!"], passes(Passes::All))
        .macro_anywhere(
            "ready!($x)",
            "match $x { Poll::Ready(value) => value, Poll::Pending => return Poll::Pending }",
            Some(Difference::Ready),
        )
        .packages(
            &["futures", "futures_executor", "futures_util"],
            PackageFact::Runtime,
        )
}
