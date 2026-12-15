#!/bin/zsh
# Runs the tests of the crates that compile vendored C and C++ (lexilla, npp_regex, uchardet)
# with that C and C++ built under AddressSanitizer and UndefinedBehaviorSanitizer. Any report
# stops the test process, so the check fails. The ledger's lexer and uchardet corrections came
# from these reports (docs/spec/portability-ledger.csv).
#
#   tools/native_sanitizers.sh [cargo test arguments…]
#
# The build goes to "$CARGO_TARGET_DIR-sanitizers": instrumented objects never mix with the plain
# build's. Before the run, every test binary is checked for the sanitizer hooks, so a build that
# silently dropped the flags cannot pass. Rust code is not instrumented (that needs a nightly
# compiler); it is checked by the borrow checker and the ordinary test run.
#
# Exit status: 0 when every test passed with no report, 1 otherwise, 2 when setup failed.
set -u
setopt pipefail

repo="${0:A:h:h}"
source "$repo/tools/pinned_toolchain.zsh" || exit 2
cd "$repo" || exit 2

clang="$(xcrun -f clang)" || exit 2
runtime="$("$clang" -print-resource-dir)/lib/darwin"
for lib in asan ubsan; do
	if [[ ! -f "$runtime/libclang_rt.${lib}_osx_dynamic.dylib" ]]; then
		print -u2 "native_sanitizers.sh: $runtime has no libclang_rt.${lib}_osx_dynamic.dylib"
		exit 2
	fi
done

# -fno-sanitize-recover=all makes an UndefinedBehaviorSanitizer report fatal at compile time,
# whatever UBSAN_OPTIONS says.
flags='-fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer'
export CC="$clang" CXX="$(xcrun -f clang++)" CFLAGS="$flags" CXXFLAGS="$flags"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/Library/Developer/Tessera/cargo-target}-sanitizers"
# Every crate rebuilt here from its own sources: no compiler cache can hand back a plain object.
export RUSTC_WRAPPER='' RUSTC_WORKSPACE_WRAPPER='' KACHE_DISABLED=1 CARGO_INCREMENTAL=0
unset RUSTFLAGS
# The C and C++ objects call the sanitizer runtimes; rustc links them in by path, with an rpath.
sep=$'\x1f'
export CARGO_ENCODED_RUSTFLAGS="-Clink-arg=$runtime/libclang_rt.asan_osx_dynamic.dylib${sep}-Clink-arg=$runtime/libclang_rt.ubsan_osx_dynamic.dylib${sep}-Clink-arg=-Wl,-rpath,$runtime"
export ASAN_OPTIONS=halt_on_error=1:abort_on_error=0:detect_leaks=0
export UBSAN_OPTIONS=halt_on_error=1:print_stacktrace=1

crates=(-p lexilla -p npp_regex -p uchardet)
cargo=(rustup run "$toolchain" cargo)

binaries=("${(@f)$("${cargo[@]}" test --locked "${crates[@]}" --no-run --message-format=json 2>/dev/null |
	python3 -I -c '
import json, sys
for line in sys.stdin:
    message = json.loads(line)
    if message.get("reason") == "compiler-artifact" and message.get("executable") and message["profile"]["test"]:
        print(message["executable"])
')}")
if (( ${#binaries} == 0 )) || [[ -z "${binaries[1]}" ]]; then
	print -u2 "native_sanitizers.sh: the instrumented build failed:"
	"${cargo[@]}" test --locked "${crates[@]}" --no-run 2>&1 | tail -20 >&2
	exit 2
fi
# A binary that links one of the three C entry points must call the sanitizer runtimes, and each
# entry point must be in at least one such binary. Binaries that link no C code (a crate's own
# unit tests may not) are left out.
entries=(_tl_new _npp_regex_new _uchardet_new)
typeset -A seen
instrumented=0
for binary in "${binaries[@]}"; do
	defined="$(nm -gU "$binary")"
	linked=()
	for entry in "${entries[@]}"; do
		[[ "$defined" == *" T $entry"$'\n'* || "$defined" == *" T $entry" ]] && linked+=("$entry")
	done
	(( ${#linked} )) || continue
	undefined="$(nm -u "$binary")"
	if [[ "$undefined" != *___asan_report_load* || "$undefined" != *___ubsan_handle_* ]]; then
		print -u2 "native_sanitizers.sh: ${binary:t} has no sanitizer hooks; the C and C++ flags were dropped"
		exit 2
	fi
	for entry in "${linked[@]}"; do seen[$entry]=1; done
	(( instrumented++ ))
done
for entry in "${entries[@]}"; do
	if [[ -z "${seen[$entry]:-}" ]]; then
		print -u2 "native_sanitizers.sh: no instrumented test binary links ${entry#_}"
		exit 2
	fi
done
print "native_sanitizers.sh: $instrumented instrumented test binaries"

"${cargo[@]}" test --locked "${crates[@]}" "$@" || exit 1
