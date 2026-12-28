#!/usr/bin/env bash
# Scans the code, and shows the issues on GitHub.
set -euo pipefail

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

code=0
"$PROGRAM" scan "$FOLDER" --out "$results" --cache "$ANSWERS" || code=$?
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
report() {
  find "$results/issues" -name '*.json' -exec cat {} + |
    jq --slurp --raw-output --from-file "$GITHUB_ACTION_PATH/action/report.jq" \
      --slurpfile manifest "$manifest" --arg for "$1" --arg prefix "$prefix" \
      --arg fail_on "$FAIL_ON" --argjson cannot_ask "$cannot_ask" \
      --arg code "$GITHUB_SERVER_URL/$GITHUB_REPOSITORY/blob/$GITHUB_SHA"
}
report log
report summary >>"$GITHUB_STEP_SUMMARY"
if [ "$code" != 0 ] || [ "$(jq .rule_crashed "$manifest")" != false ]; then
  echo "::error title=zeroday::Do not trust these results, because something went wrong. The reason is in the log."
  exit 2
fi
if [ "$(report result)" != passed ]; then
  exit 1
fi
