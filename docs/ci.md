# Scan in CI

This page fits the code next to it. For the last release, read [the docs of `v0.1.0-alpha.1`](https://github.com/M4TTH3/zeroday/tree/v0.1.0-alpha.1/docs).

## GitHub

Add this as `.github/workflows/zeroday.yml`:

```yaml
name: zeroday

on:
  push:
    branches: [main]
  pull_request:
    # The last one also runs it when somebody changes the branch to merge into.
    types: [opened, synchronize, reopened, edited]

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

A pull request shows up to ten errors and ten warnings next to the code. The page of the run has a table with up to 50 issues.

Only issues that the pull request or the push adds fail the job. The others are in a list of their own on that page, and so is what a new rule finds in old code. If you start the workflow by hand or on a schedule, every issue counts.

A comment that [ignores an issue](results.md#ignore-one-issue) only counts after the merge, because nobody should approve their own code. Until then the job fails, and merging it anyway is how you approve the comment. If your branch only takes pull requests that pass, set `allow-comments` to `right-away` and look at new comments in the review. After you rename a file, or change the function around a comment, it has to be approved again.

The first run compiles the scanner, which takes a minute or two. Later runs only compile your own rules, and only ask the AI model about code that changed. A pull request starts with what the last run on `main` saved, so keep the `push` part of the workflow. GitHub deletes what no run has used for 7 days.

| Setting | Meaning |
|---|---|
| `rules` | The folder with your rules. Leave it out to run the built in ones, which report every `unwrap()` |
| `folder` | What to scan. Normally the whole repo |
| `api-key` | A key for the AI model. Leave it out if none of your rules ask it. A `Decision` never does |
| `fail-on` | Which issues fail the job. `open`, the default, counts `open` and `untriaged`. `needs_review` also counts that status. `never` only shows the issues |
| `only-new` | `true`, the default, only fails because of new issues. `false` counts all of them |
| `allow-comments` | When a comment that ignores an issue counts. `after-merge` is the default, and `right-away` also counts those that a pull request adds |

The output `results` is the path of the folder with the JSON files. To use it in a later step, give this one an `id`, and add `if: always()` to the later one, because issues fail the job.

To compare, the action gets the commit before the change with git. If it says that it cannot, add `fetch-depth: 0` to `actions/checkout`, which gets all commits.

GitHub gives no secrets to pull requests from forks and from Dependabot. There, issues that wait for the model are shown but do not fail the job.

Your rules are part of the repo, and a pull request is scanned with its own version of them. One that removes a rule passes, so look at changes to that folder in the review. The scan also runs this code, so do not use the action with `pull_request_target`, which gives your secrets to code from strangers.

The action ignores the `.cargo/config.toml` of your repo, so that nothing there can change the scanner. It needs a runner with git, jq and rustup, such as the Linux and macOS ones from GitHub.

### Show the issues in the Security tab

GitHub can keep a list of all issues, and close one when it is gone. This is free for public repos. Private ones need GitHub Code Security. Give the job one more permission, and upload the file from the output `sarif`:

```yaml
    permissions:
      contents: read
      security-events: write
    steps:
      - uses: actions/checkout@v7
      - uses: M4TTH3/zeroday@v0.1.0-alpha.1
        id: zeroday
        with:
          rules: zeroday
          api-key: ${{ secrets.ZERODAY_API_KEY }}
      - uses: github/codeql-action/upload-sarif@v4
        if: always() && steps.zeroday.outputs.sarif
        with:
          sarif_file: ${{ steps.zeroday.outputs.sarif }}
          category: zeroday
```

## Anywhere else

Run your own scanner from the top of your repo, with the key in `ZERODAY_API_KEY`:

```bash
cargo run --release --manifest-path zeroday/Cargo.toml -- scan . --out zeroday-out --fail-on open
```

It exits with 1 if there are open issues, and with 2 if something went wrong. For a pull request, add `--new-since COMMIT --approved-in COMMIT`, with the commit that `git merge-base origin/main HEAD` prints. Many systems only get the newest commit, so let them get all of them first. See [exit codes](results.md#exit-codes).

To [guess less](results.md#fewer-guesses-with-rust-analyzer), make an index first and add `--index index.scip`. Make it again in each run, because an old one is an error. Do not use it together with `--new-since`, because old issues can then fail the job. And do not do it for pull requests from strangers, because rust-analyzer runs their code. The GitHub Action cannot use an index yet.
