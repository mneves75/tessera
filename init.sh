#!/bin/zsh
# Runs the repository's checks and records each result in a JSON file.
#
#   ./init.sh               format, lints, tests, the vendored C and C++ under ASan and UBSan,
#                           release build, menu and shortcut tables, vendored Zed, sign args,
#                           diff check
#   ./init.sh --app         also ./build.sh (assembles Tessera.app under the build root; no install)
#   ./init.sh --formal      also the TLA+ models in docs/formal (everystate 0.4.1, docs/formal/check.sh)
#   ./init.sh --advisories  also cargo-audit on Cargo.lock, cached database only (tools/check-advisories.sh)
#   ./init.sh --json PATH   writes the results to PATH instead of the default
#   ./init.sh --print-plan  prints the commands it would run and runs nothing
#
# TESSERA_BUILD_ROOT names the folder for build products and temporary files; it defaults to
# ~/Library/Developer/Tessera. When it is set, the results default to $TESSERA_BUILD_ROOT/tests.json.
# Cargo, rustc, clippy and rustfmt are the pinned toolchain's (rust-toolchain.toml,
# tools/pinned_toolchain.zsh); Homebrew's ignore the pin.
#
# Stable Cargo locks a whole target folder, so the checks run in lanes on separate folders. The
# builds on $CARGO_TARGET_DIR, the sanitizers (their own target folder) and the checks that build
# nothing with Cargo run at once. After build and sanitizers finish, save-orderings runs alone so
# real-filesystem tests get a quiet fseventsd; then test (on $CARGO_TARGET_DIR) and release-build ->
# perf-probe-off -> app (on $CARGO_TARGET_DIR-release) run concurrently. tests.json lists the
# checks in lane order.
#
# Exit status: 0 when every check passed, 1 otherwise, 2 for a usage error.
set -u

repo="${0:A:h}"
usage="usage: $0 [--app] [--formal] [--advisories] [--json path] [--print-plan]"
with_app=0
with_formal=0
with_advisories=0
json=""
print_plan=0
while (( $# )); do
	case "$1" in
		--app) with_app=1 ;;
		--formal) with_formal=1 ;;
		--advisories) with_advisories=1 ;;
		# Made absolute before the script moves into the repository.
		--json)
			if (( $# < 2 )) || [[ -z "$2" ]]; then
				print -u2 "$usage"
				exit 2
			fi
			json="${2:a}"
			shift
			;;
		--print-plan) print_plan=1 ;;
		*) print -u2 "$usage"; exit 2 ;;
	esac
	shift
done

if [[ -n "${TESSERA_BUILD_ROOT:-}" ]]; then
	root="${TESSERA_BUILD_ROOT:a}"
	json="${json:-$root/tests.json}"
else
	root="$HOME/Library/Developer/Tessera"
	json="${json:-$repo/tests.json}"
fi
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/cargo-target}"
release_target_dir="${CARGO_TARGET_DIR%/}-release"
# Notepad++'s own test oracles (FunctionList, UrlDetection, xmlValidator, the model files) run
# when the reference clone is in the main checkout; a worktree shares it from there.
main_checkout="$(git -C "$repo" rev-parse --path-format=absolute --git-common-dir 2>/dev/null)"
main_checkout="${main_checkout:+${main_checkout:h}}"
if [[ -z "${TESSERA_NPP_ORACLE:-}" && -n "$main_checkout" && -d "$main_checkout/.scratch/upstream/npp" ]]; then
	export TESSERA_NPP_ORACLE="$main_checkout/.scratch/upstream/npp"
fi
# The model checker is a local npm install in the main checkout's git-ignored .scratch/tools. Its
# prebuilt binary runs directly: the npm launcher needs Node 20.11 or later only to find it.
es_arch="$(uname -m)"; es_arch="${es_arch/x86_64/x64}"
es_native="$main_checkout/.scratch/tools/node_modules/everystate/native/darwin-$es_arch/everystate"
if [[ -z "${EVERYSTATE:-}" && -n "$main_checkout" && -x "$es_native" ]]; then
	export EVERYSTATE="$es_native"
fi
source "$repo/tools/pinned_toolchain.zsh" || exit 1
cargo=(rustup run "$toolchain" cargo)
cd "$repo" || exit 1

failed=0
# check <name> <command…>: appends the outcome to the lane's $lane_results and keeps the log on
# failure. Under --print-plan it prints the command instead, so the plan is the run's own list.
check() {
	local name="$1"; shift
	if (( print_plan )); then
		printf '%-16s %s\n' "$name" "${*}"
		return
	fi
	local log; log="$(mktemp "$root/init-log.XXXXXX")"
	local started=$SECONDS
	if "$@" >"$log" 2>&1; then outcome=pass; else outcome=fail; failed=1; fi
	local last; last="$(grep -v '^[[:space:]]*$' "$log" | tail -1 | LC_ALL=C tr -d '\000-\010\013\014\016-\037\177' | cut -c1-200)"
	last="${last//\\/\\\\}"
	last="${last//\"/\\\"}"
	last="${last//$'\t'/\\t}"
	last="${last//$'\r'/\\r}"
	printf '%-16s %s  %s\n' "$name" "$outcome" "$last"
	print -r -- "{\"name\":\"$name\",\"status\":\"$outcome\",\"seconds\":$(( SECONDS - started )),\"last\":\"$last\"}" \
		>>"${check_out:-$lane_results}" || failed=1
	if [[ "$outcome" == pass ]]; then
		rm -f "$log"
	else
		print -u2 "  $name log saved at $log"
	fi
}

# The menu, shortcut, character-category and search tables, and the expected UDL model, are
# generated from Notepad++'s sources, read from the reference clone.
# generated_table <tools script> <message>
generated_table() {
	# The same clone the tests use: the main checkout's, shared by every worktree (above).
	local npp="${TESSERA_NPP_ORACLE:-$repo/.scratch/upstream/npp}"
	if [[ "$(git -C "$npp" describe --tags 2>/dev/null)" != "v8.9.9" ]]; then
		print "needs the Notepad++ reference clone at v8.9.9 in .scratch/upstream/npp"
		return 1
	fi
	python3 -I "tools/$1" --check --npp "$npp" && print "$2"
}

# The release binary carries none of the lag probe (`perf-probe` feature, src/perf_probe.rs).
perf_probe_off() {
	local target_dir="${1:-$CARGO_TARGET_DIR}"
	local binary="$target_dir/release/tessera"
	if [[ ! -x "$binary" ]]; then
		print "no release binary at $binary"
		return 1
	fi
	# No -q: grep reads every line, so strings never dies of SIGPIPE. Capture pipestatus from the
	# pipeline so a strings read failure never masquerades as "no match".
	local -a statuses
	if strings -a "$binary" | grep -F -e TESSERA_PERF_SCRIPT -e TESSERA_PERF_INJECT_US >/dev/null; then
		print "$binary contains the perf probe"
		return 1
	else
		statuses=("${pipestatus[@]}")
	fi
	if (( statuses[1] != 0 || statuses[2] != 1 )); then
		print "perf-probe scan failed (strings=${statuses[1]}, grep=${statuses[2]})"
		return 1
	fi
	print "the release binary has no perf probe"
}

if (( print_plan )); then
	print "results $json"
	print "env CARGO_TARGET_DIR=$CARGO_TARGET_DIR"
	print "env TESSERA_NPP_ORACLE=${TESSERA_NPP_ORACLE:-}"
	(( with_formal )) && print "env EVERYSTATE=${EVERYSTATE:-}"
else
	mkdir -p "$root" || exit 1
	commit="$(git rev-parse HEAD)"
	dirty="$( [[ -n "$(git status --porcelain --untracked-files=no)" ]] && print true || print false )"
fi

# The real-filesystem ordering checks enforce a time budget. Run them without other Rust tests.
save_orderings="documents::one_rule_checker::"
lane_build() {
	check fmt            "${cargo[@]}" fmt --all --check
	check clippy         "${cargo[@]}" clippy --locked --workspace --all-targets -- -D warnings
	check test-build     "${cargo[@]}" test --locked --workspace --no-run
}
run_release_checks() {
	# Under --app, ./build.sh runs the single thin-LTO release build (with FrontDocumentIntents
	# linked) into $release_target_dir, then perf-probe-off verifies that binary directly.
	# Run under nice -n 15 and capped jobs so concurrent `test` (timing-sensitive tests) isn't CPU-starved.
	local release_jobs="${INIT_RELEASE_JOBS:-4}"
	if (( with_app )); then
		check app            env CARGO_TARGET_DIR="$release_target_dir" CARGO_BUILD_JOBS="$release_jobs" nice -n 15 ./build.sh
		check perf-probe-off perf_probe_off "$release_target_dir"
	else
		check release-build  env CARGO_TARGET_DIR="$release_target_dir" CARGO_BUILD_JOBS="$release_jobs" nice -n 15 "${cargo[@]}" build --locked --release -p tessera -p tessera_cli -p shortcuts_text
		check perf-probe-off perf_probe_off "$release_target_dir"
	fi
}
lane_run() {
	check save-orderings "${cargo[@]}" test --locked --workspace "$save_orderings" -- --test-threads=1
	if (( print_plan )); then
		check test           "${cargo[@]}" test --locked --workspace -- --skip "$save_orderings"
		run_release_checks
		return
	fi
	local run_dir="${lane_results:-}.d"
	(umask 077 && mkdir -m 0700 "$run_dir") || { failed=1; return 1 }
	local test_slot="$run_dir/test" release_slot="$run_dir/release"
	local test_pid release_pid slot
	(
		failed=0
		check_out="$test_slot"
		check test "${cargo[@]}" test --locked --workspace -- --skip "$save_orderings"
		exit $failed
	) &
	test_pid="$!"
	(
		failed=0
		check_out="$release_slot"
		run_release_checks
		exit $failed
	) &
	release_pid="$!"
	wait "$test_pid" || failed=1
	wait "$release_pid" || failed=1
	for slot in "$test_slot" "$release_slot"; do
		if [[ -f "$slot" ]]; then
			cat "$slot" >>"$lane_results" || failed=1
		else
			failed=1
		fi
	done
	rm -rf "$run_dir"
}
# The crates that compile vendored C and C++ (Lexilla, Boost regex, uchardet), again with that
# code under AddressSanitizer and UndefinedBehaviorSanitizer, in its own target folder.
lane_sanitizers() {
	check sanitizers     tools/native_sanitizers.sh
}
lane_other() {
	# Concurrent git status/diff checks (vendor-zed, vendor-zed-test, diff-check) must not race on .git/index.lock.
	local GIT_OPTIONAL_LOCKS=0
	export GIT_OPTIONAL_LOCKS
	local other_dir="${lane_results:-}.d"
	local -a other_pids=() other_files=()
	local other_seq=0 other_jobs="${INIT_OTHER_JOBS:-4}" sem_fd=""
	if (( ! print_plan )); then
		[[ "$other_jobs" == <-> && "$other_jobs" -ge 1 && "$other_jobs" -le 16 ]] || {
			print -u2 "init.sh: invalid INIT_OTHER_JOBS: $other_jobs (expected 1..16)"
			failed=1
			return 1
		}
		(umask 077 && mkdir -m 0700 "$other_dir") || { failed=1; return 1 }
		local sem_fifo="$other_dir/sem" i
		(umask 077 && mkfifo -m 0600 "$sem_fifo") || { failed=1; return 1 }
		exec {sem_fd}<>"$sem_fifo"
		for (( i = 0; i < other_jobs; i++ )); do
			print -u $sem_fd ok
		done
	fi
	other_step() {
		local name="$1"; shift
		if (( print_plan )); then
			check "$name" "$@"
			return
		fi
		(( other_seq++ ))
		local slot="$other_dir/$other_seq"
		other_files+=("$slot")
		read -r -u $sem_fd
		(
			trap "print -u $sem_fd ok 2>/dev/null || true" EXIT
			failed=0
			check_out="$slot"
			check "$name" "$@"
			exit $failed
		) &
		other_pids+=("$!")
	}
	other_step menu-table      generated_table gen_menu.py "menu table matches Notepad_plus.rc v8.9.9"
	other_step shortcut-table  generated_table gen_shortcuts.py "shortcut and macro tables match Parameters.cpp, NppCommands.cpp, shortcut.cpp and Editor.cxx v8.9.9"
	other_step char-category   generated_table gen_char_category.py "character categories match Scintilla's CharacterCategoryMap.cxx v8.9.9"
	other_step udl-expected    generated_table gen_udl_expected.py "expected Markdown UDL model matches the shipped fixture"
	other_step search-tables   generated_table gen_search_tables.py "search tables match Scintilla v8.9.9"
	other_step codepages       python3 -I tools/gen_codepages.py --check
	other_step lexer-goldens   python3 -I tools/gen_lexer_goldens.py --check
	other_step vendor-zed      python3 -I tools/vendor_zed.py --check
	other_step vendor-zed-test python3 -I tools/vendor_zed_test.py
	other_step perf-tools      python3 -I tools/perf/perf_test.py
	other_step sign-args       ./build.sh --print-sign-args
	other_step scripts         python3 -I tests/scripts_test.py
	other_step apple-tests     tools/apple_tests.sh
	other_step diff-check      git diff --check
	if (( with_formal )); then
		other_step formal      docs/formal/check.sh
	fi
	# Opt-in, and never a fetch: a plain ./init.sh needs no network and no extra tool.
	if (( with_advisories )); then
		other_step advisories  tools/check-advisories.sh --no-fetch
	fi
	if (( ! print_plan )); then
		local pid slot
		for pid in "${other_pids[@]}"; do
			wait "$pid" || failed=1
		done
		exec {sem_fd}>&-
		for slot in "${other_files[@]}"; do
			if [[ -f "$slot" ]]; then
				cat "$slot" >>"$lane_results" || failed=1
			else
				failed=1
			fi
		done
		rm -rf "$other_dir"
	fi
}
lanes=(build run sanitizers other)

if (( print_plan )); then
	for lane in $lanes; do "lane_$lane"; done
	exit 0
fi
typeset -A lane_pid lane_file
# start_lane <lane>: runs the lane in the background, its results in its own file.
start_lane() {
	lane_file[$1]="$(mktemp "$root/init-lane-$1.XXXXXX")" || exit 1
	( trap - INT TERM; lane_results="${lane_file[$1]}"; "lane_$1"; exit $failed ) &
	lane_pid[$1]="$!"  # quoted: unquoted, zsh stores the two characters "$!"
}
# freeze <pid>: stops the pid, then every process under it, and prints them. Each process is
# stopped before its children are listed, so none starts a process the list misses.
freeze() {
	local child
	kill -STOP "$1" 2>/dev/null || return 0
	print "$1"
	for child in $(pgrep -P "$1"); do freeze "$child"; done
}
# Ctrl-C reaches no lane: zsh starts background jobs with SIGINT ignored, and cargo inherits
# that. So an interrupted run ends every lane's processes itself and leaves no Cargo lock behind.
stop_lanes() {
	local pids=() alive=() pid i
	# Every child of this shell, so a lane started just before the signal is covered too.
	for pid in $(pgrep -P $$); do pids+=($(freeze "$pid")); done
	if (( $#pids )); then
		kill -TERM $pids 2>/dev/null
		kill -CONT $pids 2>/dev/null
		# Escalate for TERM-resistant descendants (e.g. a test fixture ignoring SIGTERM).
		for (( i = 0; i < 20; i++ )); do
			alive=()
			for pid in $pids; do
				kill -0 "$pid" 2>/dev/null && alive+=("$pid")
			done
			(( $#alive == 0 )) && break
			sleep 0.05
		done
		# Catch surviving PIDs (even if reparented to PID 1), their children, and any
		# newly spawned descendants still under this shell before KILL.
		for pid in $alive $(pgrep -P $$); do alive+=($(freeze "$pid")); done
		if (( $#alive )); then
			kill -KILL $alive 2>/dev/null
		fi
	fi
	wait
	local f
	for f in ${(v)lane_file}; do
		rm -rf "$f" "$f.d"
	done
	exit 130
}
trap stop_lanes INT TERM
start_lane build
start_lane sanitizers
start_lane other
wait "${lane_pid[build]}" || failed=1
wait "${lane_pid[sanitizers]}" || failed=1
start_lane run
wait "${lane_pid[run]}" || failed=1
wait "${lane_pid[other]}" || failed=1
results=()
for lane in $lanes; do
	# Unquoted (f): a lane that recorded nothing adds no empty entry.
	results+=(${(f)"$(<"${lane_file[$lane]}")"})
	rm -f "${lane_file[$lane]}"
done
{
	print "{"
	print "  \"commit\": \"$commit\","
	print "  \"dirtyTree\": $dirty,"
	print "  \"ranAt\": \"$(date -u +%Y-%m-%dT%H:%M:%SZ)\","
	print "  \"checks\": ["
	for (( i = 1; i <= ${#results}; i++ )); do
		if (( i < ${#results} )); then
			print -r -- "    ${results[i]},"
		else
			print -r -- "    ${results[i]}"
		fi
	done
	print "  ]"
	print "}"
} > "$json" || { print -u2 "init.sh: cannot write $json"; exit 1 }
exit $failed
