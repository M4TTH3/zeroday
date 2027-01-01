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

Use a `Decision` from `zeroday::rules` if the rule bans something, or is about who may use what, a function everybody has to call, a call that needs another one with it, a name, or a length. It only needs an entry in `zeroday/src/main.rs`. `SRC/crates/zeroday/src/rules/decision.rs` explains every check.

Then go to step 3. If no commit broke the decision, scan the repo, and test the decision on bad code with `check(decision).file(path, code).finds(1)`. Look at `problems` in the manifest too. It lists layers, folders in `in_files` and names with `crate::` that do not exist, but not a typo in the name of a library.

For anything else, copy `zeroday/src/rules/no_exit.rs`, then add the new rule to `zeroday/src/rules/mod.rs` and `zeroday/src/main.rs`. If somebody deleted that file, it is also in `SRC/template/src/rules`.

It may report too much, but it must not miss anything. Write the tests first, with `check(Rule).file(path, code).finds(count)`.

To find code, with `cx` from `check_file` or `check_project`:

| You need | Use |
|---|---|
| Calls to a function, under any import name, also if it is passed on | `cx.calls("sqlx::query")` |
| Calls to a method, whatever the type | `cx.method_calls("unwrap")` |
| Every use of a library or module | `cx.uses_of("stripe")` |
| Every function, type, macro or comment | `cx.functions()`, `cx.types()`, `cx.macros("println")`, `cx.comments()`. If an own macro makes a type, `name()` of a field is `$field`, and only `full_names()` has the real names |
| Anything else | `cx.find(..)` with `code.kind()` |
| A function or type of your own by its name | `cx.definitions_of("crate::db::save")`, or `cx.has_name(..)` to only see if it exists |
| Every `impl` of a trait | `cx.impls_of("crate::jobs::Job")` in `check_project`. `block.self_type()` is the type it is for, and `block.interface()` the trait |
| Text in any kind of file | `cx.find_text("migrations/*.sql", "DROP TABLE")` |

To ask about a piece of code:

| You want to know | Use |
|---|---|
| Whether it has a name, or is in a module | `code.is_named("crate::db::save")`, `code.is_in("crate::db")`. `code.is_from("std::fs")` is for everything that comes from there. `is_surely_named` is for names that make code fine |
| Its parts, and what is around it | `code.args()`, `code.arg(0)`, `code.receiver()`, `code.parts()` for the fields of a type and what is in a tuple, `code.inside()`, `code.function()`, `code.self_type()`, `code.parent()`, `code.around()` |
| The parts of a function or type | `function.params()`, `result()`, `body()`, `signature()`, `is_async()`, `is_unsafe()`, `line_count()`, `constant.value()` |
| What a type, field or function in a macro of your own is in each call of it, such as the `$field: $ty` for `config!(Mail { host: String })` | `code.macro_versions()`, each with `name()`, `full_names()`, `outer_type_of()`, `has_type_inside("String")` and `call()`. All other code has one version, itself |
| Whether others can use it | `code.is_exported()`, or `is_public()` for only the word `pub` |
| What it derives, and what attributes and comments say | `ty.derives("Serialize")`, `code.has_attribute("deprecated")`, `code.attribute_args("serde")`, `code.attribute_value("serde", "rename")`, `code.docs()`, `code.comments()`, or `code.comments_above()` without those beside it |
| Whether it is there on Windows, or with a feature, or is test code | `code.is_built(on_windows)`, or a closure of your own for a feature. `code.is_test()` |
| Its package, with what the `Cargo.toml` says | `code.package()` with `name()`, `folder()`, `features()` and `dependencies()`, or `cx.packages()` for all of them |
| Whether two pieces of code are ever in one build, so not one for Windows and one for Linux | `one.is_built_with(other)` |
| A word in a name, such as `password` in `AdminPassword` | `words(code.name())` |
| What is in quotes, or the values in the text of a `format!` | `code.quoted()`, `code.format_parts()` |
| Every text that it can be, such as a query out of `format!`, constants and variables | `code.possible_texts()`, with `{?}` for what nobody can know. A rule can compare with `UNKNOWN` |
| The number that `4 * 1024` or a constant stands for | `code.number()`, or `code.possible_numbers()` if there are several, as in a `match` or for a constant with one for each system. An input of a private function has the numbers that its calls give |
| The ends of `..200`, and whether it is `..=200` | `code.range_ends()`, `code.range_includes_end()` |
| Whether it is the same value as other code, such as `from_secs(60)` and `from_secs(MINUTE)` | `a.is_same_value(b)`, with `None` if nobody can know |
| What a field has in a struct, also through a constructor such as `Limits::new(x)` | `limits.field_values("delay")` |
| Whether it has a type | `code.has_type("crate::Db")`, or `has_type_inside` to also find `Option<&Db>` |
| Its type, or `None` if nobody can tell what its methods do | `code.type_of()`, or `code.outer_type_of()` to get the `Arc` of `Arc::new(unknown())`. `cx.definitions_of_type(&ty)` is where that type is written. A slice or an array is called `(list)`, and `(A, B)` is a `(tuple)` |
| Whether it is only a reference, as in `tx: &mut Tx` | `code.is_borrowed() == Some(true)` |
| Where a variable comes from, where else it is used, and what can change it | `code.created_by()`, `code.variable_uses()`, `code.variable_changes()`. `code.made_from()` is the `b` in `let a = b`, `if let Some(a) = b`, `match b { a => .. }` and `b.map(\|a\| ..)`. `code.made_from_error()` only is for the `e` in `Err(e)` and `map_err(\|e\| ..)` |
| A value without `&`, `*`, `?`, `.unwrap()`, `.clone()`, `.as_str()` and the like | `code.unwrapped()`, or `code.without_casts()` to leave out `as u64` too |
| The function or type behind a name in the code | `code.definitions()` |

To ask what runs. Each has two kinds of answers, and the wrong kind hides bugs. If a call makes the code fine, use what is sure, such as `always_calls`. If it is the problem, use what is possible, such as `reaches`:

| You want to know | Use |
|---|---|
| Whether some code only runs if a check said yes, such as a permission | `code.is_allowed_by("crate::auth::may_delete")`, also with the check in a helper. For more than a name, `cx.checks(..).allow(code)`. It does not see what the check was asked about |
| Whether some code only runs if a call gave no error, such as a change of a cache after one of the database | `code.is_after_success_of("crate::db::save")`, or `cx.successes(..).allow(code)` for more than a name |
| Which calls gave an error each time some code runs | `code.failed_before()`. A `None` is no error, as at the end of `while let Some(job) = jobs.pop()`. For that, see `conditions()` |
| What always runs before some code | `code.is_always_after(is_check)`. `is_check` can be `\|other\| other.is_call_to("crate::check")`, or `always_calls` to also find the call in a helper. It does not matter what the other call says |
| Whether a function or call always does something that has to go well, such as a check | `code.always_calls("crate::auth::check")`, or `cx.always(..).done_by(code)` for more than a name. It counts from where somebody looks at the error. So give all code to it, as in `is_always_after(\|code\| code.always_calls(..))`, and not only calls. After `let r = check(user); delete(); r?;`, it is the last `r`, and too late for the `delete()`. A call does not count if nobody looks at its error, as in `let _ = check(user);`, or if it is `async` and nobody waits for it. A `false` or `None` that nobody looks at does count, so use `is_allowed_by` for such a check |
| Whether it always tries something, such as to clean up with `let _ = remove_file(path);` | `code.always_tries("std::fs::remove_file")`, or `cx.always(..).also_if_it_fails()` for more than a name. A helper has to do it before each error too. Never for a check, or for something that has to be there, such as a line in the audit log |
| What a function can end up calling | `function.reaches("sqlx::query")`, or `route_to` for the way there |
| Which functions a call goes to | `call.possible_targets()`, `call.sure_targets()`, `call.goes_to(function)`. One from a trait can have no `body()` |
| The method in the trait, for one in an `impl` of your own trait | `method.in_trait()`, which often has the docs |
| Who calls a function, and what they give it | `function.possible_callers()` or `sure_callers`, then `call.args_for(function)` |
| Who gets to a function that code can call without its name, such as the `from` in `x.into()` and `x?` | `function.possible_callers()`, or `cx.walk().down_to(\|code\| code.goes_to(function).is_some())`. Questions by name do not find these, such as `reaches`, `always_calls` and `cx.calls("crate::Id::from")` |
| The calls that lead from functions to some code, or from some code up to who gets there | `cx.walk().down_to(..).shortest_from(function)` or `cx.walk().up_from(..)`. `stop_at` says where not to look, and `at_least(Certainty::Sure)` leaves out calls that are not sure |
| Which arms of a `match` can take a variant | `one_match.arms_for("crate::Error::Io")`. `arms_for_others()` has the ones that also take a new variant, such as `_` |
| What decides whether some code runs, such as an `if` around it or a `return` above it | `code.conditions()` |
| What somebody forgot on one of the ways out of a function | `code.exits_without(..)`, or `block.always_leaves()` if there is no way out below it. `exit.code` is all of `return x`, and `exit.value()` only the `x`. Leave out the ones with `exit.is_error()`. For what only has to happen if a visitor got what they wanted, keep only `exit.ends_well()`, which also leaves out answers such as `StatusCode::NOT_FOUND`. Never use that one for a `commit`, a lock or a log of what was done, because those also count if a handler refuses |
| What is known about a value where somebody uses it, such as `<= MAX` after `if MAX < count { return; }` | `count.comparisons()`, with the value always on the left. `least()`, `most()` and `allows(0)` read the numbers. If something can change the value on the way, also a method that nobody knows, it is not in the list. Take it for one place, for `!=` and in `check_file`. It does not look into a function such as `check(count)?` |
| Whether two pieces of code name the same variable or field | `a.is_same_variable(b)`, also after `let a = &b;`. Do not compare the text, because two variables can have one name. After `let a = b;`, use `is_same_value` |
| Whether a no of a check ends the function, or what still runs after it | `check.if_it_says(false).exits_without(\|code\| code == check)`, or `code_after(..)` there. In a loop, the check can run again and say yes, so stop at it. It knows `?`, `!`, guards, `let ok = check()`, functions of the project such as `ensure(ok)?` and more. If `is_known()` is `false`, it could not follow the answer and may give too many ways, so do not report those. That is so for a `lib::check(key)?;` without a known type, `lib::ensure(ok)?`, a branch of `select!`, a macro of yours that can `return`, an answer that picks another value, such as a role, and an answer in a field, a list, a tuple, a `Cell` or a variable that changes, as in `if check() { ok = true; }`. It looks into a function that gets the answer, but not into the ones that this one calls |
| Which HTTP status an answer has | `exit.possible_statuses()`, for the exits from `handler.exits_without(\|_\| false)`. `None` if the code does not say it, as for a `Json(x)`. It also knows a status in a field, as in `AppError::not_found("..").into_response()`, but not for an `Err(..)` with an error of the project |
| What can run before or after some code, or while a lock is held | `code.code_before(..)`, `code.code_after(..)`, `lock.code_while_alive()`. `code.is_await()` is for `.await`, `join!` and `select!` |
| What can leave a loop or a block | `one_loop.ways_out()` has each `break`, `return`, `?` and macro such as `bail!`, with its kind |
| What happens to a value in the end, such as a task or a transaction | `spawn.value_ends()` says for each way if it is dropped, given to a call, returned or in a field. `value_ends_without(..)` leaves out the ways where somebody ended it, and `value_uses()` has all code with this value |
| What is written first | `a.is_written_before(b)`. It is only about the text, so mostly you want one of the others |

To look at the whole project, in `check_project`. They are too slow to ask again for each file:

| You need | Use |
|---|---|
| Data that gets from one place to another | `cx.taint(..)`, see below |
| Every address of a web server, with its method, the function that answers, and the layers around it | `cx.endpoints()`, see "Look at every address" in `SRC/docs/rules.md` |
| Whether one of those needs a login | `endpoint.is_behind("crate::auth::require_login")` for a layer, and `endpoint.has_input("crate::auth::User")` for an input |
| More about one of those | `endpoint.method()`, `path()`, `pattern()`, `handlers()`, `layers()`, `server()`. If it is not sure, `possible_layers()` and `is_served()` say so |
| Where a number has a maximum, as after `if count > MAX { return; }` or in `for i in 0..count` | `cx.maximums()`, or `cx.limited_numbers()` for `cleaned_by`. Each says `number()`, `by()`, `fits_in(list)` for an index, and the `uses()`. Take this and `cx.minimums()` to find out whether a number is fine. They also know `check(count)?`, `count.min(MAX)`, variables that get the number, an `if` that gives it, and what every caller of a private function makes sure of |
| Where a number has a minimum or is not zero, as after `if count == 0 { return; }` or `if names.is_empty() { return; }` | `cx.minimums()`, with `is_not_zero()` for a division |
| Where a text or a list is not too long, as after `if name.len() > MAX { return; }` | `cx.limited_texts()` for `cleaned_by`, which has the lists too, but not a short list with long items, such as a `Vec<String>`. For that one, or if the maximum is not written in the code, as in `self.max_count()`, take `lists()` of that one in `cx.maximums()`. For a list that is not empty, as `names[0]` needs it, take `lists()` of each one in `cx.minimums()` that `is_not_zero()` |
| Where a value is compared with data of the visitor, such as the owner of an invoice | `cx.compared_with(..)`, for `trusted_check_of_part` |
| Recursion, and modules that need each other | `cx.call_loops()`, or `call_loops_through` for only some calls, and `cx.module_loops("crate")` |

To report the calls that lead to a problem, use `out.report_route(&Route::new([call, problem]), "message")`.

To see how code looks as a tree, run `Z outline 'text[..200]'`, or `Z outline src/main.rs:12` for a line of a file.

Names of your own code start with `crate::` in a rule. `code.full_names()` gives the name of the package instead, or `my_app` in a test. Do not compare them as text. Use `code.is_named("crate::db::save")`.

What a macro of your own makes comes only once in `cx.types()` and `cx.functions()`, however often somebody calls the macro. Its `name()` is the one in the macro, such as `$name`. So ask `is_named` or `full_names()`, which know the names from all calls.

Many of these take a name. A single name such as `lock` fits more than a full one such as `crate::db::Store::lock`:

| | With a single name | Use it for |
|---|---|---|
| `cx.calls(name)`, `code.is_named(name)` | Everything whose full name ends with it. For a method, only if the type of `x` in `x.lock()` is known | What may be a problem |
| `cx.method_calls(name)`, `code.is_call_to(name)` | Every method called that, whatever the type is. `code.is_call()` is for any call | What may be a problem, if nobody knows the type |
| `code.is_surely_named(name)` | The same as `is_named`, but never a guess | What makes code fine |
| `code.always_calls(name)`, `code.always_tries(name)`, `code.is_allowed_by(name)`, `code.is_after_success_of(name)` | Every call and method called that, also in a helper | What makes code fine |

Each of these has more in its docs, such as what it does not know. To read them, look for the name with `grep -rn "pub fn is_allowed_by" SRC/crates/zeroday-sdk/src`. Every `Kind` is in `SRC/crates/zeroday-ast/src/kind.rs`, and `SRC/crates/system-tests/src/shop.rs` has complete rules.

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

Everything here comes from `zeroday::sdk`. "Follow data" in `SRC/docs/rules.md` explains what zeroday knows and misses, `SRC/crates/zeroday-flow/src/taint.rs` every setting, and `sql.rs`, `path.rs` and `command.rs` in `SRC/crates/zeroday/src/rules` are complete rules.

If a built-in rule only misses a function of this project, do not write a new one. Adjust it in `zeroday/src/main.rs`, after `use zeroday::rules::Adjust;`:

```rust
SqlInjection.with_taint(|_, taint| taint.sink(call("crate::db::run_raw").arg(0))),
```

If its message is wrong then, for example because of another source, add `.with_message("...")`.

A source, a sink or something that makes data safe can be:

| You mean | Use |
|---|---|
| A function or macro | `call("crate::db::run")`, `call("tracing::info!")` |
| A method, whatever the type | `method("execute")` |
| A field | `field("crate::User::email")`. As a source, this is also every value with a `User` in it, if all of it goes into code that zeroday cannot read. If that is too much, use `any_of(cx.find(..))` for the places that read it |
| Every call that does something, in any library. Only a sink | `calls_that(SEND_REQUEST)`, also with `RUN_SQL`, `READ_FILE`, `WRITE_FILE` and `RUN_PROGRAM` |
| Code that you find yourself | `any_of(cx.find(..))`, or `value_of(..)` for what a function returns or a call gives back |

In a sink, `call("sqlx::query").arg(0)` means only the first argument. The `x` in `x.execute()` does not count, unless you write `method("execute").receiver()`.

These can only be a source:

| You mean | Use |
|---|---|
| What a visitor of a website sends | `web_request_params()` |
| A whole number out of a file, a connection or bytes, as in `r.read_u32::<LE>()`, `data.get_u8()` and `u32::from_be_bytes(..)` | `numbers_read()`, or `numbers_read().larger_than(65_535)` if small ones do no harm |
| An input with some type, also inside of another one such as `Option<&SignedJson>` | `input_of_type("crate::web::SignedJson")` |
| The inputs of functions that you find yourself | `inputs_of(functions)` |
| Everything that others can give to your library | `public_inputs()` |

- The sink has to be the place that does harm. Dangerous functions of the same kind in known libraries are added for you.
- Report every route that you get. To leave some out, change the source or the sink.
- A sink can have several routes, but two sources that meet, as in `format!("{a}{b}")`, can share one. For one from every source, such as a list of all fields that end up in a log, add `.every_source()`, and see `route.source()`.
- In a library, one function can put data into a field that another one reads, such as `Header::read` and `Header::size`, and only its users call both. The same goes for the state of a web server: `main` makes an `App`, and a handler gets it as `State<App>`. Add `.through_fields()` to follow that too. It finds more, but also more that is wrong, and takes longer. It does not know the fields of a whole value that `serde_json::from_str(&text)` makes. If a library only borrows a client, as in `Token { text: code.exchange(&client) }`, the token does not count as the client. If you still get routes from a guess to a guess, only report those with few `route.guesses()`.
- Read the routes. If many have the same guess in `note`, describe that function. If it is from a library, the skill `describe-a-library` next to this one tells all rules about it. For one rule, use `.cleaned_by(..)` if its result is safe, or `.only_passes(call(..).arg(1))` if only that argument reaches the result.
- Use `.trusted_check(..)` for a function that says whether a value is safe, such as `is_allowed(&x)`. If it also gets something else, name the argument, as in `call("crate::can_read").arg(1)`. It does not take a comparison such as `count > 0`. For that, take the `uses()` of each of the `cx.minimums()` that `is_not_zero()`, and give them to `.cleaned_by(value_of(fine))` if there are any.
- Read the code of a function before you describe it. A wrong description hides bugs. For a function or method of your project, write `crate::` and its full path, as in `call("crate::db::escape")` or `call("crate::Text::clean")`. A short name, and `method("clean")`, do not make data safe if they are your own. For a method, the type of `x` in `x.clean()` has to be written down in the code.
- A typo finds nothing, and that looks like good news. So look at `problems` in the manifest, or `check(Rule).file(path, code).problems()` in a test. They list names of this project that do not exist, but not a typo in the name of a library or in `method`. So also test the rule on code that it has to find. One test with code for every name is enough. If it has no code for what makes data safe, use `source_and_sink_problems()`.
- If a helper takes a `true` or `false` that decides whether it is safe, use `.precise()`.
- It knows that a value is safe after `if ALLOWED.contains(&x)`, `x == "name"`, `matches!` or a `match`, if the values are written in the code. That can also be in a function of the project, as in `if !is_known(&x) { return; }` or `check(&x)?`. Leave other checks, such as a list from a database, to a question for the AI model.
- If a number only does harm when it is large, add `.cleaned_by(value_of(cx.limited_numbers()))`. It is then safe after `if count > MAX { return; }` or `check(count)?`, and in `count.min(MAX)`. This does not count if the maximum is a variable or more than 1 GB, or for `if count * 4 > MAX` when that can be too large for the type of `count`. With a `u32`, `u64::from(count) * 4` has enough room. If a text or a list only does harm when it is long, use `cx.limited_texts()` in the same way.
- What is in an `Err` is left out. If your rule is about that too, such as one about what a visitor can read with `value_of(endpoint.handlers())`, add `.through_errors()`. The text of an own error only has what `#[error("..")]` or its `Display` shows, but `{e:?}` has all of it.
- If a text is harmless when it only has letters, digits and a few characters, name those with `.safe_letters("_")`. Then `x.chars().all(|c| c.is_alphanumeric() || c == '_')` counts as a check, and so does a `filter` like it.
- `Z scan . --out zeroday-out/strict --strict` ignores your descriptions. Compare it with the normal results to see what they hide.

## 3. Try it on the real fix

```bash
Z check-rule my-rule --before COMMIT_WITH_THE_BUG --after COMMIT_WITH_THE_FIX
```

If the rule has a question, somebody has to set `ZERODAY_API_KEY` for this. Do not ask for the key in a chat.

If no commit ever fixed such a bug, look for the one that added it. The code before it is as good as a fix, so use `--before COMMIT --after COMMIT~1`. If the code was always like this, your tests and the scan have to be enough.

It should find the bug and be quiet about the fix. Issues that are `unlikely` do not count. If the bug itself is `unlikely`, name a closer `source`, or raise `max_steps` with `with_limits`. If the fix added a check and left the reported line alone, the rule needs a question first.

Then scan the whole repo with `Z scan . --out zeroday-out --rule my-rule`, and read what the rule reports. If the scan is slow, look at the `seconds` of the rule in `manifest.json`. If it is always right, you are done. Do not add a question.

If a rule that follows data has hundreds of issues, and most of them go through many guesses, first describe the functions that the guesses are about. Then lower `max_steps`, as in `MyRule.with_limits(|limits| limits.max_steps(20))`. Longer ways are then `unlikely`. They are not gone, but a real bug can be one of them.

The scan also reads `zeroday/src`. If a rule reports something there, leave it out with `.except_in("zeroday")`, or with `leave_out("zeroday", plugins![..])` for all rules.

## 4. Add a question

Only for false alarms that need judgment:

```rust
out.report(call, "unwrap can crash while serving a request").dismiss_if_yes(
    "guarded",
    "Does `function` make sure that the value in `matched` is present before unwrapping it, \
     so that this unwrap can never panic?",
);
```

What the model sees:

| Name | What it is |
|---|---|
| `matched` | The reported code |
| `function` | The function around it, with the constants it uses. For a route from `taint`, its last three functions. For a route of calls, every function on the way |
| `steps`, `entry` | With `report_route`: every step on the way, and the call that leads to `matched` |
| `called` | The code of another function, macro or type, if the model asks for it |
| `nearby` | The 20 lines above and below, instead of `function`, for `find_text` and `comments` |

It sees no comments. If something does not fit or cannot be shown, the issue is not dismissed. `docs/results.md` in the zeroday repo has the details.

For a route from `taint`, zeroday also asks on its own whether the route is wrong. If the model says so, or if the route has more than 50 steps, the issue is `unlikely`. That does not depend on your question, and it also happens while the rule is on trial. `docs/rules.md` in the zeroday repo says how to change these limits.

- Ask one thing that can be answered from that code and the functions it uses.
- Name `matched` and `function` in the question.
- Say when it is safe, as in "Each of these is enough: the code stops for `..`, it only keeps letters, or ...". A bare "Is this safe?" clears far less.
- Then name what looks safe and is not, as in "`starts_with` without `canonicalize` is not enough".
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
- **Safe code that is not cleared** only costs time. Try other words, but stop after a few tries. If it says `depends on is_safe`, other words do not help. The model needs that function and could not see it, for example because the example only declares it in a trait. Add its code to the example. (A function that is not in the example counts as one from a library.)

Small changes in wording matter a lot, so keep a few examples aside and add them last. If those go wrong, the question only fits the ones you wrote it for.

## 6. Leave it on trial

A new rule cannot dismiss anything. What it would dismiss gets the status `needs_review`. Tell the user how many examples it has and how they went, and let them decide when to return `Trust::Trusted` from `trust`. Ten real bugs with none dismissed is a good start.

```rust
fn trust(&self) -> Trust {
    Trust::Trusted
}
```

Import `Trust` and `Example` from `zeroday::sdk`. Each question needs an example of a real bug. Without one, issues with that question stay on trial.
