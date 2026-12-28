//! Where files can come from, and what `files` and `git` do the same way.

use std::path::{Path, PathBuf};

use crate::problem::Problem;

/// Bigger files are skipped. Real code stays far below this.
pub const MAX_FILE_SIZE: u64 = 5 * 1024 * 1024;
pub const TOO_BIG: &str = "is larger than 5 MB";
pub const LINK: &str = "is a link, and links are not followed";
pub const NESTED_REPO: &str = "is a separate git repo, so scan it on its own";
pub const ODD_NAME: &str = "has a name that is not valid text";

/// Where the files come from.
pub trait Source: Sync {
    /// The path of every file, sorted.
    fn paths(&self) -> &[String];

    /// What is there but was not listed, such as links.
    fn skipped(&self) -> &[Problem];

    /// Reads a file. Gives `None` if it was deleted.
    fn read(&self, path: &str) -> Result<Option<Vec<u8>>, String>;
}

/// Whether a path is a Rust file.
pub fn is_rust(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".rs")
}

/// The path as text. Bytes that are not text are written like `\xFF`.
pub fn name_of(path: &Path) -> String {
    match path.to_str() {
        Some(name) => name.trim_end_matches('/').to_owned(),
        None => format!("{path:?}").trim_matches('"').to_owned(),
    }
}

/// The path for the bytes git gives.
#[cfg(unix)]
pub fn path_from(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::OsStr::from_bytes(bytes).into()
}

#[cfg(not(unix))]
pub fn path_from(bytes: &[u8]) -> PathBuf {
    String::from_utf8_lossy(bytes).into_owned().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(unix)]
    fn odd_names_stay_different() {
        assert_eq!(name_of(&path_from(b"a\xff.rs")), "a\\xFF.rs");
        assert_eq!(name_of(Path::new("vendor/")), "vendor");
    }
}
