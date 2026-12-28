---
name: write-zeroday-rule
description: Write or change a zeroday rule in this repo, with or without a question for the AI model. Use it when somebody wants to catch a kind of bug, or enforce a decision about the code.
---

# Write a zeroday rule

Work from the top of the repo. In the commands below, `Z` stands for `cargo run --release --manifest-path zeroday/Cargo.toml --`.

## 1. Start from real code

Find a commit that fixed this kind of bug. If there is none, write down three pieces of bad code and three of good code that look alike.

If nothing in the code tells the bad from the good, it will not make a good rule. Say so and stop.

## 2. Write the rule

Copy `zeroday/src/rules/no_exit.rs`, then add the new rule to `zeroday/src/rules/mod.rs` and `zeroday/src/main.rs`.

It may report too much, but it must not miss anything. Write the tests first, with `check(Rule).file(path, code).finds(count)`.

| You need | Use |
|---|---|
| Calls to a function, under any import name | `cx.calls("sqlx::query")` |
| Calls to a method, whatever the type | `cx.method_calls("unwrap")` |
| Every use of a library or module | `cx.uses_of("stripe")` |
| Recursion, or what a function ends up calling | `cx.call_loops()`, `cx.reaches(function, name)` |
| Text in any kind of file | `cx.find_text("migrations/*.sql", "DROP TABLE")` |
| Anything else | `cx.find(...)` with `code.kind()`. `code.outline()` shows how code looks as a tree |

`call_loops`, `reaches` and `find_text` need `check_project`. Use `check_file` for the rest.

Run the tests:

```bash
cargo test --manifest-path zeroday/Cargo.toml
```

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

The model only sees `matched`, which is the reported code, and `function`, which is the code around it. In files that are not Rust it sees `nearby` instead of `function`.

- Ask one thing that can be answered from that code alone.
- Name `matched` and `function` in the question.
- Ask for the fact that makes it safe, not whether it is a bug.
- Use `dismiss_if_no` if a no means it is safe.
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

```bash
Z check-questions --rule my-rule
```

This asks the real model, so somebody has to set `ZERODAY_API_KEY`. Do not ask for the key in a chat.

- **A hidden bug** means the question is wrong. Change it, even if it clears less.
- **Safe code that is not cleared** only costs time. Try other words, but stop after a few tries.

Small changes in wording matter a lot, so keep a few examples aside and add them last. If those go wrong, the question only fits the ones you wrote it for.

## 6. Leave it on trial

A new rule cannot dismiss anything. What it would dismiss gets the status `needs_review`. Tell the user how many examples it has and how they went, and let them decide when to return `Trust::Trusted` from `trust`. Ten real bugs with none dismissed is a good start.
