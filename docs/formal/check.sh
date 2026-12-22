#!/bin/sh
# Runs every model check and trace-conformance check listed in each folder's EXPECT, and compares
# each exit code with the expected one (everystate: 0 holds, 11 deadlock, 12 invariant violated,
# 13 liveness violated, 20 trace rejected). EXPECT lines:
#   <cfg> <spec> <exit>                    model check
#   conform <trace> <cfg> <spec> <exit>    everystate conform
# Usage: docs/formal/check.sh [folder…]   (default: every folder under docs/formal with an EXPECT)
# EVERYSTATE names the native executable (default: everystate on PATH).
# Verify the release binary before it runs. No network access during verification.
# Exit 0 when every line matches.
set -u
unset CDPATH
bin=${EVERYSTATE:-everystate}
want_version="everystate 0.4.13"
resolved=$(command -v "$bin" 2>/dev/null) || {
  echo "needs $want_version: set EVERYSTATE to its macOS executable" >&2
  exit 2
}
case "$resolved" in
  /*) ;;
  *) resolved="$(CDPATH= cd -- "$(dirname "$resolved")" && pwd)/$(basename "$resolved")" ;;
esac
# Checked before it first runs. darwin-arm64, then darwin-x64.
want_sha="4e5f45eda6ec6f0ef7ba48981ce8acb1082ddbc9c1222b1c4372febdaf5c4d5f
c5c93f752a206780c0fd92a4ef64c8a71b5848513125ecf6af0c7b66a88b2e63"
got_sha=$(shasum -a 256 "$resolved" | cut -d' ' -f1)
if ! printf '%s\n' "$want_sha" | grep -qx "$got_sha"; then
  echo "needs the published macOS build of $want_version; $resolved has sha256 $got_sha" >&2
  echo "set EVERYSTATE to the native executable from https://github.com/mattzcarey/everystate/releases/tag/v0.4.13" >&2
  exit 2
fi
jobs=${FORMAL_JOBS:-}
if [ -z "$jobs" ]; then
  jobs=$(sysctl -n hw.ncpu 2>/dev/null || getconf _NPROCESSORS_ONLN 2>/dev/null || echo 4)
  [ "$jobs" -gt 8 ] 2>/dev/null && jobs=8
fi
case "$jobs" in
  ''|*[!0-9]*|0) echo "invalid FORMAL_JOBS: $jobs" >&2; exit 2 ;;
esac
umask 077
here=$(cd "$(dirname "$0")" && pwd)
[ $# -gt 0 ] || set -- "$here"/*/
fail=0
lines=0
xargs_pid=""
work=$(mktemp -d "${TMPDIR:-/tmp}/tessera-formal.XXXXXX") || exit 2
chmod 700 "$work" || { rm -rf "$work"; exit 2; }
if [ ! -d "$work" ] || [ -L "$work" ] || [ ! -O "$work" ]; then
  rm -rf "$work"
  echo "formal runner work directory failed ownership check: $work" >&2
  exit 2
fi
kill_tree() {
  (
    kill -STOP "$1" 2>/dev/null || true
    for c in $(pgrep -P "$1" 2>/dev/null); do
      kill_tree "$c" "$2"
    done
    kill "-$2" "$1" 2>/dev/null || true
    kill -CONT "$1" 2>/dev/null || true
  )
}
stop_workers() {
  if [ -n "$xargs_pid" ]; then
    kill_tree "$xargs_pid" TERM
    sleep 0.1
    kill_tree "$xargs_pid" KILL
    wait "$xargs_pid" 2>/dev/null || true
  fi
}
trap 'rm -rf "$work"' EXIT
trap 'stop_workers; rm -rf "$work"; exit 130' INT TERM
for dir in "$@"; do
  dir=${dir%/}
  [ -f "$dir/EXPECT" ] || continue
  while read -r first a b c d; do
    case "$first" in ''|'#'*) continue ;; esac
    lines=$((lines + 1))
    if [ "$first" = conform ]; then
      label="conform $a"
      want=$d
      printf '%s\n' "$dir" conform "$a" "$b" "$c" "$label" "$want" > "$work/$lines.job"
    else
      label=$first
      want=$b
      printf '%s\n' "$dir" model "$first" "$a" "" "$label" "$want" > "$work/$lines.job"
    fi
  done < "$dir/EXPECT"
done
[ "$lines" -gt 0 ] || { echo "no EXPECT lines found" >&2; exit 2; }
(
  i=1
  while [ "$i" -le "$lines" ]; do
    printf '%s\n' "$i"
    i=$((i + 1))
  done | xargs -P "$jobs" -n 1 /bin/sh -c '
    work=$1
    resolved=$2
    idx=$3
    {
      IFS= read -r dir
      IFS= read -r mode
      IFS= read -r a
      IFS= read -r b
      IFS= read -r c
    } < "$work/$idx.job"
    if [ "$mode" = conform ]; then
      (cd "$dir" && "$resolved" conform -json -trace "$a" -config "$b" "$c") >"$work/$idx.out" 2>&1
      got=$?
    else
      (cd "$dir" && "$resolved" -json -config "$a" "$b") >"$work/$idx.out" 2>&1
      got=$?
    fi
    printf "%s\n" "$got" > "$work/$idx.rc"
  ' _ "$work" "$resolved"
) &
xargs_pid=$!
wait "$xargs_pid"
xargs_pid=""
i=1
while [ "$i" -le "$lines" ]; do
  {
    IFS= read -r dir
    IFS= read -r _mode
    IFS= read -r _a
    IFS= read -r _b
    IFS= read -r _c
    IFS= read -r label
    IFS= read -r want
  } < "$work/$i.job"
  if [ -f "$work/$i.rc" ]; then
    IFS= read -r got < "$work/$i.rc"
  else
    got="?"
  fi
  mark=ok
  [ "$got" = "$want" ] || { mark=UNEXPECTED; fail=1; }
  printf '%-18s %-40s exit=%-3s want=%-3s %s\n' "$(basename "$dir")" "$label" "$got" "$want" "$mark"
  i=$((i + 1))
done
[ "$fail" = 0 ] && echo "$lines model checks match their EXPECT"
exit $fail
