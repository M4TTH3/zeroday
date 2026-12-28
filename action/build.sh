#!/usr/bin/env bash
# Builds the program with the rules.
set -euo pipefail

# Settings for the code we scan could break this, or run something else. Cargo looks
# for them in the current folder.
cd "$RUNNER_TEMP"
unset CARGO_ENCODED_RUSTFLAGS
export RUSTFLAGS='' RUSTC_WRAPPER='' RUSTC_WORKSPACE_WRAPPER=''
export CARGO_TARGET_DIR="$RUNNER_TEMP/zeroday/target"
target="$(rustc +stable -vV | sed -n 's/^host: //p')"

program="$(
  cargo +stable build --release --target "$target" --manifest-path "$PROJECT/Cargo.toml" \
    --message-format json-render-diagnostics |
    jq -r 'select(.reason == "compiler-artifact") | .executable // empty'
)"
if [ ! -f "$program" ]; then
  echo "::error title=zeroday::The project in the rules folder has to build one program, and not none or several."
  exit 2
fi
echo "program=$program" >>"$GITHUB_OUTPUT"
