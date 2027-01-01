//! System tests. Each one runs the whole program on a small repo.
#![cfg(unix)]

mod built_in;
mod compare;
mod exit_code;
mod fake_jev;
mod files;
mod fix;
mod helpers;
mod hidden;
mod hostile;
mod ids;
mod ignore;
mod index;
mod inner;
mod libraries;
mod outline;
mod output;
mod questions;
mod real_bugs;
mod rules;
mod support;
mod taint;
mod template;
mod triage;
mod unlikely;
mod web;

/// A file with one issue.
const ONE_UNWRAP: &str = "fn first(x: Option<u8>) -> u8 {\n    x.unwrap()\n}\n";
