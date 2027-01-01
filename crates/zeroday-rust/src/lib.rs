//! Reads Rust source code into the shared tree of `zeroday-ast`.

mod clock;
mod condition;
mod macro_types;
mod macros;
mod parser;
mod plain;
mod select;
mod steps;
mod symbols;
mod translate;

use std::time::Duration;

pub use clock::thread_time;
pub use symbols::{Method, MethodOf, is_operator, plain_name};
use zeroday_ast::Tree;
use zeroday_ast::steps::Language;

/// The part that knows how Rust code is turned into core steps.
pub fn language() -> &'static dyn Language {
    &steps::Rust
}

/// Reads a file. This works even when part of the code is broken.
/// [`Tree::unread`] lists the parts that could not be read.
pub fn read(text: String) -> Tree {
    let limit = usual_limit(text.len());
    read_with_limit(text, limit)
}

/// How long reading a file with this many letters may take. Real ones need at most 4 seconds
/// for a million letters.
pub fn usual_limit(length: usize) -> Duration {
    Duration::from_secs(10) + Duration::from_micros(20) * u32::try_from(length).unwrap_or(u32::MAX)
}

/// Like [`read`], with another limit. That is the time on a processor, see [`thread_time`], so
/// what else the computer does makes no difference.
pub fn read_with_limit(text: String, limit: Duration) -> Tree {
    translate::translate(text, limit)
}

#[cfg(test)]
mod tests;
