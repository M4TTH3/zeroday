# Our zeroday rules

Rules for our own code, built on zeroday.

## Set it up once

1. Copy this folder into the top of your repo, with the name `zeroday`.
2. In `zeroday/Cargo.toml`, change the path to where your copy of zeroday is.
3. Add `/zeroday-out/` to the `.gitignore` of your repo.
4. If your own `Cargo.toml` has `members = ["*"]`, add `exclude = ["zeroday"]` below it.

## Scan

From the top of the repo:

```bash
cargo run --release --manifest-path zeroday/Cargo.toml -- scan . --out zeroday-out
```

This scans the code of these rules too.

## Add a rule

1. Copy `src/rules/no_exit.rs` and change it.
2. Add it to `src/rules/mod.rs`, and to the list in `src/main.rs`.
3. Test it with `cargo test --manifest-path zeroday/Cargo.toml`.

To see everything a rule can use:

```bash
cargo doc --open --manifest-path zeroday/Cargo.toml -p zeroday-sdk
```

An AI agent can do this for you. Its instructions are in [.claude/skills/write-zeroday-rule/SKILL.md](.claude/skills/write-zeroday-rule/SKILL.md). They are worth reading for people too, since they cover questions for the AI model and how to try a rule on a bug you fixed.
