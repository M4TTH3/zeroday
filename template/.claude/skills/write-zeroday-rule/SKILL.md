---
name: write-zeroday-rule
description: Write or change a zeroday rule in this repo, with or without a question for the AI model. Use it when somebody wants to catch a kind of bug, or enforce a decision about the code.
---

# Write a zeroday rule

Work from the top of the repo. In the commands below, `Z` stands for `cargo run --release --manifest-path zeroday/Cargo.toml --`.

`SRC` is the source of zeroday, which explains everything a rule can use. Run `Z --help` once, so that cargo downloads it. It is then in `~/.cargo/git/checkouts/zeroday-*/`, in a folder named after the first 7 characters of the commit in `zeroday/Cargo.lock`.

## 1. Start from real code

Find a commit that fixed this kind of bug. If there is none, write down three pieces of bad code and three of good code that look alike.

If nothing in the code tells the bad from the good, it will not make a good rule. Say so and stop.

## 2. Write the rule

Use a `Decision` from `zeroday::rules` if the rule bans something, or is about who may use what, a function everybody has to call, a name, or a length. It only needs an entry in `zeroday/src/main.rs`. `SRC/crates/zeroday/src/rules/decision.rs` explains every check.

Then go to step 3. If no commit broke the decision, only scan the repo. Look at `problems` in the manifest too, which lists folders, layers and names that do not exist.

For anything else, copy `zeroday/src/rules/no_exit.rs`, then add the new rule to `zeroday/src/rules/mod.rs` and `zeroday/src/main.rs`.

It may report too much, but it must not miss anything. Write the tests first, with `check(Rule).file(path, code).finds(count)`.

| You need | Use |
|---|---|
| Calls to a function, under any import name, also if it is passed on | `cx.calls("sqlx::query")` |
| Calls to a method, whatever the type | `cx.method_calls("unwrap")` |
| Every use of a library or module | `cx.uses_of("stripe")` |
| Data that gets from one place to another | `cx.taint(...)`, see below |
| Recursion | `cx.call_loops()` |
| Modules that need each other | `cx.module_loops("crate")` |
| What a function from `cx.functions()` ends up calling | `cx.project().reaches(function, "name")` |
| Text in any kind of file | `cx.find_text("migrations/*.sql", "DROP TABLE")` |
| Every function, type, macro or comment | `cx.functions()`, `cx.types()`, `cx.macros("println")`, `cx.comments()` |
| The function around some code, or its arguments | `code.function()`, `code.args()` |
| The type of a value, if somebody wrote it down | `code.type_of()` |
| Where a variable comes from | `code.created_by()` |
| Anything else | `cx.find(...)` with `code.kind()`. `code.outline()` shows how code looks as a tree |

For more, read `SRC/crates/zeroday-sdk/src/context.rs`, `code.rs` next to it, and `SRC/crates/zeroday-ast/src/kind.rs` for every `Kind`.

`taint`, `call_loops`, `module_loops` and `find_text` look at the whole project, so use them in `check_project`. Use `check_file` for the rest.

Run the tests:

```bash
cargo test --manifest-path zeroday/Cargo.toml
```

### Follow data

```rust
let sql = Taint::new()
    .source(web_request_params())
    .sink(call("sqlx::query").arg(0))
    .cleaned_by(parse_to_number());
for route in cx.taint(sql) {
    out.report_route(&route, "text from a request becomes part of a SQL command");
}
```

Everything here comes from `zeroday::sdk`. `SRC/crates/zeroday-flow/src/taint.rs` explains every setting, and `sql.rs`, `path.rs` and `command.rs` in `SRC/crates/zeroday/src/rules` are complete rules.

- The sink has to be the place that does harm. Dangerous functions of the same kind in known libraries are added for you.
- Read the routes. If many have the same guess in `note`, describe that function. Use `.cleaned_by(..)` if its result is safe, or `.only_passes(call(..).arg(1))` if only that argument reaches the result.
- Use `.trusted_check(..)` for a function that says whether a value is safe, such as `is_allowed(&x)`. If it also gets something else, name the argument, as in `call("crate::can_read").arg(1)`.
- Read the code of a function before you describe it. A wrong description hides bugs. For a function of your project, write `crate::` and its full path, as in `call("crate::db::escape")`.
- If a helper takes a `true` or `false` that decides whether it is safe, use `.precise()`.
- Leave checks such as "is this in a list" to a question for the AI model.
- `Z scan . --out zeroday-out/strict --strict` ignores your descriptions. Compare it with the normal results to see what they hide.

## 3. Try it on the real fix

```bash
Z check-rule my-rule --before COMMIT_WITH_THE_BUG --after COMMIT_WITH_THE_FIX
```

It should find the bug and be quiet about the fix. If the fix added a check and left the reported line alone, the rule needs a question first.

Then scan the whole repo and read what the rule reports. If it is always right, you are done. Do not add a question.

## 4. Add a question

Only for false alarms that need judgment:

```rust
out.report(call, "unwrap can crash while serving a request").dismiss_if_yes(
    "guarded",
    "Does `function` make sure that the value in `matched` is present before unwrapping it, \
     so that this unwrap can never panic?",
);
```

The model sees `matched`, which is the reported code, and `function`, which is the function around it with the constants it uses. With `report_route`, it is every function on the way, and `entry` is the call that leads into the function with `matched`, or towards it. If data can also get there through other functions, the model cannot dismiss the issue. Comments are left out. For text from `find_text` or `comments` it sees `nearby`, the 20 lines above and below, instead of `function`. More than 12,000 characters are not sent, and the issue stays `untriaged`.

- Ask one thing that can be answered from that code alone.
- Name `matched` and `function` in the question.
- Ask for the fact that makes it safe, not whether it is a bug.
- Use `dismiss_if_no` if a no means it is safe.
- With several questions, all of them have to say that it is safe.
- The model is good at seeing whether a check is there. It is bad at numbers, such as being off by one or whether a value fits in a `u8`. Do not ask about those.
- Secrets are replaced with text such as `<hidden, 24 letters and digits>`, so do not ask whether something looks like a placeholder.

## 5. Test the question

Give the rule examples of real bugs and of safe code. Take them from real code if you can, and include bugs that look safe, such as a check on the wrong variable:

```rust
fn examples(&self) -> Vec<Example> {
    vec![
        Example::bug("guarded", "fn f() { m.get(&k).unwrap(); }").in_file("src/handlers/a.rs"),
        Example::safe("guarded", "fn f() { if m.contains_key(&k) { m.get(&k).unwrap(); } }")
            .in_file("src/handlers/a.rs"),
    ]
}
```

Add a test that every example fits the rule. It needs no key:

```rust
#[test]
fn examples_fit() {
    check(MyRule).examples_fit();
}
```

Then see what the model says:

```bash
Z check-questions --rule my-rule
```

This asks the real model, so somebody has to set `ZERODAY_API_KEY`. Do not ask for the key in a chat.

- **A hidden bug** means the question is wrong. Change it, even if it clears less.
- **Safe code that is not cleared** only costs time. Try other words, but stop after a few tries.

Small changes in wording matter a lot, so keep a few examples aside and add them last. If those go wrong, the question only fits the ones you wrote it for.

## 6. Leave it on trial

A new rule cannot dismiss anything. What it would dismiss gets the status `needs_review`. Tell the user how many examples it has and how they went, and let them decide when to return `Trust::Trusted` from `trust`. Ten real bugs with none dismissed is a good start.

```rust
fn trust(&self) -> Trust {
    Trust::Trusted
}
```

Import `Trust` and `Example` from `zeroday::sdk`. Each question needs an example of a real bug. Without one, issues with that question stay on trial.
