#!/usr/bin/env bash
# Scans the code, and shows the issues on GitHub.
set -euo pipefail

# Files in the scanned folder can look like a git repo, with settings that run
# something. This makes git refuse them.
git() {
  command git -c safe.bareRepository=explicit -c core.fsmonitor=false "$@"
}

mkdir -p "$RUNNER_TEMP/zeroday"
results="$(mktemp -d "$RUNNER_TEMP/zeroday/results-XXXXXX")"
{
  echo "results=$results"
  echo "name=${results##*-}"
} >>"$GITHUB_OUTPUT"

# Nobody from outside can add a key, so do not fail because of that.
cannot_ask=false
if [ -z "$ZERODAY_API_KEY" ] && [ "$IS_FROM_OUTSIDE" = true ]; then
  cannot_ask=true
fi

# Prints a commit, after getting it from GitHub if the checkout does not have it.
get_commit() {
  if ! git -C "$FOLDER" cat-file -e "$1^{commit}" 2>/dev/null; then
    git -C "$FOLDER" fetch --quiet --no-tags --depth 1 origin "$1" >&2 || return
  fi
  git -C "$FOLDER" rev-parse --verify --quiet "$1^{commit}"
}

compare=()
if [ -n "$CHANGE_BASE" ] && [ -d "$FOLDER" ] && [ "$ONLY_NEW-$ALLOW_COMMENTS" != false-right-away ]; then
  # GitHub checks out a merge of the pull request into its base, which can be newer
  # than the one in the event.
  parents="$(git -C "$FOLDER" cat-file -p "$GITHUB_SHA" 2>/dev/null | sed -n '/^$/q; s/^parent //p' || true)"
  if [ "$(wc -w <<<"$parents")" -eq 2 ] && [ "$(git -C "$FOLDER" rev-parse HEAD)" = "$GITHUB_SHA" ]; then
    CHANGE_BASE="$(head -n 1 <<<"$parents")"
  fi
  if [ "$ONLY_NEW" = true ]; then
    compare+=(--new-since "$CHANGE_BASE")
  fi
  if [ "$ALLOW_COMMENTS" = after-merge ]; then
    compare+=(--approved-in "$CHANGE_BASE")
  fi
  if ! get_commit "$CHANGE_BASE" >/dev/null; then
    echo "::error title=zeroday::Cannot get the commit before this change, to compare with. Set fetch-depth: 0 for actions/checkout."
    exit 2
  fi
elif [ "$ONLY_NEW" = true ] && [ -n "${PUSH_BASE//0/}" ]; then
  # All zeros mean that the branch is new.
  if get_commit "$PUSH_BASE" >/dev/null; then
    compare+=(--new-since "$PUSH_BASE")
  else
    echo "::warning title=zeroday::Cannot get the commit before this push, so all issues count as new."
  fi
fi

code=0
# An empty list is an error in the bash of macOS, so it needs the odd form.
"$PROGRAM" scan "$FOLDER" --out "$results" --cache "$ANSWERS" ${compare[@]+"${compare[@]}"} || code=$?
# The manifest is written last, so without it the scan did not finish. Do not only
# look at the exit code, because the main function of the rules could lose it.
manifest="$results/manifest.json"
if [ ! -f "$manifest" ]; then
  echo "::error title=zeroday::The scan did not finish. The reason is in the log."
  exit 2
fi
echo "asked=$(jq .questions.asked "$manifest")" >>"$GITHUB_OUTPUT"

if [ -z "$ZERODAY_API_KEY" ] && [ "$(jq .counts.untriaged "$manifest")" -gt 0 ]; then
  why="Set api-key to a key from openrouter.ai."
  if [ "$cannot_ask" = true ]; then
    why="GitHub gives no keys to pull requests from outside, so they do not fail the job."
  fi
  echo "::warning title=zeroday::Some issues wait for the AI model, which needs a key. $why"
fi

# Where the folder is in the repo, such as `src/`.
if ! prefix="$(git -C "$FOLDER" rev-parse --show-prefix 2>/dev/null)"; then
  prefix="$(cd "$FOLDER" && pwd)/"
  prefix="${prefix#"$PWD/"}"
fi
# What the AI model saw is long, and not needed here.
issues="$(mktemp)"
find "$results/issues" -name '*.json' -exec jq --compact-output 'del(.evidence, .route)' {} + >"$issues"
report() {
  jq --slurp --raw-output --from-file "$GITHUB_ACTION_PATH/action/report.jq" \
    --slurpfile manifest "$manifest" --arg for "$1" --arg prefix "$prefix" \
    --arg fail_on "$FAIL_ON" --argjson cannot_ask "$cannot_ask" \
    --arg code "$GITHUB_SERVER_URL/$GITHUB_REPOSITORY/blob/$GITHUB_SHA" "$issues"
}
report log
report summary >>"$GITHUB_STEP_SUMMARY"
if [ "$code" != 0 ] || [ "$(jq .rule_crashed "$manifest")" != false ]; then
  echo "::error title=zeroday::Do not trust these results, because something went wrong. The reason is in the log."
  exit 2
fi
echo "sarif=$results/zeroday.sarif" >>"$GITHUB_OUTPUT"
if [ "$(report result)" != passed ]; then
  exit 1
fi
