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

mkdir -p "$work/repo/clean" "$work/repo/sql" "$work/repo/a,b" "$work/repo/.cargo"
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
echo 'fn f(x: Option<u8>) { x.unwrap(); }' >'a,b/x|y.rs'
echo 'fn f(Query(p): Query<P>) { sqlx::query(&p.name); }' >sql/lib.rs

# What a step before gave to the next ones.
output() {
  sed -n "s/^$1=//p" "$GITHUB_OUTPUT"
}

# Runs the action like action.yml does. The output goes to files, because GitHub
# would show the errors in it as real ones.
rules=
program=
run() {
  export RULES="$rules" FOLDER="$1" FAIL_ON="$2" IS_FROM_OUTSIDE="${3-}" ZERODAY_API_KEY=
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
expect "an issue fails, and is shown at its line" 1 log "::error file=a%2Cb/x|y.rs,line=1,title=unwrap::"
expect "the summary links to the line" 1 summary "](https://github.com/me/shop/blob/abc/a%2Cb/x%7Cy.rs#L1)"
run "a,b" never
expect "never does not fail" 0 log "::warning file=a%2Cb/x|y.rs,line=1,"
run sql open
expect "an issue without an answer fails" 1 log "Set api-key"
run sql open true
expect "but not if nobody can add a key" 0 log "do not fail the job"
run "a,b" open true
expect "other issues still fail then" 1 log "::error file="
run no-such-folder open
expect "a scan that cannot start fails" 2 log "The scan did not finish"
run clean opne
expect "a typo in fail-on fails" 2 log "fail-on has to be"
rules=zerodya
run clean open
rules=
expect "a typo in rules fails" 2 log "no Cargo.toml"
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
