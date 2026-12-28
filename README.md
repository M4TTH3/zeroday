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
| `command-injection` | Text from a web request in a command that the server runs |
| `unwrap` | Every `unwrap()`, as an example of a simple rule |

The first three know web frameworks such as axum, actix-web and rocket, and database libraries such as sqlx, diesel and rusqlite.

They also ask an AI model which findings are false alarms. Without a [key](#ask-the-ai-model), most of their issues are `untriaged`. With one, they become `open` or `needs_review`. These rules are new, so the model cannot dismiss anything for them yet.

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

- `id` stays the same when the code moves in its file, and when only comments or formatting change. It changes with the rule, the file, the function name, the reported code, or the calls that lead to it.
- `function` starts with the `mod`, `impl` or trait around it. It is only empty at the top level of a file.
- `why`, `route` and `answers` are left out if they are empty. They hold the reason for the rule, the steps that lead to the issue, and what the model said. A step has a `path`, `line` and `code`, and sometimes a `note`, for example if zeroday had to guess.

| Status | Meaning |
|---|---|
| `open` | Should be fixed |
| `untriaged` | The rule has a question, but nobody answered it, or the code was too long to send. Treat it as open |
| `needs_review` | Somebody should look. The model was not sure, or it may not dismiss this. That is so for a rule on trial, and if data can also get there in ways the model did not see |
| `dismissed` | A false alarm |

## What is scanned

In a git repo, every `.rs` file that git tracks, and new ones it does not ignore. Elsewhere, every `.rs` file outside of hidden folders and build output.

- **Test code**, which includes the folders `tests`, `benches` and `examples`, is read, but issues in it are dropped unless a rule asks for them. The manifest counts them as `skipped_in_tests`.
- **Macros** such as `println!("{}", x.unwrap())` are read too, if what is inside looks like normal Rust.
- **Anything that was not fully read** is listed in the manifest under `problems`. This includes broken code, symbolic links, files over 5 MB, git repos inside the repo, and functions that are too large to follow data through.

## What leaves your machine

Nothing, unless you set a key. Then this goes to OpenRouter for each issue with a question:

- the question and the reported code
- the function around it and the constants it uses, without comments. If the issue has a route, every function it shows
- outside of functions the whole item, such as an `impl` block. For plain text, the 20 lines above and below

Text that looks like a password or key is replaced first, in the results too. With `scan --no-triage` nothing is sent. `check-rule` and `check-questions` ask the model too.

## Write your own rules

Copy the [template](template) into your repo as a folder called `zeroday` and follow its README. Your rules are compiled into your own copy of the scanner. The list in its `src/main.rs` says which rules run, and you can remove the built in ones there.

### Check what your team decided

Many rules need no code of their own. Add a `Decision` to the list, with a name and what people should do instead:

```rust,no_run
use zeroday::plugins;
use zeroday::rules::{Decision, SqlInjection, Syntax};

fn main() -> std::process::ExitCode {
    zeroday::run(plugins![
        SqlInjection,
        Decision::new("no-database-in-handlers", "call a service instead")
            .no_use("sqlx")
            .no_use("crate::db")
            .in_files("src/handlers"),
        Decision::new("one-place-for-settings", "read settings in src/config")
            .no_call("std::env::var")
            .except_in("src/config"),
        Decision::new("simple-loops", "use a for loop, which has an end")
            .no_recursion()
            .no_syntax(Syntax::Loop)
            .no_syntax(Syntax::While),
    ])
}
```

| What you decided | How to check it |
|---|---|
| A library or module that some code may not use | `no_use("sqlx")`, or `no_use("crate::db")` for your own |
| Which module may use which | `layers`, from top to bottom. None may use one above it. With `strict_layers`, only the one right below |
| No recursion, `while`, `unsafe` and so on | `no_recursion`, `no_syntax` |
| Functions, methods or macros nobody should call | `no_call("println!")` |
| A function everybody has to call | `must_call("check_permission")` |
| How things are named, and how long functions are | `type_names("Handler$")`, `function_names`, `max_function_lines` |
| Text that should not be in some files | `no_text("DROP TABLE")` |

`in_files("src/handlers")` and `except_in` say which files count. `why` links to the reason, and `with_tests` also checks test code.

If a folder, a layer or a name that starts with `crate::` does not exist, the scan still passes, but the manifest says so under `problems`. A typo in the name of a library is not noticed.

The decisions about the code of zeroday itself are in [zeroday/src/main.rs](zeroday/src/main.rs).

### Write a rule in Rust

For anything else, a rule is a small Rust type. In this one, only functions that delete something have to check the permission:

```rust
use zeroday::sdk::{FileCx, Findings, Plugin};

struct DeleteNeedsPermission;

impl Plugin for DeleteNeedsPermission {
    fn id(&self) -> &'static str {
        "delete-needs-permission"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        for function in cx.functions() {
            let deletes = function.name().starts_with("delete_");
            if deletes && !cx.project().reaches(function, "check_permission") {
                out.report(function, "check the permission before you delete something");
            }
        }
    }
}
```

A rule can look at calls, imports, names, types, recursion, and plain text in any file. To see everything, also for a `Decision`:

```bash
cargo doc --open --manifest-path zeroday/Cargo.toml -p zeroday
```

### Follow data

A rule can follow data from where it comes in to where it does harm, through all functions of the project:

```rust
use zeroday::sdk::{Findings, ProjectCx, Taint, call, parse_to_number, web_request_params};

fn check_project(cx: &ProjectCx, out: &mut Findings) {
    let sql = Taint::new()
        .source(web_request_params())
        .sink(call("sqlx::query").arg(0))
        .cleaned_by(parse_to_number());
    for route in cx.taint(sql) {
        out.report_route(&route, "text from a request becomes part of a SQL command");
    }
}
```

The issue then lists each step on the way. If data goes into a function that zeroday cannot read, it guesses that the data comes out again, and the step says so.

It reports too much on purpose. For example, it does not notice when a check makes a value safe. That is a good question for the AI model.

It still misses data that goes through a `static`, the text of an error, or a function that is stored in a table. If nobody wrote down the type a method is called on, it looks into every method with that name, unless the value clearly comes from another package. With more than 16 of them it looks into none, and `problems` says so.

You can also say what your own functions do, with `.cleaned_by(call("crate::escape"))` or `.trusted_check("crate::is_allowed")`. If that is wrong, it hides bugs. So the manifest lists these settings, and `scan --strict` ignores them.

### Ask the AI model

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

Answers are saved in `~/.cache/zeroday`, and deleted after 30 days without use. A question is only asked again if the question, the model or the code changes. Comments and formatting do not count.

`ZERODAY_MODEL` picks another version of the model, and `ZERODAY_API_URL` another address. The limits above were tested with `typesafe/jev-1.16`.

## In CI

With your own rules, run this from the top of your repo:

```bash
cargo run --release --manifest-path zeroday/Cargo.toml -- scan . --out zeroday-out --fail-on open
```

CI needs a copy of zeroday at the path in `zeroday/Cargo.toml`. If your rules ask the AI model, it also needs `ZERODAY_API_KEY`. Without it, those issues are `untriaged`, and `--fail-on open` fails on them. A `Decision` never asks.

With only the built in rules, `zeroday scan . --out zeroday-out --fail-on open` is enough. It also fails on every `unwrap()`.

| Exit code | Meaning |
|---|---|
| 0 | Passed. Without `--fail-on`, issues do not fail a scan |
| 1 | `--fail-on` found something |
| 2 | An error, such as a rule that crashed. Do not trust the results |

`--fail-on open` also counts `untriaged`, and `--fail-on needs_review` counts all three. Code that could not be read does not fail a scan, so look at `problems` if you scan code you do not trust.

## Working on zeroday

See [CONTRIBUTING.md](CONTRIBUTING.md) for how the code is laid out and tested.
