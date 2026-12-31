# What changed

## Next release

**Less to read.** On 20 projects that we had never looked at, the five rules of `v0.0.1` list 553 places instead of 1,085, without the AI model. On the 15 projects of the benchmark, a scan with all 15 rules costs 22 cents instead of 28 with five.

- zeroday goes more by types and imports to find out which function a call means, also for generic types.
- Each field of a struct, tuple or closure counts by itself.
- More checks count: in a variable, in a function of yours, or with a `?`. So do numbers, hashes, encoded text and the rows of a database.
- What one web handler answers does not go into the next one.
- What only is near the data does not count, such as the other parts of a tuple, or a field that your own `Debug` leaves out.
- Nothing is left of a list that a library fills again, as in `random.fill_bytes(&mut key)`.
- Data in a constant or a `static` is followed.
- Data that a method with a `&self` puts into a `DashMap`, a `RefCell` or an `ArcSwap` is followed.
- Functions that your own `macro_rules!` makes are followed like all others.
- More code can be read: attributes on the fields of a pattern and on parameters, `dyn 'a + Load`, and pairs in a macro such as `"name" => user.name`.
- Libraries that `cargo vendor` copied are skipped, and listed in the manifest.
- A scan gives the same result on a busy computer. Before, it could skip a large file there.
- Places that get the same data one after another are one issue.

**What to change in rules for `v0.0.1`**

| Before | Now |
|---|---|
| `code.targets()` | `code.sure_targets()`, or `possible_targets` if the call is the problem |
| `cx.reaches(function, name)`, `cx.route_to(function, name)` | `function.reaches(name)`, `function.route_to(name)` |
| `cx.surely_reaches(function, name)` | `function.always_calls(name)`, which says no if the call is only in an `if`, or if nobody looks at its error, as in `let _ = check();`. To clean up, use `always_tries(name)`. If it only has to be somewhere, use `reaches` |
| `code.is_written_in("std::fs")` | `code.is_from("std::fs")` |
| `without_library_data()` | `only_named_sinks()` |
| `Kind::List` for `[item; length]` | `Kind::Repeat` |
| A place that is a sink and in `cleaned_by` was reported | It is safe |
| `name()` of an input was empty | It is the name of its variable, so `find` by a name also gives the inputs that are called so |
| `call.args()[0]` | `call.arg(0)`. `cx.calls` also gives functions that are passed on, and those have no arguments |
| `must_call` and `no_call_without` | The same, but the other call has to run on every way that does not end in an error. One that comes first, and one for `must_call`, does not count if nobody looks at its error |
| `public_inputs()` | The same, but no functions in a private module that no `pub use` passes on |
| A call of an `async fn` had the type of its result | It has a `std::future::Future`. `has_type` still finds what it gives |
| `has_type("crate::Amount")` did not find `type Amount = i64;` | It does |
| `std::fs::File::open` as a sink also stood for files that are changed | Add `std::fs::File::create` for those |

**Ten more rules**: `open-redirect`, `huge-allocation`, `panic-on-input`, `fixed-temp-file`, `secret-in-log`, `incomplete-address-check`, `no-certificate-check`, `endless-nesting`, `send-without-bound` and `uninitialized-memory`. [What they report](docs/rules.md#the-built-in-rules)

**For your own rules**

A rule can now ask what code does, and not only what it is called. [All questions](docs/rules.md#ask-what-the-code-does)

- What runs: `is_allowed_by` finds code that also runs if a check said no. `is_always_after`, `exits_without` and `code_while_alive` know branches, loops, `return` and `?`. `check.if_it_says(false)` has only the ways after a no, also through your own `ensure(ok)?` or `.or_deny()?`, and `is_known()` is `false` if it cannot follow the answer. `walk` gives the ways from one function to another, also through `x.into()` and `x?`, and `at_least` says how sure each call has to be. `impls_of` finds every `impl` of a trait, and `in_trait` the method in the trait for one in an `impl`. `always_calls` is for a check, so it counts from where somebody looks at its error. With `try_join!(check(user), delete())?`, that is too late. `let _ = check(user);` does not count, and neither does an `async` check that nobody waits for. `always_tries` and `cx.always(..).also_if_it_fails()` are for code that cleans up. They also count a call that fails, but it has to be there before each error too. `is_error` finds the ways that end with an error or a panic, `ends_well` also leaves out the ones where a web handler refuses, and `possible_statuses` has the number, also if the status is in a field of your own error. `exit.value()` is what the function gives there.
- How code ends: `ways_out` lists every `break`, `return` and `?` that leaves a loop or block. `is_after_success_of` and `failed_before` know if a call went well before some code runs. A `None` is no error there. `arms_for_others` finds the arm of a `match` for all variants that nobody names.
- What happens to a value: `value_ends` says if it is dropped, returned, given to a call or put in a field. This and `code_while_alive` also follow a value out of a `match` or a `select!`. `made_from` also works for the variable of a closure or an arm, and `made_from_error` says if that is the error.
- Where data comes from: `numbers_read()` is a source for every number out of a file, a connection or bytes. `through_fields()` also follows data that one function puts into a field and another one reads, as in a library, or with the state of a web server such as `State<App>`. [How it works](docs/rules.md#data-in-fields)
- What a value is: `possible_texts` reads the query out of `format!`, constants and variables. `maximums` and `minimums` find how large or small a number can be, also through a helper such as `check(count)?`. `limited_numbers` and `limited_texts` make data safe that only does harm if there is a lot of it. `count.comparisons()` has what the code around it says, such as `<= MAX`, with the value always on the left and only as long as nothing can change it, and `is_same_variable` compares two names, also after `let a = &b;`. `type_of` knows many more types, such as those of files, programs, pointers, what tokio gives, and the errors of sqlx, rusqlite and tokio_postgres. For diesel, that is only so for a query that starts with `diesel::`, such as `diesel::insert_into(users)`, and not for `users.load::<User>(db)`. `is_same_value` compares two values, and `field_values` finds what a constructor of yours puts in a field.
- What is around code: `package` gives the package with its features and dependencies, `comments` those beside the code, and `has_attribute` any attribute.
- What a web server does: `endpoints` lists every address, with the function that answers and the layers around it, also through your own functions around a `get(load)`. [What a visitor can read](docs/rules.md#what-a-visitor-can-read) is `value_of(endpoint.handlers())`, and with `through_errors` that is also what is in an `Err`. The text of your own error only has what its `#[error("..")]` or `Display` shows.
- Less guessing: `is_surely_named` and `sure_targets` are for what makes code fine, `is_named` and `possible_targets` for what may be a problem. `problems` in the manifest lists every `crate::` name that does not exist. It also says if a `trusted_check` got something like `count > 0`, which makes nothing safe.
- `scan --rule my-rule` only runs one rule, and the manifest says how many seconds each rule took.
- A changed variable can be a sink. `left -= 4` reads the old value, and `left = 4` does not.
- `is_allowed_by` also says yes after `check(user).unwrap()` and `.expect(..)`, because nothing runs after a panic.

**For your AI agent**

- A new skill, `judge-zeroday-issues`, goes through the list and says what is real.
- The model gets the code of each helper once, and more secrets are hidden from it.

## v0.0.1

See the [release](https://github.com/M4TTH3/zeroday/releases/tag/v0.0.1).
