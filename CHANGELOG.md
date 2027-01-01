# What changed

## Next release

**Less to read.** On 22 projects that we had never looked at, the five rules of `v0.0.1` list 134 places instead of 294, without the AI model. On the 15 projects of the benchmark, a scan with all 15 rules costs 14 cents in total, instead of 28 with five. It leaves 183 places to read instead of 235, and all known bugs are still in there.

- zeroday goes more by types and imports to find out which function a call means, also for generic types.
- Each field of a struct, tuple or closure counts by itself, also if the value is in a map.
- More checks count: in a variable, in a function of yours, or with a `?`. So do numbers, hashes, encoded text and the rows of a database.
- What one web handler answers does not go into the next one.
- What only is near the data does not count, such as the other parts of a tuple, or a field that your own `Debug` leaves out.
- Nothing is left of a list that a library fills again, as in `random.fill_bytes(&mut key)`.
- Data in a constant or a `static` is followed.
- Data that a method with a `&self` puts into a `DashMap`, a `RefCell` or an `ArcSwap` is followed.
- A write goes only where it lands. After `app.store().add(name)`, only the `store` has the name, a clone keeps its own texts, and `users.get_mut(&id)?.name = name` changes no other field.
- Data is followed into the `From` that runs behind `row.into()`.
- What a `stream!` hands out in a loop is followed.
- Functions that your own `macro_rules!` makes are followed like all others, and so is the value that such a macro gives back.
- Code under `#[cfg(unix)]` and under `#[cfg(windows)]` is followed for each system by itself.
- More code can be read: attributes on the fields of a pattern and on parameters, `dyn 'a + Load`, and pairs in a macro such as `"name" => user.name`.
- Libraries that `cargo vendor` copied are skipped, and listed in the manifest.
- A scan gives the same result on a busy computer. Before, it could skip a large file there.
- Places that get the same data one after another are one issue.

A scan takes longer than with `v0.0.1`: 189 seconds instead of 137 for six large projects.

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

A rule can now ask what code does, and not only what it is called. All of these are in [Ask what the code does](docs/rules.md#ask-what-the-code-does).

| Question | Ask with |
|---|---|
| Does this only run after a check said yes? | `is_allowed_by`, `is_always_after`, `check.if_it_says(false)` |
| Does this call always happen, also before each error? | `always_calls` for a check, `always_tries` for cleaning up |
| Which code runs while a lock or a transaction is alive? | `code_while_alive` |
| How does this function or loop end? | `ways_out`, `is_error`, `ends_well`, `possible_statuses`, `exit.value()` |
| Did this go well before? | `is_after_success_of`, `failed_before` |
| What happens to this value? | `value_ends`, `made_from`, `made_from_error`, `field_values` |
| How large or small can this number be? | `maximums`, `minimums`, `comparisons` |
| Does this list have an item with this index? | `maximum.fits_in(list)` |
| What can this text be? | `possible_texts` |
| Which ways lead from here to there? | `walk`, `impls_of`, `in_trait` |
| What can a visitor see or send? | `endpoints`, `value_of(endpoint.handlers())`, `through_errors` |
| Are these two the same? | `is_same_value`, `is_same_variable` |
| What is around this code? | `package`, `comments`, `has_attribute` |

A changed variable can be a sink too. Data can also come from every number out of a file or a connection with `numbers_read()`, and go through a field that one function fills and another one reads with [`through_fields()`](docs/rules.md#data-in-fields). `limited_numbers` and `limited_texts` make data safe that only does harm if there is a lot of it.

To guess less, use `is_surely_named` and `sure_targets` for what makes code fine, and `is_named` and `possible_targets` for what may be a problem. The manifest lists every `crate::` name that does not exist, and `scan --rule my-rule` runs one rule alone.

**For libraries that zeroday does not know**

Say once what the calls of a library do, and every rule that follows data knows it. Start the program with `zeroday::run_with(rules, [my_library()])`. A rule can also ask for all calls that do something, in any library, with `calls_that(SEND_REQUEST)`. [How that works](docs/rules.md#say-what-a-library-does)

A library file can also say what code a macro stands for, as in `.macro_means("billing::check!($ok, $message..)", "if !$ok { return Err($message); }")`. Then such a check counts like the `if` with its `return`. [How to write it](docs/rules.md#say-what-a-macro-means)

**For your AI agent**

- A new skill, `describe-a-library`, reads a library and writes such a file with a test.
- A new skill, `judge-zeroday-issues`, goes through the list and says what is real.
- The model gets the code of each helper once, and more secrets are hidden from it.

## v0.0.1

See the [release](https://github.com/M4TTH3/zeroday/releases/tag/v0.0.1).
