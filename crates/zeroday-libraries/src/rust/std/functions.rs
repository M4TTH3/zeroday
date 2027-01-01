//! Functions of Rust itself by their full names.

use zeroday_ast::{CallFact, Facts, Library, is};

use super::{FILE, FILES};

pub fn add(library: Library) -> Library {
    library
        // These move a whole value, and all of its fields stay the same.
        .calls(
            &["Box", "std::boxed::Box"],
            &["from_raw", "into_inner", "into_raw", "leak"],
            is(&[CallFact::SameFields]),
        )
        .calls(
            &["std::borrow::Cow"],
            &["Borrowed", "Owned"],
            is(&[CallFact::SameFields]),
        )
        .calls(
            &[
                "LazyCell",
                "LazyLock",
                "std::cell::Cell",
                "std::cell::LazyCell",
                "std::cell::OnceCell",
                "std::sync::LazyLock",
                "std::sync::OnceLock",
            ],
            &["force", "from", "new"],
            is(&[CallFact::SameFields]),
        )
        .call("std::iter::once", is(&[CallFact::SameFields]))
        .calls(
            &["std::mem"],
            &["replace", "swap", "take"],
            is(&[CallFact::SameFields]),
        )
        .calls(
            &["Arc", "Rc", "std::rc::Rc", "std::sync::Arc"],
            &[
                "clone",
                "downgrade",
                "get_mut",
                "into_inner",
                "make_mut",
                "subscribe",
                "try_unwrap",
                "unwrap_or_clone",
                "upgrade",
            ],
            is(&[CallFact::SameFields]),
        )
        .calls(
            &["std::mem"],
            &["replace", "take"],
            is(&[CallFact::PutsNew]),
        )
        // These only put a value into something else.
        .calls(&[""], &["Ok", "Some"], is(&[CallFact::Wraps]))
        .calls(
            &[
                "..::Arc",
                "..::Box",
                "..::Mutex",
                "..::Pin",
                "..::Rc",
                "..::RefCell",
                "..::RwLock",
            ],
            &["new"],
            is(&[CallFact::Wraps]),
        )
        .calls(
            &["..::Arc", "..::Box", "..::Rc"],
            &["pin"],
            is(&[CallFact::Wraps]),
        )
        // `canonicalize`, `read_dir` and `read_link` give other paths, so they are not here.
        .calls(
            FILES,
            &[
                "copy",
                "create_dir",
                "create_dir_all",
                "exists",
                "hard_link",
                "metadata",
                "read",
                "read_to_string",
                "remove_dir",
                "remove_dir_all",
                "remove_file",
                "rename",
                "set_permissions",
                "set_permissions_nofollow",
                "set_times",
                "set_times_nofollow",
                "soft_link",
                "symlink",
                "symlink_dir",
                "symlink_file",
                "symlink_metadata",
                "try_exists",
                "write",
            ],
            is(&[CallFact::AtPath]),
        )
        .calls(
            FILE,
            &[
                "as_fd",
                "as_handle",
                "as_raw_fd",
                "as_raw_handle",
                "by_ref",
                "bytes",
                "chain",
                "create",
                "create_buffered",
                "create_new",
                "flush",
                "from",
                "from_options",
                "from_parts",
                "from_raw_fd",
                "from_raw_handle",
                "from_std",
                "into_parts",
                "into_raw_fd",
                "into_raw_handle",
                "into_std",
                "is_terminal",
                "lock",
                "lock_shared",
                "max_buf_size",
                "metadata",
                "new",
                "open",
                "open_buffered",
                "options",
                "read",
                "read_at",
                "read_buf",
                "read_exact",
                "read_exact_at",
                "read_to_end",
                "read_to_string",
                "read_vectored",
                "rewind",
                "seek",
                "seek_read",
                "seek_relative",
                "seek_write",
                "set_len",
                "set_max_buf_size",
                "set_modified",
                "set_permissions",
                "set_times",
                "stream_len",
                "stream_position",
                "sync_all",
                "sync_data",
                "take",
                "try_clone",
                "try_into_std",
                "try_lock",
                "try_lock_shared",
                "unlock",
                "write",
                "write_all",
                "write_all_at",
                "write_at",
                "write_fmt",
                "write_vectored",
            ],
            is(&[CallFact::AtPath]),
        )
}
