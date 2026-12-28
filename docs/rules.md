# Write your own rules

First copy the [template](../template) into your repo, as its [README](../template/README.md) says. It is a small Rust program with a list of rules in its `src/main.rs`. Cargo downloads zeroday and compiles it together with your rules, so you get your own scanner.

There are two kinds of rules. A `Decision` is ready-made and only needs a few settings. For anything else, you write a small Rust type.

## Check what your team decided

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
| No circular dependencies | `no_module_loops("crate")`, which finds modules that need each other |
| No recursion, `while`, `unsafe` and so on | `no_recursion`, `no_syntax` |
| Functions, methods or macros nobody should call | `no_call("println!")` |
| A function everybody has to call | `must_call("check_permission")` |
| How things are named, and how long functions are | `type_names("Handler$")`, `function_names`, `max_function_lines` |
| Text that should not be in some files | `no_text("DROP TABLE")` |

`in_files("src/handlers")` and `except_in` say which files count. `why` links to the reason, and `with_tests` also checks test code.

If a folder in `in_files`, a layer or a name that starts with `crate::` does not exist, or if your settings leave out every file, the scan still passes, but the manifest says so under `problems`. A typo in the name of a library is not noticed.

Any other rule can have `in_files` and `except_in` too, after you import `InFiles`. To leave out a folder for all of them, put `leave_out` around the list. The code in it is still read, so a rule can follow data through it:

```rust,no_run
use zeroday::plugins;
use zeroday::rules::{InFiles, SqlInjection, Unwrap, leave_out};

fn main() -> std::process::ExitCode {
    zeroday::run(leave_out("src/generated", plugins![
        SqlInjection,
        Unwrap.in_files("src/handlers"),
    ]))
}
```

The decisions about the code of zeroday itself are in [zeroday/src/main.rs](../zeroday/src/main.rs).

## Write a rule in Rust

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
        out.report_route(&route, "text from a request becomes part of a SQL command");
    }
}
```

The issue then lists each step on the way. If data goes into a function that zeroday cannot read, it guesses that the data comes out again, and the step says so.

In a struct or tuple, each field counts by itself. After `User { name: p.name, id }`, only the name is untrusted. A list or map counts as a whole.

It reports too much on purpose. For example, it does not notice when a check makes a value safe. That is a good question for the AI model.

It still misses data that goes through a `static`, the text of an error, or a function that is stored in a table. If nobody wrote down the type a method is called on, it looks into every method with that name in the packages that this code can use, unless the value clearly comes from somewhere else. With more than 16 of them it looks into none, and `problems` says so.

You can also say what your own functions do, with `.cleaned_by(call("crate::escape"))` or `.trusted_check("crate::is_allowed")`. If that is wrong, it hides bugs. So the manifest lists these settings, and `scan --strict` ignores them.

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

A bad question could hide a real bug, so a new rule is **on trial** and cannot dismiss anything. To trust it, give it examples of real bugs and safe code, try them with `check-questions`, and return `Trust::Trusted` from `trust`. The [rule guide](../template/.claude/skills/write-zeroday-rule/SKILL.md) shows how.

Answers are saved in `~/.cache/zeroday`, and deleted after 30 days without use. A question is only asked again if the question, the model or the code changes. Comments and formatting do not count.

`ZERODAY_MODEL` picks another version of the model, and `ZERODAY_API_URL` another address. The limits above were tested with `typesafe/jev-1.16`.

## Make a rule better

When a rule is wrong, tell your AI agent why. This prompt is for Claude Code:

> Follow zeroday/.claude/skills/improve-zeroday-rule/SKILL.md. The issue admin-permission-8532686e is a false alarm, because this function is only called after the check.

It turns what you say into a test, changes the rule, and makes sure that the rule still finds the real bugs. It can also collect the reasons from all [comments that ignore an issue](results.md#ignore-one-issue). The [instructions](../template/.claude/skills/improve-zeroday-rule/SKILL.md) are easy to follow by hand too.
