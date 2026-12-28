# Working on zeroday

| Folder | What it does |
|---|---|
| `crates/zeroday-ast` | The tree every language is turned into, and what each name in it means |
| `crates/zeroday-rust` | Turns Rust code into that tree |
| `crates/zeroday-flow` | Follows data through functions |
| `crates/zeroday-sdk` | What rules are written with |
| `crates/zeroday-triage` | Asks the AI model, and saves its answers |
| `crates/zeroday` | The program: finds files, runs rules, writes results |
| `crates/system-tests` | Runs the whole program on small repos, with a fake AI model |
| `zeroday` | What we decided about our own code, as rules |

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
