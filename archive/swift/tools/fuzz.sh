#!/bin/bash
# Hardening K5 (SEC-11): builds the two libFuzzer harnesses in tools/fuzz/ under AddressSanitizer
# and UndefinedBehaviorSanitizer and runs each for <seconds>. Never part of `swift build` or the app.
#
#   tools/fuzz.sh <seconds>
#
# Output goes to .scratch/fuzz/ (git-ignored): objects, binaries, the corpus each harness grows,
# logs, and any crash reproducer under findings/. Exit 0 when neither harness reported anything,
# 1 when either did (both always run), 2 when the build or setup failed.
#
# Compiler: Xcode's clang when it ships libFuzzer; Apple clang 21 does not (libclang_rt.fuzzer_osx.a
# is missing from the toolchain), so Homebrew's llvm is used when it is installed. Nothing is
# installed by this script.
set -euo pipefail

if [[ $# -ne 1 || ! "$1" =~ ^[1-9][0-9]*$ ]]; then
	echo "usage: tools/fuzz.sh <seconds>" >&2
	exit 2
fi
seconds=$1
root=$(cd "$(dirname "$0")/.." && pwd)
out="$root/.scratch/fuzz"
mkdir -p "$out"

# MARK: compiler

probe="$out/probe.cpp"
printf '#include <stddef.h>\n#include <stdint.h>\nextern "C" int LLVMFuzzerTestOneInput(const uint8_t *, size_t) { return 0; }\n' >"$probe"
cxx=""
for candidate in "$(xcrun -f clang++ 2>/dev/null || true)" /opt/homebrew/opt/llvm/bin/clang++; do
	[[ -n "$candidate" && -x "$candidate" ]] || continue
	if "$candidate" -fsanitize=fuzzer,address,undefined "$probe" -o "$out/probe" 2>/dev/null; then
		cxx=$candidate
		break
	fi
	echo "fuzz: $candidate cannot link -fsanitize=fuzzer; trying the next compiler" >&2
done
rm -f "$probe" "$out/probe"
if [[ -z "$cxx" ]]; then
	echo "fuzz: no clang with libFuzzer (Xcode's lacks it; Homebrew llvm is not installed)" >&2
	exit 2
fi
cc="$(dirname "$cxx")/clang"
echo "fuzz: compiler $cxx ($("$cxx" --version | head -1))"

# MARK: build

# -fno-sanitize-recover=all: an UBSan report stops the run and fails it instead of being printed
# and recovered from. NDEBUG, as the release app and upstream's release builds define it
# (Package.swift): the sanitizers judge the code that ships, and the vendored asserts, which a debug
# build keeps, compile out.
common=(-g -O1 -fno-omit-frame-pointer -fsanitize=address,undefined -fno-sanitize-recover=all
	-fsanitize=fuzzer-no-link -isysroot "$(xcrun --show-sdk-path)" -mmacosx-version-min=26.0 -DNDEBUG
	# Named findings in pristine vendored files, each limited to one check and one file.
	-fsanitize-ignorelist="$root/tools/fuzz/ubsan-ignorelist.txt")
# The SDK's libc++ headers, not the compiler's own: the binaries link the system libc++, and pristine
# Scintilla relies on transitive includes that Apple's headers keep (ScintillaView.mm reaches
# std::unique_ptr through them).
cxx_only=(-std=c++20 -nostdinc++ -isystem "$(xcrun --show-sdk-path)/usr/include/c++/v1")
objc=(-fobjc-arc)

engine="$root/Sources/NppEngine"
core="$root/Sources/NppCore"
engine_flags=(-I"$engine/include" -I"$engine/compat" -I"$engine/scintilla/include"
	-I"$engine/scintilla/src" -I"$engine/scintilla/cocoa" -I"$engine/lexilla/include"
	-I"$engine/lexilla/lexlib" -I"$engine/boostregex" -DSCI_OWNREGEX -DBOOST_REGEX_STANDALONE)
core_flags=(-I"$core/include" -I"$core/upstream" -I"$core/upstream/MISC/Common"
	-I"$core/upstream/uchardet" -I"$core/upstream/pugixml" -I"$core/compat" -I"$core/session"
	-I"$core/editview" -I"$engine/scintilla/include" -I"$engine/lexilla/include"
	-D_stricmp=strcasecmp -D_wcsicmp=wcscasecmp)

# The same source lists Package.swift gives each target.
engine_sources=$(cd "$engine" && find scintilla/src scintilla/cocoa lexilla/lexlib lexilla/lexers \
	lexilla/src/Lexilla.cxx boostregex/BoostRegExSearch.cxx boostregex/UTF8DocumentIterator.cxx bridge \
	-type f \( -name '*.cxx' -o -name '*.cpp' -o -name '*.mm' -o -name '*.c' -o -name '*.m' \) | sort)
core_sources=$(cd "$core" && find upstream compat bridge session editview \
	-type f \( -name '*.cxx' -o -name '*.cpp' -o -name '*.mm' -o -name '*.c' -o -name '*.m' \) | sort)

# Every run rebuilds from scratch: a header change can never leave a stale object behind.
rm -rf "$out/obj" "$out/bin"
mkdir -p "$out/obj/engine" "$out/obj/core" "$out/bin"

# compile <target> <source path relative to the target> — one object per source.
compile() {
	local target=$1 source=$2 base flags
	if [[ $target == engine ]]; then base=$engine; flags=("${engine_flags[@]}"); else base=$core; flags=("${core_flags[@]}"); fi
	local object="$out/obj/$target/${source//\//_}.o"
	case "$source" in
	*.c) "$cc" "${common[@]}" "${flags[@]}" -c "$base/$source" -o "$object" ;;
	*.m) "$cc" "${common[@]}" "${objc[@]}" "${flags[@]}" -c "$base/$source" -o "$object" ;;
	*.mm) "$cxx" "${common[@]}" "${cxx_only[@]}" "${objc[@]}" "${flags[@]}" -c "$base/$source" -o "$object" ;;
	*) "$cxx" "${common[@]}" "${cxx_only[@]}" "${flags[@]}" -c "$base/$source" -o "$object" ;;
	esac
}
export -f compile
export out engine core cc cxx
jobs=$(sysctl -n hw.ncpu)
build_log="$out/build.log"
: >"$build_log"
started=$SECONDS
# Arrays cannot be exported, so each worker re-reads them from this script's own definitions.
worker() {
	eval "$FUZZ_ARRAYS"
	compile "$@"
}
export -f worker
FUZZ_ARRAYS="$(declare -p common cxx_only objc engine_flags core_flags)"
export FUZZ_ARRAYS
if ! { printf 'engine %s\n' $engine_sources; printf 'core %s\n' $core_sources; } |
	xargs -P "$jobs" -L 1 bash -c 'worker "$@"' _ >>"$build_log" 2>&1; then
	echo "fuzz: build failed; see $build_log" >&2
	grep -m 20 'error:' "$build_log" >&2 || true
	exit 2
fi

frameworks=(-framework Foundation -framework Cocoa -framework QuartzCore -framework CoreText)
link() {
	local name=$1
	shift
	"$cxx" "${common[@]}" "${cxx_only[@]}" "${objc[@]}" "${core_flags[@]}" "${engine_flags[@]}" \
		-fsanitize=fuzzer -c "$root/tools/fuzz/$name.mm" -o "$out/obj/$name.o" >>"$build_log" 2>&1
	"$cxx" "${common[@]}" -fsanitize=fuzzer "$out/obj/$name.o" "$@" "${frameworks[@]}" \
		-o "$out/bin/$name" >>"$build_log" 2>&1
}
if ! link loader "$out"/obj/core/*.o || ! link lexers "$out"/obj/core/*.o "$out"/obj/engine/*.o; then
	echo "fuzz: link failed; see $build_log" >&2
	grep -m 20 'error' "$build_log" >&2 || true
	exit 2
fi
echo "fuzz: built $(echo $engine_sources $core_sources | wc -w | tr -d ' ') sources in $((SECONDS - started)) s"

# MARK: inputs

# Code pages: DefaultCodePage.table's rows. Languages: _langNameInfoArray's first column.
codepages=$(grep -oE '^[[:space:]]*\(([0-9]+), \[' "$root/Sources/EditorKit/DefaultCodePage.swift" |
	grep -oE '[0-9]+' | paste -sd, -)
languages=$(sed -n '/_langNameInfoArray\[L_EXTERNAL + 1\] = {/,/^};/p' "$core/editview/ScintillaEditView.cpp" |
	grep -oE '^[[:space:]]*\{L"[^"]+"' | grep -oE '"[^"]+"' | tr -d '"' | paste -sd, -)
if [[ -z "$codepages" || -z "$languages" ]]; then
	echo "fuzz: could not read the code page table or the language table" >&2
	exit 2
fi

# Seeds, cloned (APFS, no copied bytes) from tracked files at run time: the model files and the
# resource script, plus Lexilla's per-lexer examples from the upstream reference clone when it is
# there. The encoding tests keep their fixtures inline in EncodingTests.swift, so there are no
# fixture files to clone; the three BOMs the loader branches on are written here instead.
seeds="$out/seeds"
rm -rf "$seeds"
mkdir -p "$seeds"
cp -c "$core"/upstream/models/*.xml "$core/upstream/Notepad_plus.rc" "$seeds/"
# The upstream reference clone stays at the repository root, two levels above archive/swift.
examples="$root/../../.scratch/upstream/npp/lexilla/test/examples"
if [[ -d "$examples" ]]; then
	cp -cR "$examples" "$seeds/lexilla-examples"
fi
printf '\xEF\xBB\xBFutf-8 bom\n' >"$seeds/bom-utf8"
printf '\xFF\xFEu\x00t\x00f\x00\n\x00' >"$seeds/bom-utf16le"
printf '\xFE\xFF\x00u\x00t\x00f\x00\n' >"$seeds/bom-utf16be"
echo "fuzz: $(find "$seeds" -type f | wc -l | tr -d ' ') seed files"

# MARK: run

# Leak detection is off: AppKit and Foundation keep process-lifetime caches that LeakSanitizer
# would report on every run. Memory errors and undefined behavior still stop the run.
export ASAN_OPTIONS=detect_leaks=0:abort_on_error=0:symbolize=1
export UBSAN_OPTIONS=print_stacktrace=1:halt_on_error=1
export FUZZ_MODELS="$core/upstream/models" FUZZ_CODEPAGES="$codepages" FUZZ_LANGUAGES="$languages"
mkdir -p "$out/findings"

status=0
# run <harness> <max_len>: the loader's limit crosses the 128 KiB + 4 block boundary (ENC-EX-1);
# the lexers' is smaller because every input is styled by every lexer.
run() {
	local name=$1 max_len=$2 code=0
	mkdir -p "$out/corpus/$name"
	echo "fuzz: $name for $seconds s (max_len $max_len)"
	"$out/bin/$name" -max_total_time="$seconds" -max_len="$max_len" -print_final_stats=1 \
		-artifact_prefix="$out/findings/$name-" "$out/corpus/$name" "$seeds" >"$out/$name.log" 2>&1 || code=$?
	grep -E '^(loader|lexers):|^#[0-9]+[[:space:]]+DONE|stat::number_of_executed_units|ERROR: |runtime error|SUMMARY' \
		"$out/$name.log" || true
	if [[ $code -ne 0 ]] || grep -qE 'ERROR: (AddressSanitizer|libFuzzer)|runtime error:' "$out/$name.log"; then
		echo "fuzz: $name FAILED (exit $code); log $out/$name.log, reproducers in $out/findings/"
		status=1
	else
		echo "fuzz: $name clean (exit 0)"
	fi
}
run loader 140000
run lexers 8192
exit $status
