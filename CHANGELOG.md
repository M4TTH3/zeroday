# What changed

## Next release

**Less to read.** On 20 projects that we had never looked at, the five rules of `v0.0.1` list 553 places instead of 1,085, without the AI model. On the 15 projects of the benchmark, a scan with all 15 rules costs 22 cents instead of 28 with five.

- zeroday goes more by types and imports to find out which function a call means, also for generic types.
- Each field of a struct, tuple or closure counts by itself.
- More checks count: in a variable, in a function of yours, or with a `?`. So do numbers, hashes, encoded text and the rows of a database.
- What one web handler answers does not go into the next one.
- Libraries that `cargo vendor` copied are skipped, and listed in the manifest.
- Places that get the same data one after another are one issue.

**Ten more rules**: `open-redirect`, `huge-allocation`, `panic-on-input`, `fixed-temp-file`, `secret-in-log`, `incomplete-address-check`, `no-certificate-check`, `endless-nesting`, `send-without-bound` and `uninitialized-memory`. [What they report](docs/rules.md#the-built-in-rules)

**For your own rules**

- A rule can ask who calls a function, and make its own routes.
- `safe_letters` says that a text of letters and digits is safe.
- `outline` shows how a rule sees some code.
- A sink that names only `std::fs::File::open` now finds only files that are read. Add `std::fs::File::create` for those that are changed.

**For your AI agent**

- A new skill, `judge-zeroday-issues`, goes through the list and says what is real.
- The model gets the code of each helper once, and more secrets are hidden from it.

## v0.0.1

See the [release](https://github.com/M4TTH3/zeroday/releases/tag/v0.0.1).
