//! `async_walkdir`, `ignore`, `jwalk` and `walkdir`.

use zeroday_ast::{Facts, Library, READ_FILE, does};

pub fn library() -> Library {
    Library::rust("walkdir")
        .methods(
            &[
                "async_walkdir::WalkDir",
                "ignore::Walk",
                "ignore::WalkBuilder",
                "jwalk::WalkDir",
                "jwalk::WalkDirGeneric",
                "walkdir::WalkDir",
            ],
            &["add"],
            does(READ_FILE, 1),
        )
        .calls(
            &[
                "async_walkdir::WalkDir",
                "ignore::Walk",
                "ignore::WalkBuilder",
                "jwalk::WalkDir",
                "jwalk::WalkDirGeneric",
                "walkdir::WalkDir",
            ],
            &["new"],
            does(READ_FILE, 0),
        )
}
