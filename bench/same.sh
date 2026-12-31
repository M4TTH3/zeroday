#!/usr/bin/env bash
# same.sh OLD NEW [PROJECT..]: says whether two builds of zeroday understand code in the same way.
# It compares every result of a scan, and what zeroday knows about each function. A build only
# reads a project once, so the next comparison with it is faster. JOBS is how many projects to
# read at once, 4 if you don't say. Each can need 3 GB.
set -uo pipefail
source "$(dirname "$0")/lib.sh"

fail() { echo "$1" >&2; exit 2; }

[ $# -ge 2 ] || fail "usage: same.sh OLD NEW [PROJECT..]"
old=$(realpath -e "$1") && new=$(realpath -e "$2") || exit 2
shift 2
known=$(jq -r '.[].name' "$here/projects.json") && [ -n "$known" ] ||
  fail "cannot read $here/projects.json"
projects=$(tr " " "\n" <<< "${*:-$known}" | sort -u)
# A name becomes a folder that we delete, so it has to be one of the list.
for name in $projects; do
  grep -qxF -- "$name" <<< "$known" || fail "there is no project $name in projects.json"
done
export dir here
# Nobody may ask the AI model here, and git may not ask for a password.
unset ZERODAY_API_KEY API_KEY
export GIT_TERMINAL_PROMPT=0

# Where the results of a build are.
results_of() { echo "$dir/same/$(sha256sum "$1" | cut -c 1-16)"; }

# Gets the code of a project, unless it is there with the right commit.
get_code() {
  local code=$dir/same/code/$1 repo commit
  read -r repo commit < <(jq -r --arg name "$1" \
    '.[] | select(.name == $name) | [.repo, .commit] | @tsv' "$here/projects.json")
  [ "$(git -C "$code" rev-parse HEAD 2> /dev/null)" = "$commit" ] && return
  echo "getting the code of $1"
  rm -rf "$code.new" && git init -q "$code.new" &&
    timeout --foreground 600 git -C "$code.new" fetch -q --depth 1 "$repo" "$commit" &&
    git -C "$code.new" checkout -q FETCH_HEAD && rm -rf "$code" && mv "$code.new" "$code"
}

# read_code BUILD RESULTS PROJECT
read_code() {
  local out=$2/$3 code=$dir/same/code/$3 commit
  # Without the right code, old results do not count either.
  get_code "$3" || { echo "$3: cannot get the code"; rm -f "$out/done"; return; }
  commit=$(git -C "$code" rev-parse HEAD)
  # `done` has the commit that was read.
  [ "$(cat "$out/done" 2> /dev/null)" = "$commit" ] && return
  rm -rf "$out" && mkdir -p "$out" || return
  env time -f '%e %M' -o "$out/time" timeout --foreground 1200 \
    "$1" scan "$code" --no-triage --out "$out/scan" > /dev/null 2> "$out/log" &&
    timeout --foreground 1200 "$1" inner "$code" > "$out/inner" 2>> "$out/log" &&
    # How long it took is never the same.
    jq 'del(.rules[].seconds)' "$out/scan/manifest.json" > "$out/manifest" &&
    mv "$out/manifest" "$out/scan/manifest.json" && echo "$commit" > "$out/done" ||
    echo "$3: $1 failed, see $out/log"
}
export -f get_code read_code

old_results=$(results_of "$old") new_results=$(results_of "$new")
[ "$old_results" != "$new_results" ] || fail "both builds are the same file"
mkdir -p "$dir/same/code"
# Two at once would delete the downloads of each other.
exec 9> "$dir/same/lock"
flock -n 9 || fail "another same.sh is running"
for name in $projects; do printf '%s\0' "$name"; done |
  xargs -0 -P "${JOBS:-4}" -I '{}' bash -c \
    'read_code "$1" "$2" "$5"; read_code "$3" "$4" "$5"' _ \
    "$old" "$old_results" "$new" "$new_results" '{}'

different=0 missing=0
for name in $projects; do
  a=$old_results/$name b=$new_results/$name
  commit=$(jq -r --arg name "$name" '.[] | select(.name == $name).commit' "$here/projects.json")
  if [ "$(cat "$a/done" "$b/done" 2> /dev/null)" != "$commit"$'\n'"$commit" ]; then
    echo "$name: no results"
    missing=$((missing + 1))
    continue
  fi
  { diff -r "$a/scan" "$b/scan"; diff "$a/inner" "$b/inner"; } > "$b/diff"
  if [ -s "$b/diff" ]; then
    # `Only in` is for a file that one of them did not write.
    echo "$name: $(grep -c '^[<>O]' "$b/diff") lines are different, see $b/diff"
    different=$((different + 1))
  fi
done

# The time is only a hint, because several of them ran at once.
for results in "$old_results" "$new_results"; do
  for name in $projects; do cat "$results/$name/time"; done 2> /dev/null |
    awk '/^[0-9.]+ [0-9]+$/ { time += $1; if ($2 > memory) memory = $2 }
      END { printf "%.0f seconds for all scans, up to %.1f GB\n", time, memory / 1e6 }'
done
echo "$(wc -w <<< "$projects") projects, $different different, $missing without results"
[ "$((different + missing))" = 0 ]
