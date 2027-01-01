# Our zeroday rules

Rules for our own code, built on zeroday.

## Set it up once

1. Copy this folder into the top of your repo, with the name `zeroday`.
2. Add `/zeroday-out/` to the `.gitignore` of your repo.
3. Give the long command a short name. Add this to `.cargo/config.toml` at the top of your repo, or create that file:

   ```toml
   [alias]
   zeroday = "run --release --manifest-path zeroday/Cargo.toml --"
   ```

4. Take the rules you do not want off the list in `zeroday/src/main.rs`. `rules::NoExit` is only an example. It reports every `std::process::exit` outside of your own `src/main.rs`. Keep its file `no_exit.rs`, because you can copy it for your own rules.
5. If your own `Cargo.toml` has `members = ["*"]`, add `".cargo"`, `"zeroday"` and `"zeroday-out"` to its `exclude`.

## Scan

From the top of the repo:

```bash
cargo zeroday scan . --out zeroday-out
```

The first time, cargo downloads zeroday and compiles it together with your rules.

An AI agent can go through the list with [these instructions](.claude/skills/judge-zeroday-issues/SKILL.md). It says which issues are real, how to fix them, and can write the comments for a pull request.

## Add a rule

An AI agent can do this for you with [these instructions](.claude/skills/write-zeroday-rule/SKILL.md). They also cover the AI model, and how to try a rule on a bug you fixed.

By hand, start with a `Decision` in `src/main.rs`, for something like "no recursion". The [guide](https://github.com/M4TTH3/zeroday/blob/main/docs/rules.md) shows what it can check. For anything else:

1. Copy `src/rules/no_exit.rs` and change it.
2. Add it to `src/rules/mod.rs`, and to the list in `src/main.rs`.
3. Test it with `cargo test --manifest-path zeroday/Cargo.toml`.

This shows everything a rule or a `Decision` can use:

```bash
cargo doc --open --manifest-path zeroday/Cargo.toml -p zeroday
```

## Add a library

zeroday knows common libraries such as sqlx and reqwest. If you use one that it does not know, or wrappers of your own around one, say once what its calls do. Then every rule knows. An AI agent can do this with [these instructions](.claude/skills/describe-a-library/SKILL.md), and `src/libraries/mod.rs` shows where it goes.

## When a rule is wrong

For one odd place, say why it is fine in a comment:

```rust
// zeroday: allow(unwrap) the router already checked this ID
cache.get(&id).unwrap()
```

In a pull request, the comment only counts after the merge.

If it happens again, make the rule better. An AI agent can do that with [these instructions](.claude/skills/improve-zeroday-rule/SKILL.md), and it uses your comments as examples.

## Scan every pull request

On GitHub, add this step after `actions/checkout`. The [CI page](https://github.com/M4TTH3/zeroday/blob/main/docs/ci.md) of zeroday has the whole file.

```yaml
- uses: M4TTH3/zeroday@v0.0.1
  with:
    rules: zeroday
    api-key: ${{ secrets.ZERODAY_API_KEY }}
```

## Get a newer zeroday

Change the tag in `zeroday/Cargo.toml`, and the one in your workflow. Then copy the folder `template/.claude/skills` of that version over yours, because its instructions fit one version. If you have no `zeroday/src/libraries` yet, copy `template/src/libraries` too, and start the program as `template/src/main.rs` does.
