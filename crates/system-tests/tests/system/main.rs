//! System tests. Each one runs the whole program on a small repo.
#![cfg(unix)]

mod exit_code;
mod files;
mod hostile;
mod ids;
mod output;
mod rules;
mod support;
mod template;

/// A file with one issue.
const ONE_UNWRAP: &str = "fn first(x: Option<u8>) -> u8 {\n    x.unwrap()\n}\n";
