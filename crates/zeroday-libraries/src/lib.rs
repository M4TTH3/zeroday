//! What the calls of well known libraries do, one file for each library. Libraries with the same
//! functions share a file.
//!
//! Everything that does something dangerous was compared with the Rust models of [CodeQL][1],
//! which are free to use under the MIT licence.
//!
//! [1]: https://github.com/github/codeql/tree/main/rust/ql/lib/codeql/rust/frameworks

mod rust;

use std::sync::{Arc, LazyLock};

use zeroday_ast::Libraries;

pub use rust::all as rust;

/// All of them, put together once.
pub fn known() -> Arc<Libraries> {
    static KNOWN: LazyLock<Arc<Libraries>> = LazyLock::new(|| Arc::new(Libraries::new(rust())));
    KNOWN.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An entry with a mistake does nothing, and no scan says so.
    #[test]
    fn our_files_have_no_mistakes() {
        assert!(known().problems().is_empty(), "{:#?}", known().problems());
    }
}
