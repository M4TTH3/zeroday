# Scan in CI

## GitHub

Add this as `.github/workflows/zeroday.yml`:

```yaml
name: zeroday

on:
  push:
    branches: [main]
  pull_request:

permissions:
  contents: read

jobs:
  scan:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      - uses: M4TTH3/zeroday@v0.1.0-alpha.1
        with:
          rules: zeroday
          api-key: ${{ secrets.ZERODAY_API_KEY }}
```

If you have no `zeroday` folder yet, leave out `rules`. For the AI model, add a [key](rules.md#ask-the-ai-model) on GitHub under Settings, Secrets and variables, Actions, and call it `ZERODAY_API_KEY`. Without one, issues that wait for the model fail the job too.

A pull request shows up to ten errors and ten warnings next to the changed code. The page of the run has a table with up to 50 issues.

The first run compiles the scanner, which takes a minute or two. Later runs only compile your own rules, and only ask the AI model about code that changed. A pull request starts with what the last run on `main` saved, so keep the `push` part of the workflow. GitHub deletes what no run has used for 7 days.

| Setting | Meaning |
|---|---|
| `rules` | The folder with your rules. Leave it out to run the built in ones, which report every `unwrap()` |
| `folder` | What to scan. Normally the whole repo |
| `api-key` | A key for the AI model. Leave it out if none of your rules ask it. A `Decision` never does |
| `fail-on` | Which issues fail the job. `open`, the default, counts `open` and `untriaged`. `needs_review` also counts that status. `never` only shows the issues |

The output `results` is the path of the folder with the JSON files. To use it in a later step, give this one an `id`, and add `if: always()` to the later one, because issues fail the job.

GitHub gives no secrets to pull requests from forks and from Dependabot. There, issues that wait for the model are shown but do not fail the job.

Your rules are part of the repo, so a pull request can change them. The scan runs them, so do not use the action with `pull_request_target`, which gives your secrets to code from strangers.

The action ignores the `.cargo/config.toml` of your repo, so that nothing there can change the scanner. It needs a runner with git, jq and rustup, such as the Linux and macOS ones from GitHub.

## Anywhere else

Run your own scanner from the top of your repo, with the key in `ZERODAY_API_KEY`:

```bash
cargo run --release --manifest-path zeroday/Cargo.toml -- scan . --out zeroday-out --fail-on open
```

It exits with 1 if there are open issues, and with 2 if something went wrong. See [exit codes](results.md#exit-codes).
