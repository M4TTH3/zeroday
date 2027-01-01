# Benchmark

We scanned fifteen public Rust projects from before and after they fixed a real security bug. A tool finds a bug if it reports the right kind of problem in the right function, for the right reason. It should also stop reporting it after the fix.

**zeroday found 14 of the 15.** Its built in rules found 6, and a small rule for the project found 8 more. Semgrep and CodeQL found none.

## What this can and can't say

This isn't a ranking. We make zeroday, and fifteen bugs are few. We wanted to know which bugs general rules miss, and if a small rule for one project catches them.

- **We picked the first five by hand**, all of kinds that zeroday looks for. We changed zeroday until it found four of them, so they only show that this worked.
- **Nobody picked the other ten.** They are the newest advisories for Rust on GitHub about paths, commands, SQL and requests that link to their fix, one for each project. We made the list before any tool ran. On our first run, zeroday crashed on three of them and only found the bug in uv.
- **We learned from five of those ten, and set the other five aside.** Until that work was done, we only looked at which of them it finds, and fixed a crash in one. Later we also used them to remove false alarms.
- **Semgrep** ran with its free `rust` and `default` rules from December 2026. They have none for these kinds of bugs in Rust, so it could not find any. We didn't try the paid ones. It only read `.rs` files, and the mistake in mise is in a `.toml`.
- **CodeQL** ran with its `security-extended` queries. It has some for these kinds of bugs, but none of its reports was about one of the fifteen. For some that it missed, we only scanned the version with the bug. It had 7 GB of memory and took 2 to 64 minutes for each project, while other work ran on the same laptop.
- **Both can run your own rules too.** We only wrote some for zeroday.

## Results

| | Built in rules found | A project rule found | Missed |
|---|---|---|---|
| **The first five** | atomic-server, lemmy, sevenz-rust2 *, zip2 * | matrix-rust-sdk | |
| **Five more to learn from** | mistral.rs *, uv * | coreutils, crw, fallow | |
| **Five that we set aside** | none | mise, prompty, rmcp, surrealdb | codewhale |

The [main page](../README.md#tested-on-15-real-bugs) says what each bug is, and what its scan took and cost.

- **\* These four are still reported after the fix**, because zeroday doesn't know that the new check makes the code safe. A rule can name the check with `cleaned_by`. That leaves 4 of 20 reports for zip2, and 12 of 15 for sevenz-rust2, which don't go through the check.
- **The built in rules found none of the five that we set aside.** Some of these mistakes only make sense in one project. A general rule could find the ones in rmcp and prompty, but it would also report much more.
- **We wrote the [project rules](rules/src/lib.rs) after we knew the fix**, so it's no surprise that they find the bug. Each has about 30 lines at most, and is quiet in the same place after the fix. There is none for codewhale, because a test checks its table of commands better.
- **CodeQL also misses the first five with `--threat-model=local`**, where files and arguments count as untrusted. In atomic-server it reports the right function, but because of another input, and also after the fix. That counts as a miss, for zeroday too.
- **[Our tests](../crates/system-tests/tests/fixtures/real_bugs) have small versions of all 15 bugs**, which we wrote ourselves. If a change loses one of the 14, a test fails.

## Time, cost and noise

These are the rules of the `zeroday` program on the version with the fix. Data can get to one place in many ways, and each way is a report. "To look at" is what is left without the [`unlikely`](../docs/results.md#issues-that-are-probably-wrong) ones. The laptop has a Ryzen 7 PRO 7840U, and zeroday needed 1.2 GB of memory at most. The seconds are without the AI model.

| Project | Lines | Seconds | Reports | Places | Places to look at | Cents |
|---|--:|--:|--:|--:|--:|--:|
| matrix-rust-sdk | 309,590 | 3.1 | 279 | 7 | 3 | 0.48 |
| atomic-server | 24,509 | 0.7 | 60 | 30 | 28 | 1.39 |
| sevenz-rust2 | 8,595 | 0.1 | 15 | 3 | 3 | 0.27 |
| zip2 | 24,203 | 0.2 | 20 | 12 | 11 | 0.66 |
| lemmy | 56,259 | 0.4 | 5 | 2 | 2 | 0.21 |
| crw | 91,603 | 1.6 | 161 | 17 | 13 | 3.97 |
| fallow | 1,065,726 | 4.0 | 0 | 0 | 0 | 0 |
| uv | 546,067 | 9.8 | 574 | 239 | 19 | 1.08 |
| mistral.rs | 295,941 | 5.1 | 1,084 | 143 | 77 | 8.30 |
| coreutils | 218,166 | 0.8 | 0 | 0 | 0 | 0 |
| codewhale | 538,909 | 29.5 | 1,467 | 234 | 44 | 3.09 |
| mise | 208,266 | 2.2 | 0 | 0 | 0 | 0 |
| rmcp | 55,276 | 2.5 | 71 | 8 | 4 | 0.85 |
| prompty | 35,024 | 0.2 | 0 | 0 | 0 | 0 |
| surrealdb | 449,933 | 23.0 | 1,697 | 45 | 31 | 8.07 |
| **All** | 3,928,067 | 83 | 5,433 | 740 | 235 | 28.4 |

- **It is cheap.** The AI model got 2,418 requests about 1,171 reports, for 28 cents. A second scan asks nothing again.
- **Most reports are `unlikely`.** For 4,252, the data would need more than 50 steps, so nobody asks the model. Without those, 327 of the 740 places are left. For 494 more, the model said that the data doesn't get there, which leaves 235. Another 10 reports had no question, or too much code to ask.
- **What is left is still noisy.** AI agents read 178 of these 235 places, and 56 were worth a look. Each of our project rules reported 7 places at most. We also picked the limits with these projects, so yours can have more noise.
- **An `unlikely` one can be real.** The agents also read 105 of those places. 95 were false alarms. The other 10 were worth a look, mostly because other data gets there.
- **None of the bugs got lost, but uv was close.** There, the model was sure at four of five places that the code is safe. They stayed on the list because it could not see all of the code. For atomic-server, lemmy, mistral.rs and sevenz-rust2, it always said that the bug is there. For zip2, it said so at four of seven places.
- **It can change its mind.** We asked twice, and 1,054 of the 1,171 reports got the same status.

## Run it

You need Nix, `bwrap`, `curl`, `jq`, `python3`, GNU `time`, and about 40 GB of space. Everything goes into `~/.cache/zeroday-bench`, or into `$BENCH_DIR`.

```bash
nix develop -c bench/get.sh
nix develop -c bench/run.sh zeroday
nix develop -c bench/run.sh semgrep
nix develop -c bench/run.sh codeql
nix develop -c bench/run.sh rules
python3 -I bench/score.py
```

- `get.sh` downloads the projects and Semgrep's rules, and builds zeroday. The license of those rules does not let us keep them here.
- Put Semgrep and CodeQL in `tools/semgrep` and `tools/codeql` of that folder yourself. We used Semgrep 1.190.0 and CodeQL 2.27.7.
- `run.sh` never sends anything. For the price, we scanned each project once more with a key, and without `--no-triage`.

**CodeQL can run code of the projects it scans**, so every tool runs in a box without a network. It can read your system, but not your home folder or `/run`, and it can only change its own results. Only `cargo fetch`, which gets the dependencies, has a network. During that step, a server on your own computer can be reached too.

## Did a change break anything?

`same.sh` compares two builds of zeroday on the 77 public projects in `projects.json`. It says which ones they read in different ways, even if they report the same bugs. It never asks the AI model.

```bash
nix develop -c bench/same.sh old/zeroday target/release/zeroday
nix develop -c bench/same.sh old/zeroday target/release/zeroday bat dufs
```

Before your change, build zeroday and copy `target/release/zeroday` to `old/zeroday`. Both builds need the command `inner`, which is newer than `v0.0.1`.

It compares every file of a scan, and what `zeroday inner` writes, with a short code for each text:

| Line | What the code stands for |
|---|---|
| `order` | In which order a function runs |
| `types` | The type of each piece of code, and where calls go |
| `data` | What one rule knows about the data in a function |
| `asks` | What the AI model would be asked about a finding |

If a code is different, look at that line with both builds:

```bash
target/release/zeroday inner ~/.cache/zeroday-bench/same/code/bat --at src/main.rs:12
```

This also shows a `steps`, the core steps of the function. They are not compared, as a difference in them that matters is also one in `order` or `data`.

The first run with a build can take an hour for all projects, and up to 12 GB of memory. With a few small projects, it is about a minute.
