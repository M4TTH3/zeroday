# What a scan gives you

```bash
cargo zeroday scan . --out zeroday-out
```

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
- **Rules that report far too much** are cut off. The manifest counts what is missing as `dropped`, and `--fail-on` treats it as open.

## What leaves your machine

Nothing, unless you set a key. Then this goes to OpenRouter for each issue with a question:

- the question and the reported code
- the function around it and the constants it uses, without comments. If the issue has a route, every function it shows
- outside of functions the whole item, such as an `impl` block. For plain text, the 20 lines above and below

Text that looks like a password or key is replaced first, in the results too. With `scan --no-triage` nothing is sent. `check-rule` and `check-questions` ask the model too.

## Exit codes

| Exit code | Meaning |
|---|---|
| 0 | Passed. Without `--fail-on`, issues do not fail a scan |
| 1 | `--fail-on` found something |
| 2 | An error, such as a rule that crashed. Do not trust the results |

`--fail-on open` also counts `untriaged`, which is what issues with a question are without a key. `--fail-on needs_review` counts all three. Code that could not be read does not fail a scan, so look at `problems` if you scan code you do not trust.
