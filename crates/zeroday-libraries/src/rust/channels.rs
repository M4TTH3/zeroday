//! Lists and channels for many threads: `crossbeam`, `flume` and the ones of `tokio` and `futures`.

use zeroday_ast::{CallFact, Facts, Library, TypeFact, is, returns};

pub fn library() -> Library {
    let library = Library::rust("channels")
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
        .opened_by(&["Sender"], &["subscribe"]);
    with_types(library)
}

/// Each of them gives both ends.
fn with_types(library: Library) -> Library {
    library
        .calls(
            &["async_channel", "crossbeam_channel", "flume"],
            &["bounded", "unbounded"],
            returns("<T> -> (self::Sender<T>, self::Receiver<T>)"),
        )
        .calls(
            &[
                "..::tokio::sync::broadcast",
                "..::tokio::sync::mpsc",
                "..::tokio::sync::oneshot",
                "futures::channel::mpsc",
                "futures::channel::oneshot",
                "futures_channel::mpsc",
                "futures_channel::oneshot",
                "std::sync::mpsc",
            ],
            &["channel"],
            returns("<T> -> (self::Sender<T>, self::Receiver<T>)"),
        )
        // Only this one gets its first value here. The others get a number, or nothing.
        .calls(
            &["..::tokio::sync::watch"],
            &["channel"],
            returns("<T>(T) -> (self::Sender<T>, self::Receiver<T>)"),
        )
        .calls(
            &["..::tokio::sync::mpsc"],
            &["unbounded_channel"],
            returns("<T> -> (self::UnboundedSender<T>, self::UnboundedReceiver<T>)"),
        )
        .calls(
            &["futures::channel::mpsc", "futures_channel::mpsc"],
            &["unbounded"],
            returns("<T> -> (self::UnboundedSender<T>, self::UnboundedReceiver<T>)"),
        )
        .call(
            "std::sync::mpsc::sync_channel",
            returns("<T> -> (self::SyncSender<T>, self::Receiver<T>)"),
        )
}
