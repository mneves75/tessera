#!/bin/zsh
# Runs the repository's checks and records each result in a JSON file.
#
#   ./init.sh               build, tests, vendored-file hashes, generated-header check, sign args
#   ./init.sh --app         also ./build.sh (installs ~/Applications/Tessera.app) and the launch check
#   ./init.sh --fuzz N      also tools/fuzz.sh N (its output goes to .scratch/fuzz/)
#   ./init.sh --json PATH   writes the results to PATH instead of the default
#   ./init.sh --print-plan  prints the commands it would run, with their paths, and runs nothing
#
# TESSERA_BUILD_ROOT names the folder for every SwiftPM path (build products, caches, configuration)
# and for the temporary files; it defaults to ~/Library/Developer/Tessera. When it is set, the
# results default to $TESSERA_BUILD_ROOT/tests.json and TMPDIR points inside it, so every path this
# script chooses is under it (what swift or a tool writes on its own is not governed here), and
# --app is refused because the install goes to ~/Applications. Without it the results go to
# tests.json.
# TESSERA_SWIFTPM_NO_SANDBOX=1 passes --disable-sandbox to SwiftPM, for a caller that is already
# sandboxed (SwiftPM's own sandbox cannot start inside another).
#
# Exit status: 0 when every check passed, 1 otherwise, 2 for a usage error or a refusal.

set -u
repo="${0:A:h}"
usage="usage: $0 [--app] [--fuzz seconds] [--json path] [--print-plan]"

with_app=0
fuzz_seconds=""
json=""
print_plan=0
while (( $# )); do
	case "$1" in
		--app) with_app=1 ;;
		--fuzz) fuzz_seconds="${2:?$usage}"; shift ;;
		# Made absolute before the script moves into the repository.
		--json) json="${${2:?$usage}:a}"; shift ;;
		--print-plan) print_plan=1 ;;
		*) print -u2 "$usage"; exit 2 ;;
	esac
	shift
done

if [[ -n "${TESSERA_BUILD_ROOT:-}" ]]; then
	if (( with_app )); then
		print -u2 "init.sh: --app is refused while TESSERA_BUILD_ROOT is set: it installs into ~/Applications"
		exit 2
	fi
	root="${TESSERA_BUILD_ROOT:a}"
	json="${json:-$root/tests.json}"
	# The tests, the scripts `swift` compiles and the check logs write their temporary files here.
	export TMPDIR="$root/tmp"
else
	root="$HOME/Library/Developer/Tessera"
	json="${json:-$repo/tests.json}"
fi
cd "$repo" || exit 1

swiftpm=(--cache-path "$root/cache" --config-path "$root/config" --security-path "$root/security")
if [[ "${TESSERA_SWIFTPM_NO_SANDBOX:-}" == 1 ]]; then
	swiftpm+=(--disable-sandbox)
fi

results=()
failed=0

# check <name> <command…>: runs the command, prints its last line, records pass or fail. Under
# --print-plan it prints the command instead, so the plan is the run's own list.
check() {
	local name="$1"; shift
	if (( print_plan )); then
		printf '%-22s %s\n' "$name" "${*}"
		return
	fi
	local log; log="$(mktemp "$root/init-log.XXXXXX")"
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

if (( print_plan )); then
	[[ -n "${TESSERA_BUILD_ROOT:-}" ]] && print "env TMPDIR=$TMPDIR"
	print "results $json"
else
	mkdir -p "$root" "${TMPDIR:-$root}" || exit 1
	commit="$(git rev-parse HEAD)"
	dirty="$( [[ -n "$(git status --porcelain --untracked-files=no)" ]] && print true || print false )"
fi

check build              swift build --scratch-path "$root/build" "${swiftpm[@]}"
check test               swift test --scratch-path "$root/test-build" "${swiftpm[@]}"
check release-build      swift build -c release --scratch-path "$root/build" "${swiftpm[@]}"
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
(( print_plan )) && exit 0

{
	print "{"
	print "  \"commit\": \"$commit\","
	print "  \"dirtyTree\": $dirty,"
	print "  \"ranAt\": \"$(date -u +%Y-%m-%dT%H:%M:%SZ)\","
	print "  \"checks\": ["
	print -l -- "    ${(j:,\n    :)results}"
	print "  ]"
	print "}"
} > "$json"

exit $failed
