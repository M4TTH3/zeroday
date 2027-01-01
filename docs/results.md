# What a scan gives you

This page is about the newest code. If you use a release, read its own docs, such as [the docs of `v0.0.1`](https://github.com/M4TTH3/zeroday/tree/v0.0.1/docs).

```bash
cargo zeroday scan . --out zeroday-out
```

`cargo zeroday` is the short name from the [template](../template/README.md). If you installed the program, write `zeroday`. The scan prints a summary:

```text
Scanned 105 files with 24509 lines in 4.7 s, wrote 60 issues to zeroday-out
  15 open
  28 needs_review
  7 untriaged
  10 unlikely
Requests to the AI model: 160 sent for $0.0139, 0 already answered
```

If there are several issues, it also says how many each rule has, such as `40 sql-injection issues in 3 places`. A place is one line of code. Many issues in few places often have the same cause.

Answers are saved, so the next scan only asks about code that changed. The results are in this folder:

```text
zeroday-out/
  manifest.json    the summary, with a list of all issues
  issues/          one file for each issue
  zeroday.sarif    all issues in one file, for GitHub and for editors
```

zeroday never changes your code. An issue looks like this, here from the example rule `unwrap`:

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

| Status | Meaning |
|---|---|
| `open` | Should be fixed |
| `untriaged` | The rule has a question, but nobody could answer it, for example because there is no key. Treat it as open |
| `needs_review` | Somebody should look. The model was not sure, or it may not dismiss this, because the rule is on trial or data can also get there in ways it did not see |
| `unlikely` | The data [probably never gets there](#issues-that-are-probably-wrong). Look at these last |
| `dismissed` | A false alarm |
| `ignored` | A comment in the code says why this is fine. The reason is in `comment` |

Some issues also have `why`, the reason for the rule, `route`, the steps that lead to the issue, and `answers` and `helpers`, which are [what the model said](#code-that-matters-for-the-answer). If the rule has a question, `evidence` has it, with all the code that the model gets to see. It is not there with `--no-triage`, or if the way has too many steps. A `note` on a step can say that zeroday had to guess.

Often the same data does harm in several places, one after another, as in `if path.exists() { fs::remove_file(path) }`. That is one issue for the first place, and `more_uses` lists the later ones. One fix settles all of them. In a file with [comments that ignore issues](#ignore-one-issue), each place is an issue of its own.

The `id` stays the same when the code moves in its file, or when only comments or formatting change.

`zeroday.sarif` leaves out `unlikely`, `dismissed` and `ignored`, and stops at the 25,000 issues that GitHub accepts.

## Exit codes

| Exit code | Meaning |
|---|---|
| 0 | Passed. Without `--fail-on`, issues do not fail a scan |
| 1 | `--fail-on` found something. With `--new-since`, only new issues count |
| 2 | An error, such as a rule that crashed. Do not trust the results |

`--fail-on open` also counts `untriaged`, which is what issues with a question are without a key. `--fail-on needs_review` counts all three. The other statuses never fail a scan.

**Code that could not be read does not fail a scan.** If you scan code you do not trust, look at `problems` in the manifest.

## Only look at new issues

This only fails because of issues that `main` does not have, so you can start in an old project:

```bash
cargo zeroday scan . --out zeroday-out --fail-on open --new-since main
```

All issues are still written, and `new` says which ones are new. An open issue stays old, whatever happens around it. An issue counts as new if

- you renamed its file or function, or changed the reported code or the calls that lead to it
- it was `dismissed` or `unlikely` before and is not any more, for example because somebody removed a check
- nobody could say if it was fine, and the code around it or the [code that matters](#code-that-matters-for-the-answer) changed
- it has a comment that is not approved yet

If a tag has the same name as your branch, write `refs/heads/main`.

## Ignore one issue

If you know better than the rule, say why in a comment above the code, or behind it:

```rust
// zeroday: allow(unwrap) the router already checked this ID
cache.get(&id).unwrap()
```

- It counts for one line. In a long statement, put it right above the `line` that the issue names.
- For several rules, write `allow(unwrap, sql-injection)`.
- In other files, such as SQL, any kind of comment works.
- Without a reason it does not count, and `problems` lists it.
- Read it again when you change the code. zeroday cannot tell if a reason is still true.

**A change could ignore its own issues that way.** With `--approved-in main`, a comment only counts if `main` has it too, with the same reason and the same code. That is the whole function around the issue and every function on its `route`, with attributes such as `#[authorize]`. Outside of Rust, it is the 20 lines above and below. The [GitHub Action](ci.md) does this for pull requests.

## Let an AI agent go through the list

The small model only clears what is easy. A bigger one can judge the rest, and write the comments or the fix. Copy [`judge-zeroday-issues`](../template/.claude/skills/judge-zeroday-issues/SKILL.md) into your skills, or tell your agent to read it. If your rules come from our template, it is already in there.

Give it the code of the project too, and not only the results. In small tests, agents that only had the results called 9 of 22 real problems a false alarm. With the code and this skill, it was 1 of 16, but 3 of 13 false alarms were called real.

## Issues that are probably wrong

If the code does not say which function is meant, zeroday guesses. So some of the ways that data seems to take do not exist. An issue gets the status `unlikely` if

- there are more than 50 steps on the way. The model is not asked about those.
- the model says that the reported value comes from somewhere else. `wrong_route` is how sure it is, from 0 to 1, and 0.7 is enough. This also counts for a rule that is on trial, and if there are other ways that the model did not see.

**There can still be a bug.** AI agents read 105 such places in our [benchmark](../bench/README.md). 95 were false alarms, but 10 were worth a look, mostly because other data gets there. You can [change both limits](rules.md#change-the-limits).

## Many issues, one cause

One place can lead to hundreds of issues, for example a function that every query goes through. The scan prints the largest groups, and `groups` in the manifest has more:

```text
237 sql-injection issues go through src/server.rs:190
```

Look there first. If you make the data safe at that step, most of them are gone. Some stay if data also gets there another way.

If a rule finds more than 1,000 issues, it only shows the shortest ways between two places, but always at least one. `problems` says how many are left out.

## Code that matters for the answer

A function called `is_safe` can be wrong. So the model also says which functions, macros and types of your project matter, because they check or change a value, or check who may run the code. Then it answers again with their code. That takes four requests at most, and the strictest answer counts. Once an issue is `open`, nothing more is asked, because more code cannot change that.

```json
"answers": { "stays_inside": 0.42 },
"helpers": [{ "name": "is_safe", "path": "src/names.rs", "line": 3, "matters": 0.88 }]
```

`matters` is how sure the model is that it matters, from 0 to 1.

If the model could not see all of that code, the issue is `untriaged`, or `open` if an answer already said so. `missing` says why:

- `too_many` functions have this name. [An index](#fewer-guesses-with-rust-analyzer) can help.
- `no_code` was found, because a macro or a library makes it, or because it is a function in a field or parameter.
- `too_much` code or too many functions, so not all of it was sent.

If you know that a function is right, [tell a rule that follows data about it](rules.md#follow-data), or [ignore the issue](#ignore-one-issue).

## Fewer guesses, with rust-analyzer

If the code does not say which type `x` has, zeroday follows `x.send()` into every `send` that it could mean. rust-analyzer knows the types, and can write them into a file, a SCIP index:

```bash
rustup component add rust-analyzer
rust-analyzer scip . --output index.scip
cargo zeroday scan . --out zeroday-out --index index.scip
```

You do not need this, but it removes false alarms from wrong guesses, and finds bugs behind a method name that is too common to guess.

Make the index in the folder that you scan, and add it to your `.gitignore`. Make a new one after each change, also of a `Cargo.toml`, or the scan stops with an error. For a large project, that takes minutes.

- **rust-analyzer runs the build scripts and macros of a project**, which zeroday never does. Only use it on code that you trust, and not on a pull request from a stranger.
- **Only use an index that you made.** One that comes with the code can hide bugs. That is also why `--strict` does not accept one.
- **An index only knows one way to compile your code**, normally for your computer, with the default features and test code. If another feature or system changes a type, it can hide a bug. So make an index for each way, and pass all of them, as in `--index default.scip --index all.scip`.
- **`--new-since` scans the earlier commit without the index.** So an old bug that only the index finds counts as new, and a new one can count as old if zeroday guessed it before.

For all features and no test code, give rust-analyzer this file with `--config-path scip.json`. For Windows, add `"target": "x86_64-pc-windows-msvc"` to `cargo`:

```json
{ "cargo": { "features": "all" }, "cfg": { "setTest": false } }
```

## What is scanned

In a git repo, every `.rs` file that git tracks, and new ones it does not ignore. Elsewhere, every `.rs` file outside of hidden folders and build output.

- **Issues in test code are left out**, unless a rule asks for them. This includes the folders `tests`, `benches`, `examples` and `fuzz`, but not a package in there that other code needs. Data that a test puts somewhere is not followed, but data from an example is.
- **Macros are read** if what is inside looks like normal Rust, or like an object such as `json!({ "name": x.unwrap() })`.
- **Copies of libraries from `cargo vendor` are skipped**, like any other library. `problems` lists the folder. Other code in that folder is still scanned. With a library of your own beside the copies, all of it is scanned.
- **Some code is not fully read**: broken code, symbolic links, files over 5 MB, git repos inside the repo, and functions that are too large to follow data through. `problems` lists it.

## What is in the manifest

| Key | Meaning |
|---|---|
| `problems` | Code that was not read or not followed, and settings that match nothing. Look here if a result surprises you |
| `dropped` | How many findings were cut off, because a rule reports far too much. `--fail-on` treats them as open |
| `skipped_in_tests` | How many findings in test code were left out |
| `rules` | For each rule, how many `seconds` it took, whether the model may dismiss its findings, its [limits](rules.md#change-the-limits), its `settings` that can hide a bug, and how many files it leaves out |
| `libraries` | Your own [library files](rules.md#say-what-a-library-does), if you have some, with everything in them that can hide a bug |
| `questions` | How many requests the model got, the cost, and why some have no answer |
| `format` | Goes up if a change here could break your programs |

Rules run side by side, so their `seconds` can be more than the whole scan took. Some work is only done once for all rules, such as finding out who calls whom. It counts for the first rule that needs it. To compare two versions of a rule, scan with `--rule`.

## What leaves your machine

Nothing, unless you set a key. Then this goes to OpenRouter for each issue with a question:

- the question and the reported code
- the function around it, and the constants it uses, without comments. For a rule that follows data, the last three functions on the way, and one line for each step
- outside of functions the whole item, such as an `impl` block. For plain text, the 20 lines above and below
- the names of the functions, macros and types of your project that this code uses

If one of these [matters](#code-that-matters-for-the-answer), more is sent, up to three times in all:

- its whole code and full name, with the constants it uses, but without comments
- for a type, also every function that makes one, changes one, or runs without being named, such as the one for `==`, and macros that could write such a function
- for a function in a parameter, also the whole functions that pass it in
- the names that this code uses

Text that looks like a password or key is replaced first, in the results too. With `scan --no-triage` nothing is sent. `check-rule` and `check-questions` ask the model too.
