#!/usr/bin/env bash
# Tests the action without GitHub. Needs rustup and jq.
set -euo pipefail

GITHUB_ACTION_PATH="$(cd "$(dirname "$0")/.." && pwd)"
export GITHUB_ACTION_PATH
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
export RUNNER_TEMP="${RUNNER_TEMP:-$work}" RUNNER_OS="${RUNNER_OS:-Linux}" RUNNER_ARCH="${RUNNER_ARCH:-X64}"
export GITHUB_OUTPUT="$work/output" GITHUB_STEP_SUMMARY="$work/summary"
export GITHUB_SERVER_URL=https://github.com GITHUB_REPOSITORY=me/shop GITHUB_SHA=abc

mkdir -p "$work/repo/clean" "$work/repo/sql" "$work/repo/long" "$work/repo/a,b" "$work/repo/.cargo"
cd "$work/repo"
# Settings for the scanned code must not reach the scanner.
export RUSTFLAGS="--no-such-flag" RUSTC_WRAPPER=no-such-program
cat >.cargo/config.toml <<'TOML'
[build]
rustc-wrapper = "no-such-program"
target = "no-such-target"
[target."cfg(unix)"]
runner = "true"
TOML
echo 'pub fn f() {}' >clean/lib.rs
echo 'fn f(Query(p): Query<P>) { std::process::Command::new(&p.name); }' >'a,b/x|y.rs'
echo 'fn f(Query(p): Query<P>) { sqlx::query(&p.name); }' >sql/lib.rs
# Data that takes far too many steps.
{
  echo 'fn f(Query(a0): Query<P>) {'
  for n in {1..60}; do echo "let a$n = a$((n - 1));"; done
  echo 'sqlx::query(&a60); }'
} >long/lib.rs

# What a step before gave to the next ones.
output() {
  sed -n "s/^$1=//p" "$GITHUB_OUTPUT"
}

# Runs the action like action.yml does. The output goes to files, because GitHub
# would show the errors in it as real ones.
rules=
program=
only_new=true
allow_comments=after-merge
change_base=
push_base=
run() {
  export RULES="$rules" FOLDER="$1" FAIL_ON="$2" IS_FROM_OUTSIDE="${3-}" ZERODAY_API_KEY=
  export ONLY_NEW="$only_new" ALLOW_COMMENTS="$allow_comments" CHANGE_BASE="$change_base" PUSH_BASE="$push_base"
  : >"$GITHUB_OUTPUT"
  : >"$GITHUB_STEP_SUMMARY"
  code=0
  steps >"$work/log" 2>&1 || code=$?
}
steps() {
  "$GITHUB_ACTION_PATH/action/prepare.sh" || return
  PROJECT="$(output project)" "$GITHUB_ACTION_PATH/action/build.sh" || return
  PROGRAM="${program:-$(output program)}" ANSWERS="$(output answers)" "$GITHUB_ACTION_PATH/action/scan.sh"
}

expect() {
  local what="$1" wanted_code="$2" file="$3" text="$4"
  if [ "$code" != "$wanted_code" ] || ! grep -qF -- "$text" "$work/$file"; then
    echo "FAILED: $what. Exited with $code, not $wanted_code, or $file does not have: $text"
    sed 's/^/  /; s/::/: :/' "$work/log" "$work/summary"
    exit 1
  fi
  echo "ok: $what"
}

run clean open
expect "clean code passes" 0 summary "Issues: 0."
run "./a,b/" open
expect "an issue fails, and is shown at its line" 1 log "::error file=a%2Cb/x|y.rs,line=1,title=command-injection::"
expect "there is a file for the Security tab" 1 output "/zeroday.sarif"
expect "the summary links to the line" 1 summary "](https://github.com/me/shop/blob/abc/a%2Cb/x%7Cy.rs#L1)"
run "a,b" never
expect "never does not fail" 0 log "::warning file=a%2Cb/x|y.rs,line=1,"
run sql open
expect "an issue without an answer fails" 1 log "Set api-key"
run sql open true
expect "but not if nobody can add a key" 0 log "do not fail the job"
run long needs_review
expect "an unlikely issue does not fail" 0 summary "Issues: 0. Probably wrong, and only in the results: 1."
run "a,b" open true
expect "other issues still fail then" 1 log "::error file="
# Nobody would see the letter in this name, and GitHub would make a link out of the rest.
mkdir odd
echo 'fn f() { let x = 1 }' >"odd/www.example.com"$'\xe2\x80\x8b'".rs"
run odd open
expect "a file name is no link" 0 summary "- \`www.example.com?.rs\` could not read line 1"
run no-such-folder open
expect "a scan that cannot start fails" 2 log "The scan did not finish"
run clean opne
expect "a typo in fail-on fails" 2 log "fail-on has to be"
rules=zerodya
run clean open
rules=
expect "a typo in rules fails" 2 log "no Cargo.toml"
only_new=yes
run clean open
only_new=true
expect "a typo in only-new fails" 2 log "only-new has to be"
allow_comments=never
run clean open
allow_comments=after-merge
expect "a typo in allow-comments fails" 2 log "allow-comments has to be"
# Like rules with a main function that loses the exit code.
printf '#!/bin/sh\nexit 0\n' >"$work/lost"
chmod +x "$work/lost"
program="$work/lost"
run clean open
program=
expect "a scan without results fails" 2 log "The scan did not finish"
git init --quiet "$work/repo"
cd "$work"
run repo/a,b open
expect "links start at the top of the git repo" 1 summary "/blob/abc/a%2Cb/x%7Cy.rs#L1)"

# A pull request, the way actions/checkout gets it. It only has the newest commit,
# which merges the request into the base.
export GIT_CONFIG_GLOBAL="$work/gitconfig"
git config --global user.name test
git config --global user.email test@localhost
git config --global init.defaultBranch main
git config --global protocol.file.allow always
save() {
  git -C "$work/origin" add --all
  git -C "$work/origin" commit --quiet --message change
  git -C "$work/origin" rev-parse HEAD
}
issue='fn f(Query(p): Query<P>) { std::process::Command::new(&p.name); }'
git init --quiet "$work/origin"
# GitHub allows this too.
git -C "$work/origin" config uploadpack.allowAnySHA1InWant true
echo "$issue" >"$work/origin/old.rs"
first="$(save)"
git -C "$work/origin" checkout --quiet -b request
echo "pub fn f() {}" >"$work/origin/fine.rs"
save >/dev/null
git -C "$work/origin" checkout --quiet main
# This one came to the base after the pull request was made.
echo "$issue" >"$work/origin/later.rs"
base="$(save)"
merge() {
  git -C "$work/origin" checkout --quiet --detach main
  git -C "$work/origin" merge --quiet --no-edit request
  GITHUB_SHA="$(git -C "$work/origin" rev-parse HEAD)"
  git -C "$work/origin" checkout --quiet request
  rm -rf "$work/checkout"
  git init --quiet "$work/checkout"
  git -C "$work/checkout" remote add origin "file://$work/origin"
  git -C "$work/checkout" fetch --quiet --depth 1 origin "$GITHUB_SHA"
  git -C "$work/checkout" checkout --quiet FETCH_HEAD
}
merge
change_base="$first"
run checkout open
expect "old issues do not fail a pull request" 0 summary "Issues: 2, 0 of them new since ${base:0:7}."
expect "but they are listed" 0 summary "Issues that were there before: 2"
only_new=false
run checkout open
only_new=true
expect "they fail if you say so" 1 log "::error file=old.rs"

echo "$issue // zeroday: allow(command-injection) it is fine" >"$work/origin/new.rs"
save >/dev/null
merge
run checkout open
expect "a pull request cannot ignore its own issue" 1 log "::error file=new.rs,line=1,title=command-injection::a request chooses which program to run (a comment ignores this, but"
allow_comments=right-away
run checkout open
allow_comments=after-merge
expect "it can if you say so" 0 summary "Issues: 2, 0 of them new"

# Files that look like a git repo, with settings that run a program.
mkdir -p "$work/origin/sub/objects" "$work/origin/sub/refs"
echo "ref: refs/heads/main" >"$work/origin/sub/HEAD"
touch "$work/origin/sub/objects/x" "$work/origin/sub/refs/x"
printf '[core]\n\tbare = true\n[remote "origin"]\n\turl = .\n\tuploadpack = "touch %s; false"\n' \
  "$work/hacked" >"$work/origin/sub/config"
save >/dev/null
merge
run checkout/sub open
if [ -e "$work/hacked" ]; then
  echo "FAILED: a program from the scanned folder ran"
  exit 1
fi
expect "a folder that looks like a git repo is refused" 2 log "Set fetch-depth: 0"
git -C "$work/origin" rm --quiet -r sub
save >/dev/null

merge
git -C "$work/checkout" remote remove origin
run checkout open
expect "a base that is missing fails" 2 log "Set fetch-depth: 0"

change_base=
push_base="$first"
merge
run checkout open
expect "a push only counts what it adds" 1 log "::error file=later.rs"
expect "and comments count there" 1 summary "Issues: 2, 1 of them new since ${first:0:7}."
push_base=0000000000000000000000000000000000000000
run checkout open
expect "a new branch counts everything" 1 summary "Issues: 2."
push_base=1111111111111111111111111111111111111111
run checkout open
expect "so does a push without its base" 1 log "all issues count as new"
