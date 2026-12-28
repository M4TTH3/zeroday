# Our zeroday rules

Rules for our own code, built on zeroday.

## Set it up once

1. Copy this folder into the top of your repo, with the name `zeroday`.
2. In `zeroday/Cargo.toml`, change the path to the `crates/zeroday` folder in your copy of zeroday.
3. Add `/zeroday-out/` to the `.gitignore` of your repo.
4. If your own `Cargo.toml` has `members = ["*"]`, add `exclude = ["zeroday"]` below it.

## Scan

From the top of the repo:

```bash
cargo run --release --manifest-path zeroday/Cargo.toml -- scan . --out zeroday-out
```

This runs the rules listed in `src/main.rs`, and scans the code of the rules too.

## Add a rule

If your team decided something about its code, such as "no recursion", add a `Decision` to the list in `src/main.rs`. The README of zeroday shows what it can check. For anything else:

1. Copy `src/rules/no_exit.rs` and change it.
2. Add it to `src/rules/mod.rs`, and to the list in `src/main.rs`.
3. Test it with `cargo test --manifest-path zeroday/Cargo.toml`.

To see everything a rule or a `Decision` can use:

```bash
cargo doc --open --manifest-path zeroday/Cargo.toml -p zeroday
```

An AI agent can do this for you with [these instructions](.claude/skills/write-zeroday-rule/SKILL.md). Read them too if you want to ask the AI model, or try a rule on a bug you fixed.
