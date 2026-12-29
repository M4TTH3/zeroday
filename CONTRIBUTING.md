# Working on zeroday

| Folder | What it does |
|---|---|
| `crates/zeroday-ast` | The tree every language is turned into, and what each name in it means |
| `crates/zeroday-rust` | Turns Rust code into that tree |
| `crates/zeroday-flow` | Follows data through functions |
| `crates/zeroday-scip` | Reads an index, such as one from rust-analyzer |
| `crates/zeroday-sdk` | What rules are written with |
| `crates/zeroday-triage` | Asks the AI model, and saves its answers |
| `crates/zeroday` | The program: finds files, runs rules, writes results |
| `crates/system-tests` | Runs the whole program on small repos, with a fake AI model |
| `zeroday` | What we decided about our own code, as rules |
| `bench` | Compares zeroday with other tools on real bugs |
| `template` | What people copy to write their own rules |
| `action.yml`, `action` | The GitHub Action |

With [Nix](https://nixos.org/download) and flakes, `nix develop` gives you Rust and a C compiler. With direnv, run `direnv allow` once instead. The tests in CI use the same shell, so `nix flake update` changes the version of Rust for both.

```bash
cargo test
```

This also scans zeroday with its own rules. If a decision in `zeroday/src/main.rs` is wrong, change it there.

Many system tests scan a small repo from `crates/system-tests/tests/fixtures`, where a note says what should be found on that line:

```rust,ignore
id.unwrap() // expect: unwrap
```

A missing issue fails the test, and so does one without a note. A `// route: sql-injection` marks the lines on the way to an issue. If you change the output on purpose, save a new copy and look at the diff:

```bash
UPDATE_SNAPSHOTS=1 cargo test output_format
```

The folder `real_bugs` has small versions of real bugs, from before and after their fix. If a large project shows a mistake in zeroday, write a small version of it there and work with that, because the project itself takes long to scan.

To teach zeroday a new library, add its functions to `crates/zeroday-flow/src/library.rs`.

To see how long following data takes, scan a large project with rules that follow far more than usual, one speed at a time:

```bash
RULES=busy-normal cargo run --release -p system-tests -- scan path/to/repo --out zeroday-out --no-triage
```

The others are `busy-fast` and `busy-precise`.

After a change to what the model gets to see, try the real one on 55 small examples. This needs a key and costs less than a cent:

```bash
RULES=jev-unwrap,jev-sql,jev-secret,jev-shell,jev-path cargo run -p system-tests -- check-questions
```

`cargo run -p zeroday -- check-questions` does the same for the built in rules.

To test the GitHub Action without GitHub, run this. It needs rustup and jq:

```bash
action/test.sh
```

## Release a new version

1. Change `version` in `Cargo.toml`, and the tag in `template/Cargo.toml` and in the docs. `cargo test` fails if you miss one.
2. Push to `main`, and wait until CI passes.
3. Tag that commit, for example with `v0.1.0-alpha.2`, and push the tag. People choose a version by its tag, so never move one.
