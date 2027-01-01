#!/usr/bin/env bash
# scripts/clean.sh [DAYS]: deletes what cargo built, but did not use in the last 3 days. Cargo
# never does this by itself, and it builds again what is missing.
set -euo pipefail
shopt -s nullglob
cd "$(dirname "$0")/.."

days="${1:-3}"
if ! [[ "$days" =~ ^[0-9]+$ ]]; then
    echo "not a number of days: $days" >&2
    exit 2
fi
if ! [ -d target ]; then
    echo "there is no target folder"
    exit
fi

before="$(du -sk target | cut -f1)"
# The second one of each pair is for programs that the tests build, in target/template. Only
# what has a fingerprint is whole. Cargo before 1.100 uses other folders, which stay.
for folder in target/{,*/}*/build/*/*/fingerprint/ target/{,*/}*/incremental/*/; do
    folder="${folder%fingerprint/}"
    # A search that fails ends the script here, so it never counts as "not used".
    used="$(find "$folder" -type f -atime "-$days" -print -quit)"
    if [ -z "$used" ]; then
        rm -rf -- "$folder"
    fi
done
after="$(du -sk target | cut -f1)"
echo "target had $((before / 1024)) MB, and has $((after / 1024)) MB now"
