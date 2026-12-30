# What changed

## Next release

**Less to read.** On 20 projects that we had never looked at, the five rules of `v0.0.1` list 553 places instead of 1,085, without the AI model. On the 15 projects of the benchmark, a scan with all 15 rules costs 22 cents instead of 28 with five.

- zeroday goes more by types and imports to find out which function a call means, also for generic types.
- Each field of a struct, tuple or closure counts by itself.
- More checks count: in a variable, in a function of yours, or with a `?`. So do numbers, hashes, encoded text and the rows of a database.
- What one web handler answers does not go into the next one.
- What only is near the data does not count, such as the other parts of a tuple, or a field that your own `Debug` leaves out.
- Data in a constant or a `static` is followed.
- Functions that your own `macro_rules!` makes are followed like all others.
- More code can be read: attributes on the fields of a pattern and on parameters, `dyn 'a + Load`, and pairs in a macro such as `"name" => user.name`.
- Libraries that `cargo vendor` copied are skipped, and listed in the manifest.
- A scan gives the same result on a busy computer. Before, it could skip a large file there.
- Places that get the same data one after another are one issue.

**Ten more rules**: `open-redirect`, `huge-allocation`, `panic-on-input`, `fixed-temp-file`, `secret-in-log`, `incomplete-address-check`, `no-certificate-check`, `endless-nesting`, `send-without-bound` and `uninitialized-memory`. [What they report](docs/rules.md#the-built-in-rules)

**For your own rules**

A rule can now ask what code does, and not only what it is called. [All questions](docs/rules.md#ask-what-the-code-does)

- What runs: `is_allowed_by` finds code that also runs if a check said no. `is_always_after`, `exits_without`, `code_after`, `code_while_alive` and `conditions` know branches, loops, `return` and `?`. `always_calls` also looks into the functions that are called.
- Who calls what: `walk` gives the ways from functions to some code, or from some code up to who gets there. `possible_callers`, `possible_targets` and `args_for` are about one call. They also know your own operators, such as `a + b` with an `impl Add`, and functions that your own `macro_rules!` makes.
- Web servers: `endpoints` lists every address, with the function that answers and the layers around it.
- Values: `possible_texts` gives each text that some code can be, such as a query out of `format!`, constants and variables. `number` and `possible_numbers` give what `4 * 1024` or a constant stands for. `maximums` and `limited_numbers` find numbers with a maximum, and `compared_with` data that is compared with other data. `unwrapped` gives the `x` in `&x.clone()?`, and `made_from` gives the `b` in `let a = b`.
- Functions and types: `is_built` says whether some code is there on Windows or with a feature. `definitions`, `derives`, `attribute_args`, `docs`, `signature` and `is_exported` say more about what something is. `attributes` also gives the `#![cfg(unix)]` at the top of a file, module or function.
- Names: `is_named` and `call("reqwest::Client::get")` also find the last call in `Client::builder().timeout(x).build()?.get(url)`. They take for granted that a method of a library with an input gives the same type again. `is_surely_named` does not. The `email` in `User { email: text }` has the full name of the field, so a rule finds everybody who sets it.
- Routes: `every_source` gives one from each source, `Route::source` says where it starts, and `trusted_check_of_part` counts a check of one field for the whole struct. `safe_letters` says that a text of letters and digits is safe.
- `outline` shows how a rule sees some code.
- `type_of` knows many more types: lists such as `[u8]`, constructors such as `PathBuf::from(..)`, guards such as `std::sync::MutexGuard`, errors, `Self::Item` and own operators. `is_borrowed` tells `&Db` from `Db`, and `outer_type_of` gives the `Arc` of `Arc::new(unknown())`.
- `problems` in the manifest lists every `crate::` name that a rule asks for and that does not exist. A name that nothing can have, such as `cx.calls("a b")`, fails the test.

**What to change in rules for `v0.0.1`**

| Before | Now |
|---|---|
| `code.targets()` | `code.sure_targets()`, or `possible_targets` if the call is the problem |
| `cx.callers(function)` | `cx.sure_callers(function)`, or `possible_callers` |
| `cx.surely_reaches(function, name)` | `function.always_calls(name)`, which says no if the call is only in an `if`. If it only has to be somewhere, use `reaches` |
| `code.is_written_in("std::fs")` | `code.is_from("std::fs")` |
| `without_library_data()` | `only_named_sinks()` |
| `Kind::List` for `[item; length]` | `Kind::Repeat` |
| A place that is a sink and in `cleaned_by` was reported | It is safe |
| `call.args()[0]` | `call.arg(0)`. `cx.calls` also gives functions that are passed on, and those have no arguments |
| `must_call` and `no_call_without` | The same, but the other call has to run on every way that does not end in an error |
| `public_inputs()` | The same, but no functions in a private module that no `pub use` passes on |
| A call of an `async fn` had the type of its result | It has a `std::future::Future`. `has_type` still finds what it gives |
| `has_type("crate::Amount")` did not find `type Amount = i64;` | It does |
| `std::fs::File::open` as a sink also stood for files that are changed | Add `std::fs::File::create` for those |

**For your AI agent**

- A new skill, `judge-zeroday-issues`, goes through the list and says what is real.
- The model gets the code of each helper once, and more secrets are hidden from it.

## v0.0.1

See the [release](https://github.com/M4TTH3/zeroday/releases/tag/v0.0.1).
