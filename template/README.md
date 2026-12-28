# Our zeroday rules

Rules for our own code, built on zeroday. Run them from the top of the repo:

```bash
cargo run --release --manifest-path zeroday/Cargo.toml -- scan . --out zeroday-out
```

## Add a rule

1. Copy `src/rules/no_exit.rs` and change it.
2. Add it to `src/rules/mod.rs`, and to the list in `src/main.rs`.
3. Test it with `cargo test --manifest-path zeroday/Cargo.toml`.

To see everything a rule can use:

```bash
cargo doc --open --manifest-path zeroday/Cargo.toml -p zeroday-sdk
```
