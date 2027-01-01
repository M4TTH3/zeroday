//! A client like any other, with rules made for testing.
//!
//! `RULES=no-recursion,unwrap` picks which ones to run, and `LIBRARIES=billing` which library files
//! they know.

mod libraries;
mod rules;
mod shop;
mod snippets;

use std::process::ExitCode;

fn main() -> ExitCode {
    let wanted = std::env::var("RULES").expect("RULES says which rules to run");
    let mut picked = Vec::new();
    for id in wanted.split(',') {
        let all = rules::all().into_iter().chain(shop::all());
        let all = all.chain(bench_rules::all()).chain(bench_rules::team());
        let rule = all.into_iter().find(|rule| rule.id() == id);
        picked.push(rule.unwrap_or_else(|| panic!("there is no rule called {id}")));
    }
    let wanted = std::env::var("LIBRARIES").unwrap_or_default();
    let files = wanted.split(',').filter(|name| !name.is_empty());
    let files = files.map(|name| {
        let file = libraries::all().into_iter().find(|file| file.name == name);
        file.unwrap_or_else(|| panic!("there is no library file called {name}"))
    });
    zeroday::run_with(picked, files)
}
