# Write your own rules

This page fits the code next to it. For the last release, read [the docs of `v0.1.0-alpha.1`](https://github.com/M4TTH3/zeroday/tree/v0.1.0-alpha.1/docs).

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
| A function that needs another one with it | `no_call_without("glob::glob", "escape_pattern")` |
| How things are named, and how long functions are | `type_names("Handler$")`, `function_names`, `max_function_lines` |
| Text that should not be in some files | `no_text("DROP TABLE")` |

`in_files("src/handlers")` and `except_in` say which files count. `why` links to the reason, and `with_tests` also checks test code.

If a folder in `in_files`, a layer or a name that starts with `crate::` does not exist, or if your settings leave out every file, the scan still passes, but the manifest says so under `problems`. A typo in the name of a library is not noticed.

Any other rule can have `in_files` and `except_in` too, after you import `Adjust`. To leave out a folder for all of them, put `leave_out` around the list. The code in it is still read, so a rule can follow data through it:

```rust,no_run
use zeroday::plugins;
use zeroday::rules::{Adjust, SqlInjection, Unwrap, leave_out};

fn main() -> std::process::ExitCode {
    zeroday::run(leave_out("src/generated", plugins![
        SqlInjection,
        Unwrap.in_files("src/handlers"),
    ]))
}
```

The decisions about the code of zeroday itself are in [zeroday/src/main.rs](../zeroday/src/main.rs).

## The built in rules

The `zeroday` program only has these. In your own scanner, add the ones you want to the list, such as `zeroday::rules::SqlInjection`.

| Rule | Reports |
|---|---|
| `sql-injection` | Text from a web request that becomes part of a SQL command |
| `path-traversal` | A file whose path comes from a web request |
| `command-injection` | Text from a web request in a command that the server runs |
| `request-forgery` | A request that the server sends to an address with text from a web request |
| `archive-path` | A file whose path comes out of a zip, tar, 7z, rar or cab file |
| `unwrap` | Every `unwrap()`, as an example of a simple rule |

The first four know web frameworks such as axum, actix-web and rocket, database libraries such as sqlx, diesel and rusqlite, and HTTP clients such as reqwest and ureq.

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

It reports too much on purpose. It knows that a value is safe after `if ALLOWED.contains(&x)`, `x == "name"`, `matches!` or a `match`, if the values are written in the code. The check has to be in the `if` itself, not in a variable before it. It does not understand other checks, unless you name them with `trusted_check`. Those are good questions for the AI model.

It still misses data that goes through a `static`, the text of an error, or a function that is stored in a table. If nobody wrote down the type a method is called on, it looks into every method with that name and as many arguments in the packages that this code can use, unless the value clearly comes from somewhere else. With more than 16 of them it looks into none, and `problems` says so. [An index](results.md#fewer-guesses-with-rust-analyzer) avoids that.

### Say what is dangerous in your project

Each of these can be a `source`, a `sink`, or something that makes data safe with `cleaned_by`:

| What you mean | How to say it |
|---|---|
| A function | `call("sqlx::query")`, or `call("crate::db::run")` for your own. In a sink, add `.arg(0)` for one of its arguments |
| A method, whatever type has it | `method("execute")` |
| A macro | `call("tracing::info!")` |
| A field | `field("crate::User::email")`, or `field("crate::Token::0")` if it has no name |
| What a function returns, or what a call gives back | `value_of(code)`, with code that you find yourself. Errors do not count |
| Anything else | `any_of(code)`, with code that you find yourself |

As a sink, `any_of(calls)` is about what goes into a call, and `value_of(calls)` about what comes out. For example, `value_of(pages)` reports text from a request that a page returns.

These can only be a `source`:

| What you mean | How to say it |
|---|---|
| What a visitor of a website sends | `web_request_params()` |
| An input with some type | `input_of_type("crate::web::SignedJson")` |
| The inputs of functions that you find yourself | `inputs_of(functions)` |
| Everything that others can give to your library | `public_inputs()` |

With `any_of` and `inputs_of`, you can look for the code yourself. This rule reports if an input of an AI agent's tool, or the email of a user, ends up in a log:

```rust
use zeroday::sdk::{Kind, ProjectCx, Taint, any_of, field, inputs_of};

fn leaks(cx: &ProjectCx) -> Taint {
    // Every function with `#[tool]` above it.
    let tools = cx.find(|code| code.attributes().iter().any(|a| a.is_named("tool")));
    // Every `info!`, `warn!` and `error!` that is not in `src/audit`.
    let logs = cx.find(|code| {
        let is_macro = matches!(code.kind(), Kind::Macro { .. });
        let is_log = is_macro && ["info", "warn", "error"].contains(&code.name());
        is_log && !code.is_in("crate::audit")
    });
    Taint::new()
        .source(inputs_of(tools))
        .source(field("crate::User::email"))
        .sink(any_of(logs))
}
```

`.trusted_check("crate::is_allowed")` is for a function that says whether a value is fine.

A name that starts with `crate::` can also come from a `use` or a `type`. After `pub use db::Db` in `lib.rs`, you can write `crate::Db::run_raw` or `crate::db::Db::run_raw`. For the method of a trait, zeroday looks at each type that has the trait.

If nobody wrote down what `x` is, `x.run_raw(text)` still counts as this source or sink. That is a guess, so it does not work for a name that the standard library has too, such as `next`. If more than 16 of your methods have the name and as many arguments, zeroday does not guess either, and `problems` lists the name.

To make data safe, everything has to be clear. The type has to be written down, and a `use` only counts if it is `pub` and nothing else can have that name. So in `cleaned_by` and `trusted_check`, write the full name of your own functions, such as `crate::files::safe_join`. A short name such as `call("safe_join")` only means functions of libraries. `method("clean")` does not work for your own methods either, so use `call("crate::Text::clean")`. If one of yours has a name that you wrote like this, `problems` says so.

In your own `macro_rules`, zeroday finds a sink that gets an input or a variable of the macro. It does not see a source or a cleaner in there, or a function of yours that leads to a sink. If you have such a macro, name it in the rule, as in `.sink(call("crate::save!"))`. `problems` lists the macros where the called function is an input.

Report every route that you get. If there are thousands, a rule only gets the shortest ones, so one that picks some of them by their steps can miss a bug. Say it with the source or the sink instead, for example with `any_of`.

A typo here finds nothing, and that looks like good news. So the manifest lists every name from your project that does not exist, and every `any_of`, `value_of` or `inputs_of` that found nothing. In a test, `zeroday::check(rule).file("src/lib.rs", code).problems()` gives you the same list. A typo in the name of a library or in `method` is not noticed.

If you call something safe that is not, it hides bugs. So the manifest lists `cleaned_by`, `trusted_check`, each source or sink that `with_taint` removes, and some others. `scan --strict` ignores them, and comments that ignore an issue.

### Add to a rule that is already there

You can tell a built-in rule about your own code too, and any other rule that follows data:

```rust,no_run
use zeroday::plugins;
use zeroday::rules::{Adjust, ArchivePath, SqlInjection};
use zeroday::sdk::call;

fn main() -> std::process::ExitCode {
    zeroday::run(plugins![
        ArchivePath.with_taint(|_, taint| taint.cleaned_by(call("crate::files::safe_join"))),
        SqlInjection.with_taint(|_, taint| taint.sink(call("crate::db::run_raw").arg(0))),
    ])
}
```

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

The model sees the functions on the route, but only the names of your other functions, macros and types. If the answer depends on one of those, the model cannot dismiss the issue, and [`helpers`](results.md#code-that-the-model-did-not-see) lists it.

A bad question could hide a real bug, so a new rule is **on trial** and cannot dismiss anything. To trust it, give it examples of real bugs and safe code, try them with `check-questions`, and return `Trust::Trusted` from `trust`. The [rule guide](../template/.claude/skills/write-zeroday-rule/SKILL.md) shows how.

Answers are saved in `~/.cache/zeroday`, and deleted after 30 days without use. A question is only asked again if the question, the model or the code changes. Comments and formatting do not count.

`ZERODAY_MODEL` picks another version of the model, and `ZERODAY_API_URL` another address. The limits above were tested with `typesafe/jev-1.16`.

## Make a rule better

When a rule is wrong, tell your AI agent why. This prompt is for Claude Code:

> Follow zeroday/.claude/skills/improve-zeroday-rule/SKILL.md. The issue admin-permission-8532686e is a false alarm, because this function is only called after the check.

It turns what you say into a test, changes the rule, and makes sure that the rule still finds the real bugs. It can also collect the reasons from all [comments that ignore an issue](results.md#ignore-one-issue). The [instructions](../template/.claude/skills/improve-zeroday-rule/SKILL.md) are easy to follow by hand too.
