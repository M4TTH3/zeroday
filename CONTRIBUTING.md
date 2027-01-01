# Working on zeroday

With [Nix](https://nixos.org/download) and flakes, `nix develop` gives you Rust and a C compiler. With direnv, run `direnv allow` once instead. CI uses the same shell, so `nix flake update` changes the version of Rust for both.

```bash
cargo test
```

This also scans zeroday with its own rules. If a decision in `zeroday/src/main.rs` is wrong, change it there.

| Folder | What it does |
|---|---|
| `crates/zeroday-ast` | The tree and the core steps that every language is turned into, and what each name means |
| `crates/zeroday-rust` | Turns Rust code into that tree, and then into core steps |
| `crates/zeroday-flow` | Follows data through functions |
| `crates/zeroday-libraries` | What the calls of well known libraries do, one file for each. What you can say about a call is in the trait `Facts` in `crates/zeroday-ast/src/libraries.rs`. `src/rust/web` finds the functions that a web server calls |
| `crates/zeroday-scip` | Reads an index, such as one from rust-analyzer |
| `crates/zeroday-sdk` | What rules are written with |
| `crates/zeroday-triage` | Asks the AI model, and saves its answers |
| `crates/zeroday` | The program: finds files, runs rules, writes results |
| `crates/system-tests` | Runs the whole program on small repos, with a fake AI model |
| `zeroday` | What we decided about our own code, as rules |
| `bench` | Compares zeroday with other tools on real bugs, and two versions of zeroday with each other |
| `template` | What people copy to write their own rules |
| `action.yml`, `action` | The GitHub Action |

## Tests

Many system tests scan a small repo from `crates/system-tests/tests/fixtures`, where a note says what should be found on that line. A missing issue fails the test, and so does one without a note:

```rust,ignore
id.unwrap() // expect: unwrap
```

A `// route: sql-injection` marks the lines on the way to an issue.

If a large project shows a mistake in zeroday, write a small version of it in the folder `real_bugs` and work with that. A scan of the project itself takes long.

Some changes need more than `cargo test`:

```bash
# You changed the output on purpose. Look at the diff after this.
UPDATE_SNAPSHOTS=1 cargo test format

# The GitHub Action, without GitHub. This needs rustup and jq.
action/test.sh

# What the model gets to see. This asks the real one about 55 small examples,
# so it needs a key. It costs less than a cent.
RULES=jev-unwrap,jev-sql,jev-secret,jev-shell,jev-path cargo run -p system-tests -- check-questions

# The questions of the built in rules. This needs a key too.
cargo run -p zeroday -- check-questions

# You changed how zeroday reads code, but no result should change. This compares a copy of
# the program from before your change with the new one, on 77 projects. See bench/README.md.
bench/same.sh old/zeroday target/release/zeroday

# How long following data takes. Use a large project, and also try
# busy-fast and busy-precise. They follow far more than usual.
RULES=busy-normal cargo run --release -p system-tests -- scan path/to/repo --out zeroday-out --no-triage
```

## Release a new version

1. Change `version` in `Cargo.toml`, and the tag in `template/Cargo.toml` and in the docs. `cargo test` fails if you miss one.
2. Add new built in rules to `template/src/main.rs`, and to the README under "Try it". They have to wait for the tag, because both use the last release.
3. Push to `main`, and wait until CI passes.
4. Tag that commit, for example with `v0.0.2`, and push the tag. People choose a version by its tag, so never move one.
