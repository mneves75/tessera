#!/bin/zsh
# MAC-CHROME-2 / fixture MAC-04: a launch that macOS does not activate still shows exactly one
# workspace window. Launches the installed app with `open -g -n`, without and then with a file,
# waits up to 10 s for its window, and quits the instance it started.
#
#   ./build.sh [--debug] && tools/check-launch-window.sh [app]
#
# Exits 0 when both launches show one window, 1 otherwise. Refuses to run while another Tessera
# from the same bundle is running, so it never quits an instance it did not start.

set -uo pipefail

repo="${0:A:h:h}"
app="${1:-$HOME/Applications/Tessera.app}"
binary="$app/Contents/MacOS/Tessera"
counter="$repo/tools/count-windows.swift"
file="$repo/README.md"

if [[ ! -x "$binary" ]]; then
	print -u2 "check-launch-window: no app at $app; run ./build.sh first"
	exit 2
fi
if pgrep -f "$binary" > /dev/null; then
	print -u2 "check-launch-window: $app is already running; quit it first"
	exit 2
fi

# Compiled once, so polling costs nothing against the 10 s budget.
work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT
swiftc -O "$counter" -o "$work/count-windows" || exit 2

failed=0

# One launch: the arguments after the label go to `open`.
check() {
	local label="$1"
	shift
	open -g -n "$@"
	local pid="" windows=0
	local deadline=$(( SECONDS + 10 ))
	while (( SECONDS < deadline )); do
		pid="$(pgrep -f "$binary" | head -1)"
		if [[ -n "$pid" ]]; then
			windows="$("$work/count-windows" "$pid")"
			(( windows > 0 )) && break
		fi
		sleep 0.5
	done
	# A second window would appear after the first; look once more before judging.
	if (( windows > 0 )); then
		sleep 2
		windows="$("$work/count-windows" "$pid")"
	fi
	if [[ "$windows" == 1 ]]; then
		print "PASS  $label: 1 workspace window"
	else
		print "FAIL  $label: $windows workspace windows (expected 1)"
		failed=1
	fi
	if [[ -n "$pid" ]]; then
		kill -TERM "$pid"
		while kill -0 "$pid" 2> /dev/null; do sleep 0.2; done
	fi
}

check "open -g -n, no file" "$app"
check "open -g -n, with a file" -a "$app" "$file"

exit $failed
