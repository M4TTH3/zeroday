#!/usr/bin/env bash
# run.sh TOOL [PROJECT..]: scans both versions of each project with one tool.
# VERSIONS=before skips the version with the fix. If a tool misses the bug, that one tells us
# nothing. LIMIT is the longest time for the queries of CodeQL, one hour if you don't say.
set -uo pipefail
source "$(dirname "$0")/lib.sh"

tool=$1
shift
# Not every project has a rule of its own.
projects=${*:-$(jq -r --arg tool "$tool" \
  '.[] | select($tool != "rules" or .rule) | .name' "$here/bugs.json")}

run_zeroday() {
  timed scan offline "$dir/tools/zeroday" scan "$1" --out "$2" --no-triage
}
# The rules in bench/rules, which were written after the bugs were fixed.
run_rules() {
  timed scan offline "$dir/tools/bench-rules" scan "$1" --out "$2" --no-triage
}
run_semgrep() {
  timed scan offline "$dir/tools/semgrep/bin/semgrep" scan --metrics=off \
    --disable-version-check --config "$dir/semgrep-rules/rust.registry.yaml" \
    --config "$dir/semgrep-rules/default.registry.yaml" --include '*.rs' --json -o "$2.json" "$1"
}
run_codeql() {
  local q=$dir/tools/codeql/codeql db folder
  db=$dir/db/codeql/$(basename "$2")
  # Not every project has its Rust code at the top.
  folder=$(jq -r --arg name "$name" '.[] | select(.name == $name) | .folder // "."' "$here/bugs.json")
  # Only this step has a network.
  timed fetch online cargo fetch --manifest-path "$1/$folder/Cargo.toml" &&
    timed read offline "$q" database create "$db" --overwrite --language=rust --build-mode=none \
      --source-root="$1" --threads=8 --ram=7000 &&
    timed scan offline timeout "${LIMIT:-1h}" "$q" database analyze "$db" \
      codeql/rust-queries:codeql-suites/rust-security-extended.qls --format=sarif-latest \
      --output="$2.sarif" --threads=8 --ram=7000 --no-print-diagnostics-summary
}

# timed STEP online|offline PROGRAM ARGS: also saves the seconds, and the memory of
# the largest process.
timed() {
  local step=$1 net=$2
  shift 2
  box "$net" "$tool" time -f '%e s, %M KB' -o "$log.$step.time" "$@"
}

mkdir -p "$dir/out/$tool/log"
for name in $projects; do
  for version in ${VERSIONS:-before after}; do
    id=$name-$version
    out=$dir/out/$tool/$id
    log=$dir/out/$tool/log/$id
    # Otherwise the score would count an old result if the tool fails now.
    rm -rf "${out:?}" "$out.json" "$out.sarif" "$log".*
    "run_$tool" "$dir/src-$id" "$out" &> "$log.log"
    echo "$tool $id: exit $?, $(cat "$log".*.time | paste -sd ';')"
  done
done
