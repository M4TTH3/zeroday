//! Lists and channels for many threads: `crossbeam`, `flume` and the ones of `tokio` and `futures`.

use zeroday_ast::{CallFact, Facts, Library, TypeFact, is};

pub fn library() -> Library {
    Library::rust("channels")
        .named(&["force_push"], is(&[CallFact::FillsShared]))
        .named_with(1, &["recv_async"], is(&[CallFact::WholeItem]))
        .types(&["ArrayQueue", "SegQueue"], TypeFact::Shares)
        // Also the functions that make one.
        .types(
            &[
                "Sender",
                "SyncSender",
                "UnboundedSender",
                "bounded",
                "channel",
                "sync_channel",
                "unbounded",
                "unbounded_channel",
            ],
            TypeFact::Locks,
        )
        // A sender only takes something, and nobody gets it out again.
        .types(&["*Sender"], TypeFact::OnlyNames)
        .types(
            &[
                "..::broadcast::Sender",
                "..::watch::Sender",
                "async_broadcast::Sender",
            ],
            TypeFact::ShowsLast,
        )
        .opened_by(&["Sender"], &["subscribe"])
}
