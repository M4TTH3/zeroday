#!/usr/bin/env bash
# Downloads the projects and Semgrep's rules, and builds zeroday.
set -euo pipefail
source "$(dirname "$0")/lib.sh"

# These change over time, so the results can too.
for pack in rust default; do
  curl -sSfL "https://semgrep.dev/c/p/$pack" -o "$dir/semgrep-rules/$pack.registry.yaml"
done

while read -r name repo before after; do
  [ -d "$dir/repos/$name" ] || git clone -q --filter=blob:none "$repo" "$dir/repos/$name"
  for version in before after; do
    [ -d "$dir/src-$name-$version" ] ||
      git -C "$dir/repos/$name" worktree add -q --detach "$dir/src-$name-$version" "${!version}"
  done
done < <(jq -r '.[] | [.name, .repo, .before, .after] | @tsv' "$here/bugs.json")

cargo build -q --release -p zeroday -p bench-rules --manifest-path "$here/../Cargo.toml"
cp "$here"/../target/release/{zeroday,bench-rules} "$dir/tools/"
