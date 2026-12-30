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

- A rule can ask who calls a function, and make its own routes.
- `possible_texts` gives each text that some code can be, such as a query out of `format!`, constants and variables.
- `unwrapped` gives the `x` in `&x.clone()?`, and `made_from` gives the `b` in `let a = b`.
- `number` gives what `4 * 1024` or a constant stands for. `possible_numbers` gives all of them if a constant has one for each system or feature.
- `is_built` says whether some code is there on Windows or with a feature. `derives`, `attribute_args`, `docs`, `signature`, `is_exported` and `definitions` say more about what a function or type is.
- `compared_with` finds where data is compared with other data, and `trusted_check_of_part` counts such a check for the whole struct.
- `every_source` gives a route from each source, and `Route::source` says where it starts. If a function has too many, each sink keeps one first.
- `cleaned_by` goes before a sink, so a place that is both is safe.
- `[item; length]` is a `Kind::Repeat` now, and no longer a `Kind::List` with two items.
- `endpoints` lists every address of a web server, with the function that answers and the layers around it.
- `safe_letters` says that a text of letters and digits is safe.
- `limited_numbers` finds numbers with a maximum, as after `if count > MAX { return; }`, and `maximums` says more about each.
- `cx.walk()` follows calls from a function to some code, or from some code up to who gets there. `stop_at` says where not to look.
- `conditions` gives all that has to be so for some code to run, as after `if !user.is_admin() { return; }`.
- New questions about the order in which code runs: `is_always_after` for a check that has to come first, `exits_without` for what somebody forgot on a way out, and `code_while_alive` for what runs while a lock is held. With `always_calls`, a check in a helper counts too.
- `is_written_before` says what comes first in the text of a function. On `main`, it was called `is_before` for a while.
- `sure_targets` also knows your own operators, such as `a + b` with an `impl Add`.
- `outline` shows how a rule sees some code.
- `type_of` knows many more types: lists such as `[u8]`, constructors such as `PathBuf::from(..)`, guards such as `std::sync::MutexGuard`, errors, `Self::Item` and own operators. A call of an `async fn` gives a `std::future::Future` now. `has_type` still finds what it gives.
- `attributes` also gives the `#![cfg(unix)]` at the top of a file, module or function.
- `is_named` and `call("reqwest::Client::get")` also find the last call in `Client::builder().timeout(x).build()?.get(url)`. They take for granted that a method of a library with an input gives the same type again. `is_surely_named` does not, and such a call is never a sure target.
- The `email` in `User { email: text }` and `let User { email, .. } = user` has the full name of the field, so a rule finds everybody who sets it.
- `is_from("std::fs")` also works in a module with `use super::*`.
- An `impl Load for Vec<u8>` does not count for a `Vec<User>`, and a variable of `select!` has the type after the `.await`.
- `is_borrowed` tells `&Db` from `Db`, and `outer_type_of` gives the `Arc` of `Arc::new(unknown())`.
- `has_type("crate::Amount")` also finds `type Amount = i64;`.
- `without_library_data` is now called `only_named_sinks`.
- A sink that names only `std::fs::File::open` now finds only files that are read. Add `std::fs::File::create` for those that are changed.

**For your AI agent**

- A new skill, `judge-zeroday-issues`, goes through the list and says what is real.
- The model gets the code of each helper once, and more secrets are hidden from it.

## v0.0.1

See the [release](https://github.com/M4TTH3/zeroday/releases/tag/v0.0.1).
