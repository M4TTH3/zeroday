//! Reads Rust source code into the shared tree of `zeroday-ast`.

mod macros;
mod parser;
mod select;
mod symbols;
mod translate;

use std::time::Duration;

pub use symbols::{Method, MethodOf, is_operator, plain_name};
use zeroday_ast::Tree;

/// Reads a file. This works even when part of the code is broken.
/// [`Tree::unread`] lists the parts that could not be read.
pub fn read(text: String) -> Tree {
    // Real files need less than a second.
    read_with_limit(text, Duration::from_secs(10))
}

/// Like [`read`], with another limit for how long parsing may take.
pub fn read_with_limit(text: String, limit: Duration) -> Tree {
    translate::translate(text, limit)
}

#[cfg(test)]
mod tests;
