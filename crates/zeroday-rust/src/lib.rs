//! Reads Rust source code into the shared tree of `zeroday-ast`.

mod macros;
mod parser;
mod translate;

use zeroday_ast::Tree;

/// Reads a file. This works even when part of the code is broken.
/// [`Tree::unread`] lists the parts that could not be read.
pub fn read(text: String) -> Tree {
    translate::translate(text)
}

#[cfg(test)]
mod tests;
