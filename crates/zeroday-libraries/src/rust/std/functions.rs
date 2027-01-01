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
                "into_std",
                "lock",
                "new",
                "open",
                "open_buffered",
                "options",
                "read",
                "read_to_end",
                "read_to_string",
                "seek",
                "set_len",
                "set_permissions",
                "sync_all",
                "sync_data",
                "try_clone",
                "try_lock",
                "write",
                "write_all",
            ],
            is(&[CallFact::AtPath]),
        )
}
