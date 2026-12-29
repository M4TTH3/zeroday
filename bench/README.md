# Benchmark

Fifteen real security bugs in fifteen public Rust projects. Each tool scans the version with
the bug and the version with the fix. A tool finds a bug if it reports the right kind of
problem in the right function, for the right reason. It should also stop reporting it after
the fix.

## What this can and can't say

We make zeroday, and fifteen bugs are few. So this isn't a ranking. We wanted to know two
things: which bugs do general rules miss, and can a small rule for one project catch them?

- **The first five** were picked by hand, all of kinds that zeroday looks for. We changed
  zeroday until it found four of them, so they only show that this worked.
- **The other ten** nobody picked by hand. They are the newest advisories for Rust on GitHub
  about paths, commands, SQL and requests that link to their fix, one for each project. We made
  the list before any tool ran. On our first run, zeroday crashed on three of them and only found
  the bug in uv. Then we learned from five and set the other five aside. Until that work was
  done, we only looked at which of those five it finds, and fixed a crash in one. Later we also
  used them to remove false alarms.
- Semgrep ran with its free `rust` and `default` rules from December 2026. They have none for
  these kinds of bugs in Rust, so it could not find any. We didn't try the ones that you pay
  for. It only read `.rs` files, and the mistake in mise is in a `.toml`.
- CodeQL ran with its `security-extended` queries and 7 GB of memory. It has queries for these
  kinds of bugs, but none of its reports was about one of the fifteen. It took 2 to 64 minutes
  for each project, while other work ran on the same laptop. For some that it missed, we only
  scanned the version with the bug.
- Semgrep and CodeQL can run your own rules too. We only wrote some for zeroday.

## Results

| Project | The mistake | Semgrep | CodeQL | zeroday | A rule for the project | Seconds | Cents |
| --- | --- | --- | --- | --- | --- | --- | --- |
| **The first five** | | | | | | | |
| matrix-rust-sdk | text from a caller becomes SQL | - | - | - | found | 2.2 | 0 |
| atomic-server | saved text becomes a file path | - | - | found | | 0.8 | 0.21 |
| sevenz-rust2 | a name in an archive becomes a path | - | - | found * | | 0.1 | 0.03 |
| zip2 | links in an archive get around a check | - | - | found * | | 0.3 | 0.05 |
| lemmy | text from a query in an address that the server asks | - | - | found | | 0.5 | 0.02 |
| **Five more to learn from** | | | | | | | |
| crw | the browser follows redirects without a check | - | - | - | found | 0.5 | 0 |
| fallow | a check forgets that `.*` also matches `..` | - | - | - | found | 4.4 | 0 |
| uv | a check of a path forgets `C:` on Windows | - | - | found * | | 12 | 0.08 |
| mistral.rs | an address in a request can also be a file | - | - | found * | | 5.9 | 0.17 |
| coreutils | `/../` gets around `--preserve-root` | - | - | - | found | 1.0 | 0 |
| **Five that we set aside** | | | | | | | |
| codewhale | a list of safe commands has some that start others | - | - | - | - | 33 | 0.72 |
| mise | a project can choose the shell that runs | - | - | - | found | 3.1 | 0 |
| rmcp | the client asks any address that a server names | - | - | - | found | 1.2 | 0 |
| prompty | a prompt file can include any other file | - | - | - | found | 0.2 | 0 |
| surrealdb | a check of a redirect forgets the port | - | - | - | found | 8.3 | 0 |

A `-` is a miss. The column for the project's rule is empty if the built in rules find the bug,
so we wrote none. The time and the price are for the scan that finds the bug, or for the built in
rules if none does. The rules for projects ran all eight at once, and never ask the AI model.
With a `*`, zeroday still reports it after the fix, because it doesn't know that the new check
makes it safe. A rule can name the check with `cleaned_by`. That leaves 4 of 20 reports for zip2,
and 12 of 15 for sevenz-rust2. The others don't go through the check.

The built in rules found **none of the five that we set aside**. Some of these mistakes only make
sense in one project, such as a setting without `global_only = true`. Others are more common. A
general rule could find the ones in rmcp and prompty, but it would also report much more.

**The rules for a project are in [`rules/src/lib.rs`](rules/src/lib.rs).** We wrote them after
we knew the fix, so it's no surprise that they find the bug. Each has about 30 lines at most, and
is quiet in the same place after the fix. For codewhale we have none. Its mistake is in a table
of commands, and a test checks that better.

**Small versions of all 15 bugs are part of our tests**, in
[`real_bugs`](../crates/system-tests/tests/fixtures/real_bugs). We wrote that code ourselves, with
the same mistakes, so if a change loses one of the 14 that we find, a test fails.

CodeQL also misses the first five if files and arguments count as untrusted, which it can do
with `--threat-model=local`. In atomic-server it does report the right function, but because of
another input, and also after the fix. So that counts as a miss, and we count for zeroday in the
same way.

## Time, cost and noise

This is zeroday with its built in rules, on the version with the fix. It ran on a laptop with a
Ryzen 7 PRO 7840U and needed 1.7 GB of memory at most. Reports of `unwrap`, which is only an
example, are left out. Often there are several ways to the same place, and each one is a report.

| Project | Lines | Seconds | Reports | Places | Questions | Price in cents |
| --- | --- | --- | --- | --- | --- | --- |
| matrix-rust-sdk | 309,590 | 3.9 | 293 | 7 | 16 | 0.09 |
| atomic-server | 24,509 | 0.8 | 62 | 30 | 42 | 0.19 |
| sevenz-rust2 | 8,595 | 0.1 | 15 | 3 | 15 | 0.04 |
| zip2 | 24,203 | 0.3 | 20 | 12 | 20 | 0.08 |
| lemmy | 56,259 | 0.5 | 5 | 2 | 5 | 0.02 |
| crw | 91,603 | 1.9 | 161 | 17 | 4 | 0.01 |
| fallow | 1,065,726 | 5.3 | 0 | 0 | 0 | 0 |
| uv | 546,067 | 13 | 950 | 239 | 15 | 0.08 |
| mistral.rs | 295,941 | 6.2 | 990 | 143 | 43 | 0.17 |
| coreutils | 218,166 | 1.1 | 0 | 0 | 0 | 0 |
| codewhale | 538,909 | 34 | 1,468 | 234 | 185 | 0.72 |
| mise | 208,266 | 3.0 | 0 | 0 | 0 | 0 |
| rmcp | 55,276 | 2.8 | 64 | 8 | 1 | under 0.01 |
| prompty | 35,024 | 0.3 | 0 | 0 | 0 | 0 |
| surrealdb | 449,933 | 26 | 1,729 | 45 | 3 | 0.02 |
| **All** | 3,928,067 | 99 | 5,757 | 740 | 349 | 1.4 |

**It is cheap.** All 15 projects have 3.9 million lines, and the questions for the AI model cost
1.4 cents together. The answers are saved, so a second scan asks nothing again. The seconds are
without the questions. The 42 of atomic-server took one or two more.

**The model helps with what it gets to see.** It was sure that 171 of its 349 questions are about
false alarms. We did not check all of those. The rules are still on trial, so it dismissed none of
them, and only marked them for review. Of the bugs that zeroday finds, it was asked about four.
For atomic-server, sevenz-rust2 and lemmy, it always said that the bug is there. For zip2 it said
so at three of seven places, and would have dismissed two. After the fix of sevenz-rust2, it was
sure that 13 of the 15 reports there are fine now.

**But it doesn't get to see most of it.** For 5,309 of the 5,757 reports, the way from where the
data comes from to where it does harm was too long. Nearly always it had more than 50 steps, and
in the others there was too much code around the steps. zeroday doesn't ask then, and the reports
stay on the list. That includes the bugs in uv and mistral.rs. So on a large project, the built in
rules are noisy. A rule for one project isn't: each of ours reported 7 places at most.

## Run it

You need Nix, `bwrap`, `curl`, `jq`, `python3`, GNU `time`, and about 40 GB of space.
Everything goes into `~/.cache/zeroday-bench`, or into `$BENCH_DIR`.

```bash
nix develop -c bench/get.sh
nix develop -c bench/run.sh zeroday
nix develop -c bench/run.sh semgrep
nix develop -c bench/run.sh codeql
nix develop -c bench/run.sh rules
python3 -I bench/score.py
```

`run.sh` never sends anything. For the price, we scanned each project once more with a key, and
without `--no-triage`.

`get.sh` downloads the projects and Semgrep's rules, and builds zeroday. It does not install
Semgrep or CodeQL. Put them in `tools/semgrep` and `tools/codeql` there. We used Semgrep 1.190.0
and CodeQL 2.27.7. We do not keep Semgrep's rules here, because their license does not allow it.

CodeQL can run code of the projects it scans. So every tool runs in a box without a
network. It can read your system, but not your home folder or `/run`, and it can only
change its own results. The one step with a network is `cargo fetch`, which gets the
dependencies. During that step, a server on your own computer can be reached too.
