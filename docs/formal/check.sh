#!/bin/sh
# Runs every model check and trace-conformance check listed in each folder's EXPECT, and compares
# each exit code with the expected one (everystate: 0 holds, 11 deadlock, 12 invariant violated,
# 13 liveness violated, 20 trace rejected). EXPECT lines:
#   <cfg> <spec> <exit>                    model check
#   conform <trace> <cfg> <spec> <exit>    everystate conform
# Usage: docs/formal/check.sh [folder…]   (default: every folder under docs/formal with an EXPECT)
# EVERYSTATE names the binary (default: everystate on PATH); it must be the published 0.4.1. Install it
# once, with network access, into the git-ignored .scratch/tools of the main checkout:
#   npm install --prefix .scratch/tools everystate@0.4.1
# EVERYSTATE is then the native binary, not npm's .bin launcher (init.sh sets it):
#   .scratch/tools/node_modules/everystate/native/darwin-<arm64|x64>/everystate
# It needs no network after that. The binary must also match the
# sha256 of the macOS build in the registry's everystate-0.4.1.tgz (dist.integrity sha512-edqnuj…).
# Exit 0 when every line matches.
set -u
bin=${EVERYSTATE:-everystate}
want_version="everystate 0.4.1"
if ! command -v "$bin" >/dev/null 2>&1; then
  echo "needs $want_version: npm install --prefix .scratch/tools everystate@0.4.1, or set EVERYSTATE" >&2
  exit 2
fi
# Checked before it first runs. darwin-arm64, then darwin-x64.
want_sha="da95d9decfa5f291ffad0eeeb70e9f573fe040d8c3b4c4c98d4aba7c52fe4cf3
1f42e6d32668f7901f18f4d5b3c9b32cb91a52704307b77f787efb53c654e9b3"
got_sha=$(shasum -a 256 "$(command -v "$bin")" | cut -d' ' -f1)
if ! printf '%s\n' "$want_sha" | grep -qx "$got_sha"; then
  echo "needs the published macOS build of $want_version; $bin has sha256 $got_sha" >&2
  echo "set EVERYSTATE to .scratch/tools/node_modules/everystate/native/darwin-<arm64|x64>/everystate" >&2
  exit 2
fi
here=$(cd "$(dirname "$0")" && pwd)
[ $# -gt 0 ] || set -- "$here"/*/
fail=0
lines=0
out=$(mktemp "${TMPDIR:-/tmp}/tessera-formal.XXXXXX") || exit 2
trap 'rm -f "$out"' EXIT
for dir in "$@"; do
  dir=${dir%/}
  [ -f "$dir/EXPECT" ] || continue
  while read -r first a b c d; do
    case "$first" in ''|'#'*) continue ;; esac
    if [ "$first" = conform ]; then
      label="conform $a"
      (cd "$dir" && "$bin" conform -json -trace "$a" -config "$b" "$c") >"$out" 2>&1
      got=$?
      want=$d
    else
      label=$first
      (cd "$dir" && "$bin" -json -config "$first" "$a") >"$out" 2>&1
      got=$?
      want=$b
    fi
    lines=$((lines + 1))
    mark=ok
    [ "$got" = "$want" ] || { mark=UNEXPECTED; fail=1; }
    printf '%-18s %-40s exit=%-3s want=%-3s %s\n' "$(basename "$dir")" "$label" "$got" "$want" "$mark"
  done < "$dir/EXPECT"
done
[ "$lines" -gt 0 ] || { echo "no EXPECT lines found" >&2; exit 2; }
[ "$fail" = 0 ] && echo "$lines model checks match their EXPECT"
exit $fail
