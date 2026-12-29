# What a scan gives you

This page fits the code next to it. For the last release, read [the docs of `v0.1.0-alpha.1`](https://github.com/M4TTH3/zeroday/tree/v0.1.0-alpha.1/docs).

```bash
cargo zeroday scan . --out zeroday-out
```

`cargo zeroday` is the short name from the [template](../template/README.md). If you installed the program, write `zeroday`.

```text
zeroday-out/
  manifest.json    the summary, with a list of all issues
  issues/          one file for each issue
  zeroday.sarif    all issues in one file, for GitHub and for editors
```

Zeroday never fixes anything by itself. It reports, and you or your AI agent decide what to change.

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

- `id` stays the same when the code moves in its file, and when only comments or formatting change. It changes with the rule, the file, the function name, the reported code, or the calls that lead to it. For a circle, every function or module in it counts.
- `function` starts with the `mod`, `impl` or trait around it. It is only empty at the top level of a file.
- `why`, `route`, `answers` and `helpers` are left out if they are empty. They hold the reason for the rule, the steps that lead to the issue, what the model said, and which other code mattered. A step has a `path`, `line` and `code`, and sometimes a `note`, for example if zeroday had to guess.

| Status | Meaning |
|---|---|
| `open` | Should be fixed |
| `untriaged` | The rule has a question, but nobody could answer it. The code was too long to send, for example, or a function that matters is [missing](#code-that-matters-for-the-answer). Treat it as open |
| `needs_review` | Somebody should look. The model was not sure, or it thinks that this is a false alarm but may not dismiss it. That happens if the rule is on trial, or if data can also get there in ways the model did not see |
| `dismissed` | A false alarm |
| `ignored` | A comment in the code says why this is fine. The reason is in `comment` |

`zeroday.sarif` has everything but the last two, up to the 25,000 issues that GitHub accepts.

## Code that matters for the answer

A function called `is_safe` can be wrong. So zeroday also asks about each function, macro and type of your project that the code uses. Does it check or change a value in the reported code, or check who is allowed to run it? If so, it matters, and the model answers again with its code. That takes four requests at most, and the strictest answer counts. `helpers` lists what mattered:

```json
"answers": { "stays_inside": 0.42 },
"helpers": [{ "name": "is_safe", "path": "src/names.rs", "line": 3, "matters": 0.88 }]
```

- `matters` is how sure the model is of that, from 0 to 1. A function or macro counts above 0.3, and a type from 0.5. It is left out if zeroday did not ask.
- `path` and `line` are left out if there is more than one with that name, or if zeroday cannot find its code.
- `missing` says why the model could not see all of its code. The issue is then `untriaged`, or `open` if an answer already said so.

| `missing` | Reason |
|---|---|
| `too_many` | More than 16 functions have this name, and zeroday does not know which one is meant. [An index](#fewer-guesses-with-rust-analyzer) can help |
| `no_code` | A macro or a library makes it, or could make another one with this name. Or it is a function in a field or parameter, and zeroday does not see where it comes from |
| `too_much` | There was no room left, the model already answered four times, or more than 16 functions pass in a function that matters. The code that is added can have 12,000 characters in all. In each request, zeroday asks about 100 names at most, with up to 64 characters each |

If you know that a function is right, you can [tell a rule that follows data about it](rules.md#follow-data), or [ignore the issue](#ignore-one-issue) with a comment.

## What a scan costs

Every scan says how much it read, how long that took, and what the AI model cost:

```text
Scanned 105 files with 24509 lines in 5.6 s, wrote 167 issues to zeroday-out
  115 open
  22 needs_review
  30 untriaged
Requests to the AI model: 128 sent for $0.0133, 0 already answered
```

Answers are saved, so the next scan only asks about code that changed. The manifest has these numbers too, except the time. `tokens` is how much text the model read and wrote. It is left out if the service does not say.

## Fewer guesses, with rust-analyzer

Rust code often does not say which type something has. For `x.send()`, zeroday then looks into every `send` that `x` could mean, and some of those are wrong. rust-analyzer knows all types, and can write them into a file, a SCIP index:

```bash
rust-analyzer scip . --output index.scip
cargo zeroday scan . --out zeroday-out --index index.scip
```

You do not need this, but it removes false alarms that come from a wrong guess. It also finds bugs behind a method name that is too common to guess. If you do not have the program, `rustup component add rust-analyzer` gets it. Make the index in the folder that you scan, and add `index.scip` to your `.gitignore`.

If a file is newer than the index, or is gone, the scan stops with an error. So make a new one after each change, also of a `Cargo.toml`. That takes a few seconds for a small project, and minutes for a large one. The manifest says under `index` how many files and methods it explains.

An index only replaces guesses. If your code says which type something has, or if the index has no answer, the scan does the same as without one.

**An index only knows one way to compile your code.** Normally that is the one for your computer, with the default features and with test code. Zeroday keeps guessing where it can see that a feature or a system decides which type a value has, but it does not see every case, and then the index hides a bug. So if you build your code in several ways, make an index for each, and pass all of them, as in `--index default.scip --index all.scip`. The settings come from a file such as `scip.json`, which you pass to rust-analyzer with `--config-path scip.json`. This one turns on all features and leaves out test code. For another system, add `"target": "x86_64-pc-windows-msvc"` to `cargo`:

```json
{ "cargo": { "features": "all" }, "cfg": { "setTest": false } }
```

Three more things to know:

- rust-analyzer runs the build scripts and macros of a project, which zeroday never does. Only use it on code that you trust, and not on a pull request from a stranger.
- Only use an index that you made. One that comes with the code can hide bugs. That is also why `--strict` does not accept one.
- With `--new-since`, the earlier commit is scanned without the index. So an old bug that only the index finds counts as new, and a new one can count as old if zeroday guessed it before.

## Many issues, one cause

One place can lead to hundreds of issues, for example a function that every query goes through. Zeroday finds places that at least three issues of a rule have on their routes, and prints the largest groups:

```text
237 sql-injection issues go through src/server.rs:190
```

Data can often get from one place to another in many ways, and each one is an issue. If a rule finds more than 1,000, it only shows the shortest ones, so one more way can make the list much shorter. There is always at least one for each two places, so with many of those there can be more than 1,000. The last one between two places has a note that says how many are left out, and `problems` has the total. `--new-since` and `--approved-in` still look at all of them.

The manifest lists groups under `groups`, with the last step that all of them share and their IDs. Look there first. If you make the data safe at that step, most of them are gone. Some can stay, if data also gets there another way. An issue is in one group at most, and those that are `dismissed` or `ignored` are in none.

## What else is in the manifest

| Key | Meaning |
|---|---|
| `counts` | How many issues have each status |
| `problems` | Code that was not read or not followed, and settings that match nothing. Look here if a result surprises you |
| `rules` | For each rule, whether the model may dismiss its findings, its `settings` that can hide a bug, and how many files it leaves out (`files_left_out`) |
| `new_since` | How many issues are new, if you compared with an earlier commit |
| `questions` | How many requests the model got (`asked`), how many had a saved answer (`saved`), and why some have no answer (`failure`) |
| `skipped_in_tests` | Findings in test code, which are not reported |
| `dropped` | Findings that were too many to keep |
| `rule_crashed`, `strict` | Whether a rule crashed, and whether you used `--strict` |
| `format` | Goes up if a change here could break your programs |

## Ignore one issue

If you know better than the rule, say why in a comment above the code, or behind it:

```rust
// zeroday: allow(unwrap) the router already checked this ID
cache.get(&id).unwrap()
```

It counts for one rule and one line, its own or the next one with code. If a statement has several lines, put it right above the `line` that the issue names. For several rules, up to 20, write `allow(unwrap, sql-injection)`. In other files, such as SQL, it works with any kind of comment.

A comment without a reason does not count. The manifest lists it under `problems`, and in Rust files also one that names no rule or ignores nothing. Zeroday cannot tell if a reason is still true, so read the comment again when you change the code.

A change could ignore its own issues that way. With `--approved-in main`, a comment only counts if `main` has it too, with the same reason and the same code. That is the whole function around the issue, and every function on its `route`, with attributes such as `#[authorize]`. Outside of Rust, it is the 20 lines above and below. Otherwise the issue keeps its status, and `comment` shows what somebody wrote. The [GitHub Action](ci.md) does this for pull requests.

## Only look at new issues

An old project can have many issues, and you cannot fix them all at once. This only fails because of those that `main` does not have:

```bash
cargo zeroday scan . --out zeroday-out --fail-on open --new-since main
```

All issues are still written, and `new` says which ones are new. An issue keeps its `id` when it moves in a file, but it counts as new after you rename the file or the function. It is also new if

- it was dismissed before and is not any more, for example because somebody removed a check or broke the function that does it
- nobody could say if it was fine, and the code around it or the [code that matters](#code-that-matters-for-the-answer) changed
- it has a comment that is not approved yet

An open issue stays old, whatever happens around it. If the name of a branch is also the name of a tag, write `refs/heads/main`.

## What is scanned

In a git repo, every `.rs` file that git tracks, and new ones it does not ignore. Elsewhere, every `.rs` file outside of hidden folders and build output.

- **Test code**, which includes the folders `tests`, `benches` and `examples`, is read, but issues in it are dropped unless a rule asks for them. The manifest counts those as `skipped_in_tests`. Data that a test puts somewhere is not followed, but data from an example is.
- **Macros** such as `println!("{}", x.unwrap())` are read too, if what is inside looks like normal Rust, or like an object such as `json!({ "name": x.unwrap() })`.
- **Anything that was not fully read** is listed in the manifest under `problems`. This includes broken code, symbolic links, files over 5 MB, git repos inside the repo, and functions that are too large to follow data through.
- **Rules that report far too much** are cut off. The manifest counts what is missing as `dropped`, and `--fail-on` treats it as open.

## What leaves your machine

Nothing, unless you set a key. Then this goes to OpenRouter for each issue with a question:

- the question and the reported code
- the function around it and the constants it uses, without comments. If the issue has a route, every function it shows
- outside of functions the whole item, such as an `impl` block. For plain text, the 20 lines above and below
- the names of the functions, macros and types of your project that this code uses. If one matters, its whole code too, with its full name and the constants it uses, but without comments
- if a type matters, also every function that makes one, changes one, or runs without being named, such as the one for `==`. And macros that could write such a function
- if a function in a parameter matters, the whole functions that pass it in
- then the same for what this code uses, up to three times in all

Text that looks like a password or key is replaced first, in the results too. With `scan --no-triage` nothing is sent. `check-rule` and `check-questions` ask the model too.

## Exit codes

| Exit code | Meaning |
|---|---|
| 0 | Passed. Without `--fail-on`, issues do not fail a scan |
| 1 | `--fail-on` found something. With `--new-since`, only new issues count |
| 2 | An error, such as a rule that crashed. Do not trust the results |

`--fail-on open` also counts `untriaged`, which is what issues with a question are without a key. `--fail-on needs_review` counts all three. Code that could not be read does not fail a scan, so look at `problems` if you scan code you do not trust.
