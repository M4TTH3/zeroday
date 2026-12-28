# Benchmark

Five real security bugs in public Rust projects. Each tool scans the version with the
bug and the version with the fix, with the rules it comes with. A tool finds a bug if
it reports the right kind of problem in the right function, for the right reason. It
should also stop reporting it after the fix.

## What this can and can't say

We make zeroday, and we picked these five, all of kinds that it looks for. So this
isn't a ranking, and five bugs are too few for one. Semgrep's free rules for Rust have
none for these kinds at all. We made the list from the GitHub advisories before any
tool ran. After the first run we made it stricter: `through` in `bugs.json` says what a
report has to be about.

## The first run

Before we changed anything, with the number of reports for the version with the bug.

| Project | Bug | zeroday | Semgrep | CodeQL |
| --- | --- | --- | --- | --- |
| matrix-rust-sdk | text from a caller in SQL | missed, 9,218 | missed, 64 | missed, 65 |
| atomic-server | saved text as a file path | found, but also after the fix, 118 | missed, 15 | missed, 10 |
| sevenz-rust2 | a name in an archive as a path | missed, 39 | missed, 1 | missed, 10 |
| zip2 | links in an archive | missed, 5 | missed, 18 | missed, 32 |
| lemmy | text in the address of a request | missed, 10 | missed, 0 | missed, 1 |

CodeQL also misses all five if files and arguments count as untrusted, which it can do
with `--threat-model=local`.

## After we learned from it

These bugs led to two new rules and many fixes. So this only shows that the fixes work,
not how good zeroday is on code it has never seen. For that we need new bugs, from
advisories that nobody picks by hand.

| Project | zeroday now | Reports |
| --- | --- | --- |
| matrix-rust-sdk | missed. The text comes from a caller of the library, not from a request | 1,465 |
| atomic-server | found, and gone after the fix | 178 |
| sevenz-rust2 | found, but also after the fix, because we don't recognize their new check | 54 |
| zip2 | reports the lines that make the links, but also after the fix, for the same reason | 20 |
| lemmy | found, and gone after the fix | 15 |

Most of those reports are `unwrap`, which is not a security rule. No model looked at
them. In a real scan it reads the ones of the security rules, and clears many that are
false.

In matrix-rust-sdk, the 359 others all start at one small server for logging in. We
see a value with several parts as one, so if one part is from a visitor, all are.

The largest project has 310,000 lines. zeroday takes 3 seconds for it, Semgrep 23, and
CodeQL 8 minutes.

We used Semgrep 1.190.0 with the packs `rust` and `default`, and CodeQL 2.27.7 with
`rust-security-extended`, both in December 2026.

## Run it

You need Nix, `bwrap`, `curl`, `jq`, `python3`, GNU `time`, and about 25 GB of space.
Everything goes into `~/.cache/zeroday-bench`, or into `$BENCH_DIR`.

```bash
nix develop -c bench/get.sh
nix develop -c bench/run.sh zeroday
nix develop -c bench/run.sh semgrep
nix develop -c bench/run.sh codeql
python3 -I bench/score.py
```

`get.sh` downloads the five projects and Semgrep's rules. It does not install Semgrep
or CodeQL. Put them in `tools/semgrep` and `tools/codeql` there. We do not keep
Semgrep's rules here, because their license does not allow it.

CodeQL can run code of the projects it scans. So every tool runs in a box without a
network. It can read your system, but not your home folder or `/run`, and it can only
change its own results. The one step with a network is `cargo fetch`, which gets the
dependencies. During that step, a server on your own computer can be reached too.
