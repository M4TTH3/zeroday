# zeroday

A static analysis tool for Rust. It reads your code without running it and writes one JSON file for each problem it finds.

Most tools like this either miss bugs or drown you in false alarms. The plan for zeroday is to split the job:

1. **Rules** look for anything suspicious. They are plain Rust code, and they may report too much.
2. **A cheap AI model** answers yes or no questions about each report and clears the false alarms. Answers are saved, so nothing is asked twice.

**Status:** early. Today it has one built in check, which finds calls to `unwrap()`. Your own rules, the AI step and following data through code come next, in that order.

## Try it

You need [Nix](https://nixos.org/download) with flakes turned on, or Rust 1.95 or newer with a C compiler. You also need git.

```bash
nix develop
```

```bash
cargo run --release -- scan path/to/repo --out zeroday-out
```

With direnv, run `direnv allow` once and the tools load by themselves.

## What you get

```
zeroday-out/
  manifest.json    the summary, with a list of all issues
  issues/          one file for each issue
```

An issue looks like this:

```json
{
  "id": "unwrap-8532686e68d7",
  "rule": "unwrap",
  "message": "unwrap crashes the program when there is no value",
  "path": "src/main.rs",
  "line": 9,
  "function": "Cache::show",
  "code": "self.get(id).unwrap()",
  "status": "open"
}
```

- **The ID stays the same** when code above the issue changes, because it does not depend on the line number.
- **Files that could not be fully read** are listed in the manifest under `problems`.
- **Each scan replaces the results of the last one.** Other files in the folder are left alone.

Every status can already appear in the counts, but only `open` is used so far:

| Status | Meaning |
|---|---|
| `open` | A problem |
| `needs_review` | Not sure, so somebody should look |
| `dismissed` | A false alarm |
| `untriaged` | The AI model was needed but did not answer |

## Which files are scanned

In a git repo, every `.rs` file git tracks and every new one it does not ignore. Elsewhere, every `.rs` file except those in hidden folders and build output. Links, files over 10 MB and nested git repos are skipped and listed under `problems`.

Calls inside macros, such as `println!("{}", x.unwrap())`, are not found yet.

## In CI

A scan with findings still passes. Use `--fail-on` to change that:

| Option | Fails on |
|---|---|
| `--fail-on open` | `open` and `untriaged` |
| `--fail-on needs_review` | The same, and `needs_review` |

The exit code is 0 for a pass, 1 for a fail and 2 if the scan could not finish.

## Working on zeroday

| Folder | What it does |
|---|---|
| `crates/zeroday` | The program: finds files, runs checks, writes results |
| `crates/zeroday-rust` | Reads Rust code into a tree |

```bash
cargo test
```

The system tests in `crates/zeroday/tests` matter most. They run the real program on small example repos. A note in the example code says what should be found on that line:

```rust
id.unwrap() // expect: unwrap
```

A missing finding fails the test, and so does one without a note. If you change the output format on purpose, save a new copy and check the diff:

```bash
UPDATE_SNAPSHOTS=1 cargo test output_format
```
