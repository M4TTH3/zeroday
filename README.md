# zeroday

A static analysis tool for Rust. It reads your code without running it and writes one JSON file for each issue it finds.

Most tools like this either miss bugs or drown you in false alarms. zeroday splits the job in two:

1. **Rules** look for anything suspicious. They are plain Rust code, and they may report too much.
2. **A cheap AI model** clears false alarms. A rule can ask it a yes or no question about what it found.

**Status:** early, but it works. You can scan with the built in rules or write your own.

## Try it

You need git, Rust 1.95 or newer, and a C compiler. With [Nix](https://nixos.org/download) and flakes, `nix develop` gives you Rust and the compiler. With direnv, run `direnv allow` once instead.

```bash
cargo install --path crates/zeroday
```

```bash
zeroday scan path/to/repo --out zeroday-out
```

This runs the built in rules:

| Rule | Reports |
|---|---|
| `sql-injection` | Text from a web request that becomes part of a SQL command |
| `path-traversal` | A file whose path comes from a web request |
| `command-injection` | Text from a web request that ends up in a command |
| `unwrap` | Every `unwrap()`, as an example of a simple rule |

The first three know web frameworks such as axum, actix-web and rocket, and databases such as sqlx, diesel and rusqlite.

## Write your own rules

Copy the [template](template) into your repo as a folder called `zeroday` and follow its README. Your rules are compiled into your own copy of the scanner.

A rule is a small Rust type. This one says that only `src/payments` may use Stripe:

```rust
use zeroday::sdk::{Findings, Plugin, ProjectCx};

struct StripeInPayments;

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

A rule can look at calls, imports, names, types, recursion, and plain text in any file. `cargo doc --open -p zeroday-sdk` shows everything.

## Follow data

A rule can follow data from where it comes in to where it does harm, through all functions of the project:

```rust
use zeroday::sdk::{Findings, ProjectCx, Taint, call, parse_to_number, web_request_params};

fn check_project(cx: &ProjectCx, out: &mut Findings) {
    let sql = Taint::new()
        .source(web_request_params())
        .sink(call("sqlx::query").arg(0))
        .cleaned_by(parse_to_number());
    for route in cx.taint(sql) {
        out.report(route.sink(), "text from a request becomes part of a SQL command")
            .route(&route);
    }
}
```

The issue then lists each step on the way. If data goes into a function that zeroday cannot read, it guesses that the data comes out again, and the step says so.

This finds more than there is, on purpose. It does not see that a check makes a value safe, which is a good question for the AI model. A rule can also describe its own functions, with `.cleaned_by(call("crate::escape"))` or `.trusted_check("crate::is_allowed")`. A wrong description hides bugs, so the manifest lists them, and `scan --strict` ignores them.

## Ask the AI model

Some false alarms need judgment. A rule can add a question to what it reports:

```rust,ignore
out.report(call, "unwrap can crash while serving a request")
    .dismiss_if_yes("guarded", "Does `function` make sure that the value in `matched` is present?");
```

The model is [Jev](https://docs.typesafe.ai), reached through [OpenRouter](https://openrouter.ai). To use it, set a key:

```bash
export ZERODAY_API_KEY=...
```

It answers with a number from 0 for no to 1 for yes. At 0.8 or more the issue above is dismissed, and at 0.3 or less it stays open. Anything between needs a review. A rule can set its own limits, but it can never dismiss below 0.7.

A bad question could hide a real bug, so a new rule is **on trial** and cannot dismiss anything. To trust it, give it examples of real bugs and safe code, try them with `check-questions`, and return `Trust::Trusted` from `trust`. The [rule guide](template/.claude/skills/write-zeroday-rule/SKILL.md) shows how.

**What is sent:** the question, the reported code, the function around it and the constants it uses, without comments. If the issue has a route, it is every function on the way. Outside of functions it is the whole item, such as an `impl` block. For plain text, it is the 20 lines above and below. Text that looks like a password or key is replaced first, in the results too. Nothing is sent with `--no-triage`, without a key, or for rules without questions.

Answers are saved in `~/.cache/zeroday` until nobody used them for 30 days. A question is only asked again if the question, the model or the code changes. Comments and formatting do not count.

`ZERODAY_MODEL` picks another version of the model, and `ZERODAY_API_URL` another address. The limits above were tested with `typesafe/jev-1.16`.

## What you get

```text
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

- `id` comes from the rule, the file, the function name, the reported code, and the function where the route starts. It stays the same when the code moves in its file, and when only comments or formatting change.
- `function` starts with the `mod`, `impl` or trait around it. It is only empty at the top level of a file.
- `why`, `route` and `answers` are left out if they are empty. They hold the reason for the rule, the steps that lead to the issue, and what the model said.

| Status | Meaning |
|---|---|
| `open` | Should be fixed |
| `untriaged` | The rule has a question, but nobody answered it, or the code was too long to send. Treat it as open |
| `needs_review` | Somebody should look. The model was not sure, or a rule on trial would have dismissed it |
| `dismissed` | A false alarm |

## What is scanned

In a git repo, every `.rs` file that git tracks, and new ones it does not ignore. Elsewhere, every `.rs` file outside of hidden folders and build output.

- **Test code**, which includes the folders `tests`, `benches` and `examples`, is read, but issues in it are dropped unless a rule asks for them. The manifest counts them as `skipped_in_tests`.
- **Macros** such as `println!("{}", x.unwrap())` are read too, if what is inside looks like normal Rust.
- **Anything that was not fully read** is listed in the manifest under `problems`. This includes broken code, links, files over 5 MB and git repos inside the repo.

## In CI

With your own rules, run this from the top of your repo:

```bash
cargo run --release --manifest-path zeroday/Cargo.toml -- scan . --out zeroday-out --fail-on open
```

CI needs a copy of zeroday at the path in `zeroday/Cargo.toml`, and `ZERODAY_API_KEY`. Without the key, issues with a question are `untriaged`, and `--fail-on open` fails on them.

| Exit code | Meaning |
|---|---|
| 0 | Passed. Without `--fail-on`, issues do not fail a scan |
| 1 | `--fail-on` found something |
| 2 | An error, such as a rule that crashed. Do not trust the results |

`--fail-on open` also counts `untriaged`, and `--fail-on needs_review` counts all three. Code that could not be read does not fail a scan, so look at `problems` if you scan code you do not trust.

## Working on zeroday

| Folder | What it does |
|---|---|
| `crates/zeroday-ast` | The tree every language is turned into, and what each name in it means |
| `crates/zeroday-rust` | Turns Rust code into that tree |
| `crates/zeroday-flow` | Follows data through functions |
| `crates/zeroday-sdk` | What rules are written with |
| `crates/zeroday-triage` | Asks the AI model, and saves its answers |
| `crates/zeroday` | The program: finds files, runs rules, writes results |
| `crates/system-tests` | Runs the whole program on small repos, with a fake AI model |

```bash
cargo test
```

Many system tests scan a small repo from `crates/system-tests/tests/fixtures`, where a note says what should be found on that line:

```rust,ignore
id.unwrap() // expect: unwrap
```

A missing issue fails the test, and so does one without a note. A `// route: sql-injection` marks the lines on the way to an issue. If you change the output on purpose, save a new copy and look at the diff:

```bash
UPDATE_SNAPSHOTS=1 cargo test output_format
```

After a change to what the model gets to see, try the real one on 55 small examples. This needs a key and costs less than a cent:

```bash
RULES=jev-unwrap,jev-sql,jev-secret,jev-shell,jev-path cargo run -p system-tests -- check-questions
```

`cargo run -p zeroday -- check-questions` does the same for the built in rules.
