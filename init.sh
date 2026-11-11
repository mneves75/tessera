#!/bin/zsh
# Runs the repository's checks and records each result in tests.json.
#
#   ./init.sh            build, tests, vendored-file hashes, generated-header check, sign args
#   ./init.sh --app      also ./build.sh (installs ~/Applications/Tessera.app) and the launch check
#   ./init.sh --fuzz N   also tools/fuzz.sh N
#
# Exit status: 0 when every check passed, 1 otherwise. Build products stay in
# ~/Library/Developer/Tessera; nothing is written in the tree except tests.json.

set -u
repo="${0:A:h}"
cd "$repo" || exit 1

with_app=0
fuzz_seconds=""
while (( $# )); do
	case "$1" in
		--app) with_app=1 ;;
		--fuzz) fuzz_seconds="${2:?usage: $0 [--app] [--fuzz seconds]}"; shift ;;
		*) print -u2 "usage: $0 [--app] [--fuzz seconds]"; exit 2 ;;
	esac
	shift
done

scratch="$HOME/Library/Developer/Tessera"
commit="$(git rev-parse HEAD)"
dirty="$( [[ -n "$(git status --porcelain --untracked-files=no)" ]] && print true || print false )"
results=()
failed=0

# check <name> <command…>: runs the command, prints its last line, records pass or fail.
check() {
	local name="$1"; shift
	local log; log="$(mktemp -t tessera-init)"
	local started=$SECONDS
	if "$@" >"$log" 2>&1; then outcome=pass; else outcome=fail; failed=1; fi
	local last; last="$(grep -v '^[[:space:]]*$' "$log" | tail -1 | tr -d '"\\' | cut -c1-200)"
	printf '%-22s %s  %s\n' "$name" "$outcome" "$last"
	results+=("{\"name\":\"$name\",\"status\":\"$outcome\",\"seconds\":$(( SECONDS - started )),\"last\":\"$last\"}")
	rm -f "$log"
}

engine_lock() {
	(cd Sources/NppEngine && sed -n '5,/^# Sources\/NppCore\/upstream/p' ../../upstream.lock \
		| grep -v '^#' | shasum -a 256 -c --quiet) && print "NppEngine vendored files pristine"
}
core_lock() {
	(cd Sources/NppCore/upstream && sed -n '/^# Sources\/NppCore\/upstream/,$p' ../../../upstream.lock \
		| grep -v '^#' | shasum -a 256 -c --quiet) && print "NppCore vendored files pristine"
}

check build              swift build --scratch-path "$scratch/build"
check test               swift test --scratch-path "$scratch/test-build"
check release-build      swift build -c release --scratch-path "$scratch/build"
check engine-lock        engine_lock
check core-lock          core_lock
check language-menu      swift tools/gen-language-menu.swift --check
check sign-args          ./build.sh --print-sign-args
check diff-check         git diff --check
if (( with_app )); then
	check install        ./build.sh
	check launch-window  tools/check-launch-window.sh
fi
if [[ -n "$fuzz_seconds" ]]; then
	check fuzz           tools/fuzz.sh "$fuzz_seconds"
fi

{
	print "{"
	print "  \"commit\": \"$commit\","
	print "  \"dirtyTree\": $dirty,"
	print "  \"ranAt\": \"$(date -u +%Y-%m-%dT%H:%M:%SZ)\","
	print "  \"checks\": ["
	print -l -- "    ${(j:,\n    :)results}"
	print "  ]"
	print "}"
} > tests.json

exit $failed
