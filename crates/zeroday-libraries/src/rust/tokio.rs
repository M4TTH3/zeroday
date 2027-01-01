//! `tokio` and the other programs that run futures or threads.

use zeroday_ast::{CallFact, Facts, Library, PackageFact, Passes, TypeFact, is, passes};

pub fn library() -> Library {
    Library::rust("tokio")
        .named(
            &["spawn_blocking"],
            passes(Passes::Closure).and(is(&[CallFact::Runs])),
        )
        .named(
            &[
                "blocking_lock",
                "blocking_write",
                "lock_owned",
                "write_owned",
            ],
            is(&[CallFact::SameFields, CallFact::Opened]),
        )
        .named(
            &["blocking_read", "borrow_and_update", "read_owned"],
            is(&[CallFact::SameFields]),
        )
        .named(&["subscribe"], is(&[CallFact::SamePlace]))
        .named(
            &[
                "block_in_place",
                "block_on",
                "scope",
                "spawn_local",
                "timeout",
            ],
            is(&[CallFact::Runs]),
        )
        .named_with(
            1,
            &["blocking_recv", "join_next"],
            is(&[CallFact::WholeItem]),
        )
        .named_with(
            2,
            &["blocking_send"],
            is(&[CallFact::Sends, CallFact::WholeItem]),
        )
        .packages(
            &[
                "actix_rt",
                "actix_web",
                "async_std",
                "pollster",
                "rayon",
                "smol",
                "tauri",
                "tokio",
                "tokio_util",
                "wasm_bindgen_futures",
            ],
            PackageFact::Runtime,
        )
        .types(
            &[
                "OwnedMutexGuard",
                "OwnedRwLockReadGuard",
                "OwnedRwLockWriteGuard",
            ],
            TypeFact::LikeStd,
        )
}
