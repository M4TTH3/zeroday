# zeroday

**Let AI turn what your team knows into security checks, and run them on every pull request.**

> zeroday is not meant to replace Aikido or Semgrep. Use those for the bugs that any project can have. Use zeroday to let AI build the checks that only make sense in your project, and to hold all new code to them, whether a person or an AI wrote it.

It scans Rust code. It is an early version, so expect some things to change.

## Why

Every project has rules that no scanner knows:

- Only the payments code talks to Stripe.
- Every admin function checks the permission.
- Handlers never use the database directly.

They are in a document, or in somebody's head. People forget them, and an AI agent may never have read them. In zeroday, each one is a few lines that fail the build:

```rust,no_run
use zeroday::plugins;
use zeroday::rules::{Decision, SqlInjection};

fn main() -> std::process::ExitCode {
    zeroday::run(plugins![
        SqlInjection,
        Decision::new("stripe-in-payments", "only src/payments may use Stripe")
            .no_use("stripe")
            .except_in("src/payments"),
        Decision::new("admin-permission", "call check_permission in here")
            .must_call("check_permission")
            .in_files("src/admin"),
        Decision::new("no-database-in-handlers", "call a service instead")
            .no_use("sqlx")
            .in_files("src/handlers"),
    ])
}
```

## Get started

You need git, Rust 1.95 or newer, and a C compiler. Any AI agent that can edit files will do. The prompts below are for Claude Code.

This page and the docs describe the newest code. The last version, `v0.1.0-alpha.1`, does not have all of it yet, such as step 5 and failing only for new issues.

1. **Add zeroday to your repo.** This copies a folder with a few example rules, and instructions that teach an AI how to write more. Its [README](template/README.md) has a few small steps to finish the setup.

   ```bash
   git clone --depth 1 --branch v0.1.0-alpha.1 \
     https://github.com/M4TTH3/zeroday /tmp/zeroday
   cp -r /tmp/zeroday/template zeroday
   ```

2. **Let AI find out what matters in your project.** Use plan mode, so that it asks before it builds:

   > Read our code, our docs and our last bug fixes. Ask me about anything that is not clear. Then list the design decisions and security rules this project depends on, and say which ones zeroday could check.

3. **Pick the ones you want, and let it build them:**

   > Follow zeroday/.claude/skills/write-zeroday-rule/SKILL.md to build these rules. Try each one on a commit that fixed such a bug.

   The scanner has a command for that, `check-rule`. A good rule finds the bug before the fix, and is quiet after it.

4. **Run it on every pull request.** Issues are shown next to the code. Only new ones fail the job, so you can start in an old project too. The [whole workflow file](docs/ci.md) is short.

   ```yaml
   - uses: actions/checkout@v7
   - uses: M4TTH3/zeroday@v0.1.0-alpha.1
     with:
       rules: zeroday
       api-key: ${{ secrets.ZERODAY_API_KEY }}
   ```

5. **Keep teaching it.** After you fix a bug or decide something new, ask for a rule, so that it does not come back. When a rule is wrong, say why in a [comment](docs/results.md#ignore-one-issue). From time to time, let AI learn from those:

   > Follow zeroday/.claude/skills/improve-zeroday-rule/SKILL.md for all comments that ignore an issue.

## How it works

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/how-it-works-dark.svg">
    <img src="docs/how-it-works-light.svg" width="440" alt="Rules look for anything suspicious in your code. A clear case is an issue. If a case needs judgment, a small AI model answers yes or no. A false alarm is dismissed. If it is real, or the model is not sure, it is an issue.">
  </picture>
</p>

- **Rules are plain Rust.** AI can write and test them, and you can read them. They see types, who calls whom, and where data goes, through all functions of the project.
- **The model never finds anything itself.** It only clears false alarms, by answering a question about the code around them. Our 61 test questions cost less than a cent together, and answers are saved.
- **A new rule cannot dismiss anything.** What the model would clear is marked for review, until you have seen it get real bugs right and decide to trust it.
- **A scan sends nothing anywhere unless you add a key** from [OpenRouter](https://openrouter.ai). Then only the code around a suspicious line is sent, and text that looks like a password is hidden first. [What is sent exactly](docs/results.md#what-leaves-your-machine)

## How it compares

We took 15 real security bugs from GitHub's advisories for Rust projects, such as uv, coreutils and matrix-rust-sdk, and scanned the code from before and after each fix:

| | Bugs found |
|---|---|
| Semgrep with its free Rust rules | 0 of 15 |
| CodeQL with its `security-extended` queries | 0 of 15 |
| zeroday with its built in rules | 6 of 15 |
| zeroday with a small rule for the project too | 14 of 15 |

This isn't a ranking. Semgrep's free rules have none for these kinds of bugs in Rust. zeroday learned from ten of the 15, and all six that its built in rules find are among those. It still reports four of the six after the fix, and it found none of the five that we had set aside. We wrote the rules for the projects after we knew the fix, as you would after fixing a bug.

That is the gap zeroday is for. A mistake that your project made once becomes a small rule, so it doesn't come back. Semgrep and CodeQL can run your own rules too, but we only wrote some for zeroday.

It's also cheap. All 15 projects have 3.9 million lines. Scanning each of them once took 99 seconds on a laptop, without the AI model. Its questions cost 1.4 cents. But for 9 out of 10 reports, the way that the data takes was too long to ask about, so on a large project the built in rules still give you a long list.

The [benchmark](bench/README.md) has all bugs, rules and numbers.

## Try it without a setup

These rules are built in:

| Rule | Reports |
|---|---|
| `sql-injection` | Text from a web request that becomes part of a SQL command |
| `path-traversal` | A file whose path comes from a web request |
| `command-injection` | Text from a web request in a command that the server runs |
| `request-forgery` | A request that the server sends to an address with text from a web request |
| `archive-path` | A file whose path comes out of a zip, tar, 7z, rar or cab file |
| `unwrap` | Every `unwrap()`, as an example of a simple rule |

```bash
cargo install --git https://github.com/M4TTH3/zeroday --tag v0.1.0-alpha.1 zeroday
```

```bash
zeroday scan path/to/repo --out zeroday-out
```

You get one JSON file for each issue, with the place, the reason, and the way the data took. zeroday never changes your code. It only flags, and your AI agent can fix the issue from that file. The first four rules know web frameworks such as axum, actix-web and rocket, database libraries such as sqlx, diesel and rusqlite, and HTTP clients such as reqwest and ureq. This program only knows the built in rules. For your own, use the one from the template. `request-forgery` and `archive-path` come with the next version.

## Read more

- [Write your own rules](docs/rules.md): what a rule can check, how to follow data, and how to ask the model
- [What a scan gives you](docs/results.md): the files, what each status means, what is scanned, and how to get fewer false alarms with rust-analyzer
- [Scan in CI](docs/ci.md): all settings of the GitHub Action, and how to use it elsewhere
- [Work on zeroday](CONTRIBUTING.md), which [checks its own code](zeroday/src/main.rs) with its own rules

[MIT](LICENSE) license.
