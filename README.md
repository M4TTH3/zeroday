# zeroday

A static analysis tool for Rust. It reads your code without running it and writes one JSON file for each issue it finds.

Most tools like this either miss bugs or drown you in false alarms. zeroday splits the job:

1. **Rules** look for anything suspicious. They are plain Rust code, and they may report too much.
2. **A cheap AI model** answers yes or no questions about each issue and clears the false alarms. Answers are saved, so nothing is asked twice.

**Status:** early. Rules work, and you can write your own. The AI step comes next, and then following data through code.

## Try it

You need git, Rust 1.95 or newer, and a C compiler. With [Nix](https://nixos.org/download) and flakes, `nix develop` gives you all three. With direnv, run `direnv allow` once instead.

```bash
cargo install --path crates/zeroday
```

```bash
zeroday scan path/to/repo --out zeroday-out
```

This runs the one built in rule, which reports `unwrap()`. It is mostly useful as an example.

## Write your own rules

A rule is a small Rust type. This one says that only `src/payments` may use Stripe:

```rust
impl Plugin for StripeInPayments {
    fn id(&self) -> &'static str {
        "stripe-in-payments"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        for usage in cx.uses_of("stripe") {
            if !usage.file().starts_with("src/payments") {
                out.report(usage, "only payments may use Stripe");
            }
        }
    }
}
```

To start, copy the [template](template) into your repo as a folder called `zeroday` and follow its README. Your rules are compiled into your own copy of the scanner.

A rule can look at calls, imports, names, types, recursion, and plain text in any file. `cargo doc --open -p zeroday-sdk` shows everything.

## What you get

```
zeroday-out/
  manifest.json    the summary, with a list of all issues
  issues/          one file for each issue
```

An issue looks like this:

```json
{
  "id": "unwrap-8532686e68d7d37f9cf8d29e39d283bf",
  "rule": "unwrap",
  "message": "unwrap panics if the value is None or Err",
  "path": "src/main.rs",
  "line": 9,
  "function": "Cache::show",
  "code": "self.get(id).unwrap()",
  "status": "open"
}
```

- `id` stays the same when the code around the issue changes. It changes when the reported code, its function or its file does.
- `function` is the function around the code, with its type and modules. It is empty at the top of a file.
- `why` and `route` are only there if the rule gives them. They hold the reason for the rule, and the calls that lead to the issue.

| Status | Meaning |
|---|---|
| `open` | Should be fixed |
| `untriaged` | There is a question about it that nobody answered yet |
| `needs_review` | The AI model was not sure, so somebody should look |
| `dismissed` | A false alarm |

The last two only appear once the AI step is built.

## What is scanned

In a git repo, every `.rs` file that git tracks, and new ones it does not ignore. Elsewhere, every `.rs` file outside of hidden folders and build output.

- **Test code** is read, but issues in it are dropped unless a rule asks for them. The manifest counts them as `skipped_in_tests`.
- **Macros** such as `println!("{}", x.unwrap())` are read too, if what is inside looks like normal Rust.
- **Anything that was not fully read** is listed in the manifest under `problems`. This includes broken code, links, files over 5 MB and git repos inside the repo.

## In CI

```bash
zeroday scan . --out /tmp/zeroday-out --fail-on open
```

| Exit code | Meaning |
|---|---|
| 0 | Passed. Without `--fail-on`, issues do not fail a scan |
| 1 | `--fail-on` found something |
| 2 | An error, such as a rule that crashed. Do not trust the results |

`--fail-on open` also counts `untriaged`, and `--fail-on needs_review` counts all three. `problems` never fail a scan, so look at them if you scan code you do not trust.

## Working on zeroday

| Folder | What it does |
|---|---|
| `crates/zeroday-ast` | The tree every language is turned into, and what each name in it means |
| `crates/zeroday-rust` | Turns Rust code into that tree |
| `crates/zeroday-sdk` | What rules are written with |
| `crates/zeroday` | The program: finds files, runs rules, writes results |
| `crates/system-tests` | Runs the whole program on small repos |

```bash
cargo test
```

The system tests matter most. Each has a small repo in `crates/system-tests/tests/fixtures`, where a note says what should be found on that line:

```rust
id.unwrap() // expect: unwrap
```

A missing issue fails the test, and so does one without a note. If you change the output on purpose, save a new copy and look at the diff:

```bash
UPDATE_SNAPSHOTS=1 cargo test output_format
```
