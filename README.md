# zeroday

**zeroday scans Rust code for security bugs, and for mistakes that only matter in your project. It is a cheap extra layer next to the scanner you already have.**

Most scanners make you choose. Some only report what they are sure of, and miss bugs. Others report everything, and bury you in false alarms. zeroday works in layers instead. The first ones are free and look at all of your code. The expensive ones only see what is left:

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/layers-dark.svg">
    <img src="docs/layers-light.svg" width="600" alt="Rules say what to look for, and you can add your own. Static analysis follows data through all of the code, for free, in 83 seconds. It finds 740 suspicious places, and 327 are worth a question. A small AI model clears false alarms with a yes or no, for 28 cents. 235 places are left. Your AI agent only reads those, judges them, and fixes them.">
  </picture>
</p>

*This is what the built in rules did on the 15 projects of our [benchmark](bench/README.md), with 3.9 million lines.*

1. **Fast rules report anything suspicious.** They can follow data through the whole project, such as from a web request to a SQL query.
2. **A small AI model looks for the false alarms.** It reads the code around a report, and the functions that this code depends on. Then it answers yes or no questions.
3. **Your AI agent judges the rest.** You give it the list and [these instructions](docs/results.md#let-an-ai-agent-go-through-the-list). It reads the code, and says what is real and how to fix it.

It is worth a try if one of these sounds familiar:

- **Your project has rules that no scanner knows.** Only the payments code talks to Stripe. Every admin function checks the permission.
- **AI writes some of your code**, and it may never have read those rules.
- **You fixed a security bug**, and don't want it to come back in another place.

Your AI agent can write these rules for you. Many are only a few lines of Rust, in a list like this one. If a pull request breaks a rule, its check fails:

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
    ])
}
```

Do you use Semgrep or Aikido? Keep it, and add zeroday on top. zeroday is an early version, and it only understands Rust.

## Tested on 15 real bugs

We took 15 public security bugs in Rust projects and scanned the code from before the fix. **zeroday found 14 of them**, 6 with the built in rules and 8 with a small rule for that project. Each of those scans took less than 10 seconds, and cost less than 12 cents.

| Project | The bug | Lines | Scan | AI cost |
|---|---|--:|--:|--:|
| **Project rule** | *found by a small rule for that project* | | | |
| [coreutils](https://github.com/advisories/GHSA-4c7q-4928-8445) | `/../` gets around `--preserve-root` | 218k | 0.8&nbsp;s | 0 |
| [surrealdb](https://github.com/advisories/GHSA-97vg-427p-8hx5) | a redirect can go to a forbidden port | 450k | 6.9&nbsp;s | 0 |
| [matrix-rust-sdk](https://github.com/advisories/GHSA-275g-g844-73jh) | a function argument becomes SQL | 310k | 2.0&nbsp;s | 0 |
| [mise](https://github.com/advisories/GHSA-g74g-rg72-j2p3) | a project you don't trust can pick the shell | 208k | 2.8&nbsp;s | 0 |
| [rmcp](https://github.com/advisories/GHSA-c9xm-49cp-xcr9) | the client opens any address a server sends | 55k | 0.9&nbsp;s | 0 |
| [fallow](https://github.com/advisories/GHSA-h4fr-cmh5-qr62) | a pattern with `.*` gets out of the folder | 1.1M | 3.8&nbsp;s | 0 |
| [crw](https://github.com/advisories/GHSA-5jp3-339h-vxqw) | the browser follows redirects without a check | 91k | 0.5&nbsp;s | 0 |
| [prompty](https://github.com/advisories/GHSA-wxhm-2mq7-7697) | a prompt file can include any other file | 35k | 0.2&nbsp;s | 0 |
| **Built in rule** | *found without any setup* | | | |
| [uv](https://github.com/advisories/GHSA-2cv4-cqwr-gwf7) | a file in an archive lands outside the folder | 546k | 9.8&nbsp;s | 1.07¢ |
| [lemmy](https://github.com/advisories/GHSA-jvxv-2jjp-jxc3) | a query changes an address the server opens | 56k | 0.4&nbsp;s | 0.18¢ |
| [mistral.rs](https://github.com/advisories/GHSA-wfgq-w7cq-qj7j) | the address of an image can be a local file | 296k | 4.7&nbsp;s | 11.76¢ |
| [zip2](https://github.com/advisories/GHSA-hjqx-j4rw-g7xv) | links in an archive get around the path check | 24k | 0.2&nbsp;s | 0.60¢ |
| [atomic-server](https://github.com/advisories/GHSA-8vc4-8hjq-988p) | text that a user saved becomes a file path | 24k | 0.7&nbsp;s | 1.40¢ |
| [sevenz-rust2](https://github.com/advisories/GHSA-qh76-45cr-8xrc) | a name in an archive becomes a file path | 8k | 0.1&nbsp;s | 0.17¢ |
| **Missed** | | | | |
| [codewhale](https://github.com/advisories/GHSA-3mgh-93r5-r7jf) | a list of safe commands has unsafe ones | 539k | 30&nbsp;s | 3.10¢ |

*The time is without the wait for the AI model. Answers are saved, so scanning the same code again costs nothing.*

Good to know:

- **The project rules are small and exact.** Each has about 30 lines at most, and reports 7 places at most. We wrote them after we knew the fix, like you would after fixing a bug.
- **The built in rules are noisier.** We tuned them on ten of these bugs, and they found none of the other five. They still report four of their six after the fix. Most of what is left on the list is not a bug. AI agents read 178 of the 235 places, and about one in three was worth a look. So were 10 of 105 that zeroday had called `unlikely`.
- **Semgrep's free rules and CodeQL found none of the 15.** This isn't a ranking. Semgrep has no free rules for these kinds of bugs in Rust, and both can run your own rules too. We only wrote some for zeroday.

The [benchmark](bench/README.md) has all numbers, and what they can't show.

## Try it

You need Rust 1.95 or newer, and a C compiler:

```bash
cargo install --git https://github.com/M4TTH3/zeroday --tag v0.0.1 zeroday
```

For the small AI model, set a key from [OpenRouter](https://openrouter.ai) as `ZERODAY_API_KEY`. Without one, nothing leaves your machine, and the list is longer.

```bash
zeroday scan path/to/repo --out zeroday-out
```

This runs the built in rules. They look for SQL injection, path traversal, command injection, request forgery and unsafe paths in archives. The next release has [ten more](docs/rules.md#the-built-in-rules).

## Add your own rules

You also need git, and an AI agent that can edit files.

1. **Copy the template into your repo**, and follow the short `zeroday/README.md` in it:

   ```bash
   git clone --depth 1 --branch v0.0.1 \
     https://github.com/M4TTH3/zeroday /tmp/zeroday
   cp -r /tmp/zeroday/template zeroday
   ```

2. **Let AI find your rules:**

   > Read our code, our docs and our last bug fixes. List the design decisions and security rules this project depends on, and say which ones zeroday could check. Ask me about anything that is not clear.

3. **Pick the ones you want, and let AI build them:**

   > Follow zeroday/.claude/skills/write-zeroday-rule/SKILL.md to build these rules. Try each one on a commit that fixed such a bug.

4. **Run them on every pull request.** Only new issues fail it, so you can start in an old project too. The [CI page](docs/ci.md) has the whole file.

   ```yaml
   - uses: actions/checkout@v7
   - uses: M4TTH3/zeroday@v0.0.1
     with:
       rules: zeroday
       api-key: ${{ secrets.ZERODAY_API_KEY }}
   ```

5. **When a rule is wrong, say why.** Your AI agent can [make it better](docs/rules.md#make-a-rule-better) from that.

## How it works

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/how-it-works-dark.svg">
    <img src="docs/how-it-works-light.svg" width="440" alt="Rules look for anything suspicious in your code. A clear case is an issue. If a case needs judgment, a small AI model answers yes or no. A false alarm is dismissed. If it is real, or the model is not sure, it is an issue.">
  </picture>
</p>

- **You can test a rule on your past.** It should report the code from before a fix, and be quiet after it.
- **The small AI model finds nothing itself.** It only clears false alarms. Until you decide to trust a rule, it can't dismiss anything. It can only move an issue to the [`unlikely` ones](docs/results.md#issues-that-are-probably-wrong), which you look at last.
- **A scan sends nothing** unless you add a key from [OpenRouter](https://openrouter.ai). Then it sends the functions around a suspicious line and other code that matters for the answer, and hides what looks like a password. [What is sent exactly](docs/results.md#what-leaves-your-machine)
- **It never changes your code.** You get one JSON file for each issue, and your AI agent takes it from there.

## Read more

- [Write your own rules](docs/rules.md)
- [What a scan gives you](docs/results.md)
- [Scan in CI](docs/ci.md)
- [What changed](CHANGELOG.md)
- [Work on zeroday](CONTRIBUTING.md)

[MIT](LICENSE) license.
