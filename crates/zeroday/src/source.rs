//! Where files can come from, and what `files` and `git` do the same way.

use std::collections::{BTreeMap, BTreeSet};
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

/// The libraries that `cargo vendor` copied. It writes a list of checksums into each, beside
/// the `Cargo.toml`. Your own library beside them means that all of them count as yours.
pub fn copied_libraries<'a>(paths: impl Iterator<Item = &'a str>) -> BTreeSet<String> {
    // For each folder, the libraries in it, and whether each has a `Cargo.toml` and a list.
    let mut folders: BTreeMap<&str, BTreeMap<&str, (bool, bool)>> = BTreeMap::new();
    for path in paths {
        let Some((library, file)) = path.rsplit_once('/') else {
            continue;
        };
        if let Some((folder, _)) = library.rsplit_once('/')
            && matches!(file, "Cargo.toml" | ".cargo-checksum.json")
        {
            let libraries = folders.entry(folder).or_default();
            let (has_manifest, has_list) = libraries.entry(library).or_default();
            *has_manifest |= file == "Cargo.toml";
            *has_list |= file != "Cargo.toml";
        }
    }
    let copied = folders.into_values();
    let copied =
        copied.filter(|libraries| libraries.values().all(|&is_copy| is_copy == (true, true)));
    let copied = copied.flat_map(BTreeMap::into_keys);
    copied.map(str::to_owned).collect()
}

/// Whether a path is in one of these folders.
pub fn is_in(path: &str, folders: &BTreeSet<String>) -> bool {
    let mut around = path.match_indices('/').map(|(end, _)| &path[..end]);
    around.any(|folder| folders.contains(folder))
}

/// Anybody can write such a list of checksums, so what it leaves out is no secret. Gives one
/// problem for all libraries in a folder, because there can be hundreds.
pub fn left_out(copied: BTreeSet<String>) -> impl Iterator<Item = Problem> {
    let folders = copied.iter().filter_map(|library| library.rsplit_once('/'));
    let folders: BTreeSet<String> = folders.map(|(folder, _)| folder.to_owned()).collect();
    folders.into_iter().map(|path| Problem {
        path,
        what: "has copies of libraries from `cargo vendor`, which were skipped".to_owned(),
    })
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

    #[test]
    fn copies_of_libraries_are_known() {
        let copied = |paths: &[&str]| -> Vec<String> {
            let folders = copied_libraries(paths.iter().copied());
            folders.into_iter().collect()
        };
        let sqlx = ["vendor/sqlx/.cargo-checksum.json", "vendor/sqlx/Cargo.toml"];
        assert_eq!(copied(&sqlx), ["vendor/sqlx"]);
        assert_eq!(copied(&["vendor/sqlx/Cargo.toml"]), [""; 0]);
        // One of them is your own.
        assert_eq!(
            copied(&[&sqlx[..], &["vendor/mine/Cargo.toml"]].concat()),
            [""; 0]
        );
        // One file is not enough to hide the code in `src`.
        assert_eq!(copied(&["src/x/.cargo-checksum.json"]), [""; 0]);
        // Your own library is one folder deeper.
        assert_eq!(
            copied(&[&sqlx[..], &["vendor/group/mine/Cargo.toml"]].concat()),
            ["vendor/sqlx"]
        );
    }

    #[test]
    fn only_the_copies_are_skipped() {
        let paths = ["vendor/a/.cargo-checksum.json", "vendor/a/Cargo.toml"];
        let libraries = copied_libraries(paths.into_iter());
        assert!(is_in("vendor/a/src/lib.rs", &libraries));
        assert!(!is_in("vendor/mine/main.rs", &libraries));
        assert!(!is_in("vendor/group/mine/src/lib.rs", &libraries));
        assert!(!is_in("vendor/ab/src/lib.rs", &libraries));
        assert!(!is_in("src/vendor/a/lib.rs", &libraries));
        let problems: Vec<_> = left_out(libraries).map(|problem| problem.path).collect();
        assert_eq!(problems, ["vendor"]);
    }
}
