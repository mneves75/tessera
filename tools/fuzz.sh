#!/bin/zsh
# Builds the libFuzzer harnesses in tools/fuzz/ against the vendored C and C++ that lexilla,
# npp_regex and uchardet compile (the same sources and defines as each crate's build.rs), under
# AddressSanitizer and UndefinedBehaviorSanitizer, and runs each harness for <seconds>.
# Opt-in and never part of init.sh: a campaign is a search, not a check. A finding becomes a
# deterministic test in the owning crate, a fix, and a portability-ledger row.
#
#   tools/fuzz.sh <seconds> [lexilla|regex|uchardet …]
#
# Output goes to "$TESSERA_BUILD_ROOT/fuzz" (default ~/Library/Developer/Tessera/fuzz): objects,
# binaries, the corpus each harness grows (kept between runs), logs, and reproducers in findings/.
# Exit 0 when no harness reported anything, 1 when one did (every harness asked for still runs),
# 2 when the build or setup failed.
#
# Apple's clang has no libFuzzer runtime, so this uses Homebrew's llvm. Nothing is installed.
set -u
setopt pipefail extendedglob

if (( $# < 1 )) || [[ "$1" != <1-> ]]; then
	print -u2 "usage: tools/fuzz.sh <seconds> [lexilla|regex|uchardet …]"
	exit 2
fi
seconds=$1
shift
harnesses=("$@")
(( ${#harnesses} )) || harnesses=(lexilla regex uchardet)
for harness in "${harnesses[@]}"; do
	[[ "$harness" == (lexilla|regex|uchardet) ]] || { print -u2 "fuzz.sh: no harness $harness"; exit 2; }
done

repo="${0:A:h:h}"
out="${TESSERA_BUILD_ROOT:-$HOME/Library/Developer/Tessera}/fuzz"
cxx=/opt/homebrew/opt/llvm/bin/clang++
if [[ ! -x "$cxx" ]] || [[ ! -f "$("$cxx" -print-resource-dir)/lib/darwin/libclang_rt.fuzzer_osx.a" ]]; then
	print -u2 "fuzz.sh: needs Homebrew's llvm with libFuzzer at $cxx; Apple's clang has none"
	exit 2
fi
sdk="$(xcrun --show-sdk-path)" || exit 2

# NDEBUG, as every crate builds this code; the SDK's libc++ headers, because the binaries link the
# system libc++. -fno-sanitize-recover=all makes every UndefinedBehaviorSanitizer report fatal.
common=(-g -O1 -fno-omit-frame-pointer -fsanitize=address,undefined -fno-sanitize-recover=all
	-isysroot "$sdk" -mmacosx-version-min=12.0 -DNDEBUG -std=c++20 -nostdinc++
	-isystem "$sdk/usr/include/c++/v1" -w)
lexilla="$repo/crates/lexilla"
regex="$repo/crates/npp_regex"
uchardet="$repo/crates/uchardet"
typeset -A includes
includes[lexilla]="-I$lexilla/upstream/scintilla/include -I$lexilla/upstream/lexilla/include -I$lexilla/upstream/lexilla/lexlib -I$lexilla/compat"
includes[regex]="-I$regex/standin -I$regex/upstream/scintilla/include -I$regex/upstream/scintilla/src -I$regex/upstream/boostregex -DSCI_OWNREGEX -DBOOST_REGEX_STANDALONE"
includes[uchardet]="-I$uchardet/upstream"
sources_of() {
	case $1 in
	lexilla) print -l $lexilla/upstream/lexilla/lexlib/*.cxx(N) $lexilla/upstream/lexilla/lexers/*.cxx(N) \
		$lexilla/src/document.cxx $lexilla/src/bridge.cxx ;;
	regex) print -l $regex/upstream/boostregex/BoostRegExSearch.cxx $regex/upstream/boostregex/UTF8DocumentIterator.cxx \
		$regex/upstream/scintilla/src/UniConversion.cxx $regex/bridge/npp_regex.cpp ;;
	uchardet) print -l $uchardet/upstream/*.cpp(N) ;;
	esac
}

# Every run rebuilds from the sources, so a stale object never judges new code.
rm -rf "$out/obj" "$out/bin"
mkdir -p "$out/bin" "$out/findings" || exit 2
log="$out/build.log"
: >"$log"
started=$SECONDS
for harness in "${harnesses[@]}"; do
	objects="$out/obj/$harness"
	mkdir -p "$objects" || exit 2
	# One object per source, in parallel; the object is named after the source path below the repo.
	sources_of "$harness" | xargs -P "$(sysctl -n hw.ncpu)" -I{} /bin/zsh -c '
		source=$1 objects=$2 repo=$3 cxx=$4
		shift 4
		"$cxx" "$@" -fsanitize=fuzzer-no-link -c "$source" -o "$objects/${${source#$repo/}//\//_}.o"' \
		_ {} "$objects" "$repo" "$cxx" "${common[@]}" ${=includes[$harness]} >>"$log" 2>&1
	if ! "$cxx" "${common[@]}" ${=includes[$harness]} -fsanitize=fuzzer "$repo/tools/fuzz/$harness.cpp" \
		"$objects"/*.o(N) -o "$out/bin/$harness" >>"$log" 2>&1; then
		print -u2 "fuzz.sh: building $harness failed; see $log"
		grep -m 20 'error' "$log" >&2
		exit 2
	fi
done
print "fuzz.sh: built ${harnesses[*]} in $((SECONDS - started)) s with $("$cxx" --version | head -1)"

# Seeds, written fresh each run: Lexilla's per-lexer examples, each prefixed with a lexer byte and
# the option bytes (fold and compact folding on, no keywords, no edit), and a few hand-made inputs
# for the regex and uchardet harnesses, whose own test inputs are inline in their crates' tests.
seeds="$out/seeds"
rm -rf "$seeds"
mkdir -p "$seeds/lexilla" "$seeds/regex" "$seeds/uchardet" || exit 2
index=0
for example in $lexilla/upstream/lexilla/test/examples/**/*(.N); do
	[[ "${example:t}" == SciTE.properties ]] && continue
	{ printf "\\x$(printf %02x $(( index % 256 )))\\x06\\x00\\x00"; cat "$example"; } >"$seeds/lexilla/$index"
	(( index++ ))
done
printf '\x01\x00\x05a(b+)c\x02\\1abbbc abc\n' >"$seeds/regex/group"
printf '\x05\x01\x09^\\s*\\w+$\x04[$0]line one\nline\n' >"$seeds/regex/anchors"
printf '\x14\x02\x08(?<=a)b*\x01xab\r\nabbb' >"$seeds/regex/lookbehind"
printf '\x00\x00\x0c[[:alpha:]]{2,}\x00\xc3\xa9t\xc3\xa9 caf\xc3\xa9' >"$seeds/regex/utf8"
# Noncharacters, which UTF8Classify calls invalid (ADR 0013): U+FFFF, U+FDD0, U+10FFFF.
printf '\x00\x00\x01.\x00a\xef\xbf\xbfb\xef\xb7\x90\xf4\x8f\xbf\xbf' >"$seeds/regex/noncharacters"
printf '\xEF\xBB\xBFutf-8 bom\n' >"$seeds/uchardet/bom-utf8"
printf 'caf\xe9 cr\xe8me br\xfbl\xe9e\n' >"$seeds/uchardet/latin1"
printf '\x82\xb1\x82\xf1\x82\xc9\x82\xbf\x82\xcd' >"$seeds/uchardet/shift-jis"
printf '\xd0\x9f\xd1\x80\xd0\xb8\xd0\xb2\xd0\xb5\xd1\x82' >"$seeds/uchardet/utf8-cyrillic"

# Leak detection is off: the bridges keep process-lifetime state LeakSanitizer would report.
export ASAN_OPTIONS=detect_leaks=0:abort_on_error=0:symbolize=1
export UBSAN_OPTIONS=print_stacktrace=1:halt_on_error=1
typeset -A max_len=(lexilla 8192 regex 4096 uchardet 65536)
result=0
for harness in "${harnesses[@]}"; do
	mkdir -p "$out/corpus/$harness" || exit 2
	print "fuzz.sh: $harness for $seconds s"
	code=0
	"$out/bin/$harness" -max_total_time="$seconds" -max_len="${max_len[$harness]}" -timeout=20 \
		-print_final_stats=1 -artifact_prefix="$out/findings/$harness-" \
		"$out/corpus/$harness" "$seeds/$harness" >"$out/$harness.log" 2>&1 || code=$?
	grep -E 'stat::number_of_executed_units|ERROR: |runtime error|SUMMARY' "$out/$harness.log"
	if (( code )) || grep -qE 'ERROR: (AddressSanitizer|libFuzzer)|runtime error:' "$out/$harness.log"; then
		print "fuzz.sh: $harness FAILED (exit $code); log $out/$harness.log, reproducers in $out/findings/"
		result=1
	else
		print "fuzz.sh: $harness clean"
	fi
done
exit $result
