# Shared by get.sh, run.sh and same.sh.
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
dir=${BENCH_DIR:-$HOME/.cache/zeroday-bench}
mkdir -p "$dir"/{repos,tools,semgrep-rules,home,db,out}

# box online|offline TOOL PROGRAM ARGS: runs a program that can only change what
# belongs to this tool. A project can bring code that CodeQL runs, so it must not see
# your home folder, or anything in /run, such as the socket of Docker.
box() {
  local net=(--unshare-net) tool=$2 source
  [ "$1" = online ] && net=(--ro-bind-try "$(readlink -f /etc/resolv.conf)" "$(readlink -f /etc/resolv.conf)")
  shift 2
  # Programs from a Nix profile, such as the Python of Semgrep, start through this link.
  local profile=()
  [ -L "$HOME/.nix-profile" ] &&
    profile=(--symlink "$(readlink -f "$HOME/.nix-profile")" "$HOME/.nix-profile")
  # Changes to the code of a project are gone afterwards.
  local sources=()
  for source in "$dir"/src-*; do
    sources+=(--overlay-src "$source" --tmp-overlay "$source")
  done
  mkdir -p "$dir"/{home,db,out}/"$tool"
  bwrap --ro-bind / / --tmpfs "$HOME" --tmpfs /tmp --tmpfs /run "${profile[@]}" \
    --dev /dev --proc /proc --ro-bind "$dir" "$dir" "${sources[@]}" \
    --bind "$dir/home/$tool" "$dir/home/$tool" --bind "$dir/db/$tool" "$dir/db/$tool" \
    --bind "$dir/out/$tool" "$dir/out/$tool" \
    --unshare-pid --unshare-ipc --new-session --die-with-parent --clearenv \
    --setenv PATH "$PATH" --setenv HOME "$dir/home/$tool" \
    --setenv RUST_SRC_PATH "${RUST_SRC_PATH:-}" --setenv LANG C.UTF-8 \
    --setenv CARGO_NET_OFFLINE "$([ "${net[0]}" = --unshare-net ] && echo true || echo false)" \
    "${net[@]}" --chdir "$dir" "$@"
}
