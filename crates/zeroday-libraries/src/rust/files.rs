//! `atomicwrites`, `fs_extra`, `glob`, `remove_dir_all` and `trash`.

use zeroday_ast::{Facts, Library, READ_FILE, WRITE_FILE, does};

pub fn library() -> Library {
    Library::rust("files")
        .calls(&["glob"], &["glob", "glob_with"], does(READ_FILE, 0))
        .calls(&["atomicwrites::AtomicFile"], &["new"], does(WRITE_FILE, 0))
        .calls(&["trash"], &["delete"], does(WRITE_FILE, 0))
        .calls(
            &["remove_dir_all"],
            &["ensure_empty_dir", "remove_dir_all", "remove_dir_contents"],
            does(WRITE_FILE, 0),
        )
        .calls(
            &["fs_extra::dir", "fs_extra::file"],
            &[
                "get_dir_content",
                "get_dir_content2",
                "get_size",
                "ls",
                "read_to_string",
            ],
            does(READ_FILE, 0),
        )
        .calls(
            &["fs_extra::dir", "fs_extra::file"],
            &["create", "create_all", "remove", "write_all"],
            does(WRITE_FILE, 0),
        )
        .calls(
            &["fs_extra", "fs_extra::dir", "fs_extra::file"],
            &["copy", "copy_items", "copy_with_progress"],
            does(READ_FILE, 0),
        )
        .calls(
            &["fs_extra", "fs_extra::dir", "fs_extra::file"],
            &["copy", "copy_items", "copy_with_progress"],
            does(WRITE_FILE, 1),
        )
        .calls(
            &["fs_extra", "fs_extra::dir", "fs_extra::file"],
            &[
                "move_dir",
                "move_dir_with_progress",
                "move_file",
                "move_file_with_progress",
                "move_items",
            ],
            does(WRITE_FILE, 0).and(does(WRITE_FILE, 1)),
        )
        .calls(&["fs_extra"], &["remove_items"], does(WRITE_FILE, 0))
}
