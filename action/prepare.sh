#!/usr/bin/env bash
# Checks the settings, and finds the project to build.
set -euo pipefail

fail() {
  echo "::error title=zeroday::$1"
  exit 2
}

case "$FAIL_ON" in
  open | needs_review | never) ;;
  *) fail "fail-on has to be open, needs_review or never" ;;
esac
case "$ONLY_NEW" in
  true | false) ;;
  *) fail "only-new has to be true or false" ;;
esac
case "$ALLOW_COMMENTS" in
  after-merge | right-away) ;;
  *) fail "allow-comments has to be after-merge or right-away" ;;
esac
if [ -n "$RULES" ] && [ ! -f "$RULES/Cargo.toml" ]; then
  fail "there is no Cargo.toml in the folder that rules names. Is it a typo, or is actions/checkout missing?"
fi
for tool in git jq rustup; do
  command -v "$tool" >/dev/null || fail "this runner has no $tool, which zeroday needs"
done
rustup toolchain install stable --profile minimal --no-self-update

# The hash of what comes in. Not every system has sha256sum.
digest() {
  git hash-object --stdin
}
start="zeroday-$RUNNER_OS-$RUNNER_ARCH-$(rustc +stable -vV | digest)-"
if [ -z "$RULES" ]; then
  project="$GITHUB_ACTION_PATH/crates/zeroday"
  # All of the code. Cargo compares dates to see what changed, and an older version
  # would look unchanged, so a similar build is no help.
  files="$(find "$GITHUB_ACTION_PATH/crates" "$GITHUB_ACTION_PATH/Cargo.lock" -type f | LC_ALL=C sort)"
  similar=
else
  project="$(cd "$RULES" && pwd)"
  # The rules can be part of a larger project.
  top="$(cd "$RUNNER_TEMP" && cargo +stable locate-project --workspace --message-format plain --manifest-path "$project/Cargo.toml")"
  files="$project/Cargo.toml"$'\n'"$top"
  if [ -f "${top%.toml}.lock" ]; then
    files+=$'\n'"${top%.toml}.lock"
  fi
  similar="$start"
fi
code="$(while IFS= read -r file; do cat "$file"; done <<<"$files" | digest)"

cargo_home="${CARGO_HOME:-$HOME/.cargo}"
{
  echo "project=$project"
  echo "key=$start$code"
  echo "similar=$similar"
  echo "answers=$RUNNER_TEMP/zeroday/answers"
  echo "built<<END"
  echo "$RUNNER_TEMP/zeroday/target"
  echo "$cargo_home/registry/index"
  echo "$cargo_home/registry/cache"
  echo "$cargo_home/git/db"
  echo "END"
} >>"$GITHUB_OUTPUT"
