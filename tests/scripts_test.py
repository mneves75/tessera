"""Failure-injection tests for init.sh and build.sh (from the 0.3.0 review); they never build or
install the real app. Run: python3 -I tests/scripts_test.py"""

import concurrent.futures
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
import unittest.mock


REPO = Path(__file__).resolve().parents[1]
# The scripts run under /bin/zsh, which reads the user's ~/.zshenv first: a dotfile that puts its
# own rustup or rustc ahead of PATH hides the stubs. An empty ZDOTDIR keeps every run to the
# environment its test builds.
_ZDOTDIR = tempfile.TemporaryDirectory(prefix="tessera-zdotdir-")
os.environ["ZDOTDIR"] = _ZDOTDIR.name
TOOLCHAIN = next(
    line.split('"')[1]
    for line in (REPO / "rust-toolchain.toml").read_text().splitlines()
    if line.startswith("channel")
)


def stub(path, body):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("#!/bin/sh\n" + body + "\n")
    path.chmod(0o755)


def pinned_rustc(root):
    """A fake `rustup` whose `which --toolchain` answers with a fake pinned rustc."""
    rustc = root / "toolchain" / "bin" / "rustc"
    stub(rustc, f'echo "rustc {TOOLCHAIN} (stub)"')
    stub(root / "bin" / "rustup", f'case "$1" in which) echo "{rustc}";; esac; exit 0')
    return rustc


class ScriptReview(unittest.TestCase):
    def test_init_fails_when_results_cannot_be_written(self):
        with tempfile.TemporaryDirectory(prefix="tessera-review-") as directory:
            root = Path(directory)
            bin_dir = root / "bin"
            bin_dir.mkdir()
            # Isolate the runner's result handling from the cost/outcome of its checks.
            pinned_rustc(root)
            for name, body in {
                "python3": "exit 0",
                "xcrun": "exit 0",
                "git": 'case "$*" in *describe*) echo v8.9.9;; *rev-parse*) echo ba940d2;; esac',
            }.items():
                stub = bin_dir / name
                stub.write_text("#!/bin/sh\n" + body + "\n")
                stub.chmod(0o755)
            env = dict(os.environ)
            env["PATH"] = str(bin_dir) + os.pathsep + env["PATH"]
            env["TESSERA_BUILD_ROOT"] = str(root / "build")
            result_path = root / "missing-parent" / "tests.json"
            result = subprocess.run(
                ["/bin/zsh", str(REPO / "init.sh"), "--json", str(result_path)],
                cwd=REPO, env=env, capture_output=True, text=True, timeout=60,
            )
            self.assertFalse(result_path.exists())
            self.assertNotEqual(
                result.returncode, 0,
                f"runner reported success without results: {result.stdout}\n{result.stderr}",
            )

    def source_toolchain(self, root, script):
        env = dict(os.environ)
        env["PATH"] = str(root / "bin") + os.pathsep + env["PATH"]
        env.pop("RUSTC", None)
        return subprocess.run(
            ["/bin/zsh", "-c", f'repo="{REPO}"; source tools/pinned_toolchain.zsh || exit 7; {script}'],
            cwd=REPO, env=env, capture_output=True, text=True, timeout=60,
        )

    def test_the_pinned_rustc_comes_before_any_other(self):
        # Homebrew's rustc came first on PATH, so `rustup run <pin> cargo` compiled with it.
        with tempfile.TemporaryDirectory(prefix="tessera-review-") as directory:
            root = Path(directory)
            rustc = pinned_rustc(root)
            stub(root / "bin" / "rustc", 'echo "rustc 1.100.0 (Homebrew)"')
            result = self.source_toolchain(root, 'rustc --version; print -r -- "$RUSTC"')
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(
                result.stdout.splitlines(), [f"rustc {TOOLCHAIN} (stub)", str(rustc)]
            )

    def test_a_missing_pinned_toolchain_stops_the_script(self):
        with tempfile.TemporaryDirectory(prefix="tessera-review-") as directory:
            root = Path(directory)
            stub(root / "bin" / "rustup", "exit 1")
            result = self.source_toolchain(root, "exit 0")
            self.assertEqual(result.returncode, 7, result.stdout)
            self.assertIn(f"rustup toolchain install {TOOLCHAIN}", result.stderr)

    def test_a_missing_pinned_toolchain_prints_its_hint_under_set_e(self):
        # build.sh runs under `set -euo pipefail`: a failing `rustup which` inside the command
        # substitution ended the script before the hint printed.
        with tempfile.TemporaryDirectory(prefix="tessera-review-") as directory:
            root = Path(directory)
            stub(root / "bin" / "rustup", "exit 1")
            env = dict(os.environ)
            env["PATH"] = str(root / "bin") + os.pathsep + env["PATH"]
            result = subprocess.run(
                ["/bin/zsh", "-c",
                 f'set -euo pipefail; repo="{REPO}"; source tools/pinned_toolchain.zsh; exit 0'],
                cwd=REPO, env=env, capture_output=True, text=True, timeout=60,
            )
            self.assertEqual(result.returncode, 1, result.stdout)
            self.assertIn(f"rustup toolchain install {TOOLCHAIN}", result.stderr)

    def test_the_model_checker_must_be_the_published_build_and_is_never_run_otherwise(self):
        # A binary that only answered `-version` with "everystate 0.4.1" was trusted (SG-4).
        with tempfile.TemporaryDirectory(prefix="tessera-review-") as directory:
            root = Path(directory)
            ran = root / "ran"
            fake = root / "everystate"
            stub(fake, f'touch "{ran}"; echo "everystate 0.4.13"')
            env = dict(os.environ, EVERYSTATE=str(fake))
            result = subprocess.run(
                ["/bin/sh", str(REPO / "docs/formal/check.sh"), str(REPO / "docs/formal/reload")],
                cwd=REPO, env=env, capture_output=True, text=True, timeout=60,
            )
            self.assertEqual(result.returncode, 2, result.stdout)
            self.assertIn("published macOS build", result.stderr)
            self.assertFalse(ran.exists(), "check.sh ran a binary it had not verified")

    def test_the_advisory_check_runs_only_when_asked_and_never_fetches(self):
        with tempfile.TemporaryDirectory(prefix="tessera-review-") as directory:
            root = Path(directory)
            pinned_rustc(root)
            env = dict(os.environ)
            env["PATH"] = str(root / "bin") + os.pathsep + env["PATH"]
            env["TESSERA_BUILD_ROOT"] = str(root / "build")

            def plan(*flags):
                result = subprocess.run(
                    ["/bin/zsh", str(REPO / "init.sh"), "--print-plan", *flags],
                    cwd=REPO, env=env, capture_output=True, text=True, timeout=60,
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                return [line for line in result.stdout.splitlines() if line.startswith("advisories")]

            self.assertEqual(plan(), [])
            asked = plan("--advisories")
            self.assertEqual(len(asked), 1, asked)
            self.assertTrue(asked[0].endswith("tools/check-advisories.sh --no-fetch"), asked)

    def test_agentnotes_bundle_refuses_a_writable_build_folder(self):
        # Audit run 1, f-06: the bundle is signed from a build root, target or binary another
        # account could write, or from a predictable staging path. The refusal comes before any
        # toolchain step, so the failing `rustup` stub only matters on unfixed code.
        for case in ("root", "target", "symlink", "profile", "deps"):
            with self.subTest(case=case), tempfile.TemporaryDirectory(prefix="tessera-review-") as directory:
                base = Path(directory)
                (base / "home").mkdir()
                stub(base / "bin" / "rustup", "exit 1")
                root, target = base / "build-root", base / "target"
                root.mkdir()
                target.mkdir()
                root_arg, target_arg = str(root), str(target)
                expected = "writable by others; refusing to build"
                if case == "root":
                    root.chmod(0o777)
                elif case == "target":
                    target.chmod(0o777)
                elif case == "profile":
                    prof = target / "release"
                    prof.mkdir()
                    prof.chmod(0o777)
                elif case == "deps":
                    deps = target / "release" / "deps"
                    deps.mkdir(parents=True)
                    deps.chmod(0o777)
                else:
                    real = base / "writable-real"
                    real.mkdir()
                    real.chmod(0o777)
                    link = base / "root-link"
                    link.symlink_to(real)
                    root_arg = str(link)
                    expected = "is a symlink; refusing to build"
                env = dict(os.environ)
                env["PATH"] = str(base / "bin") + os.pathsep + env["PATH"]
                env["HOME"] = str(base / "home")
                env["AGENTNOTES_BUILD_ROOT"] = root_arg
                env["CARGO_TARGET_DIR"] = target_arg
                result = subprocess.run(
                    ["/bin/zsh", str(REPO / "crates/agentnotes/bundle.sh")],
                    cwd=REPO, env=env, capture_output=True, text=True, timeout=60,
                )
                self.assertNotEqual(result.returncode, 0, result.stdout)
                self.assertIn(expected, result.stderr)

    def test_build_refuses_a_build_folder_another_account_could_write(self):
        # Audit run 2, v2-01: another account that can write the build root, Cargo target, its
        # profile directory, a symlink destination, or a non-sticky ancestor could swap what gets
        # signed. The refusal comes before any toolchain step, so the failing `rustup` stub only
        # matters on unfixed code, where it stops the real build.
        cases = ("root", "target", "symlink", "ancestor", "profile", "deps", "relative")

        def run_case(case):
            with tempfile.TemporaryDirectory(prefix="tessera-review-") as directory:
                base = Path(directory)
                stub(base / "bin" / "rustup", "exit 1")
                root, target = base / "build-root", base / "target"
                root.mkdir()
                target.mkdir()
                cwd = REPO
                root_arg = str(root)
                expected_msg = "writable by others; refusing to build"
                if case == "root":
                    root.chmod(0o777)
                elif case == "target":
                    target.chmod(0o777)
                elif case == "symlink":
                    real = base / "writable-real"
                    real.mkdir()
                    real.chmod(0o777)
                    link = base / "root-link"
                    link.symlink_to(real)
                    root_arg = str(link)
                    expected_msg = "is a symlink; refusing to build"
                elif case == "ancestor":
                    parent = base / "shared-parent"
                    parent.mkdir()
                    nested = parent / "private-root"
                    nested.mkdir(mode=0o755)
                    parent.chmod(0o777)
                    root_arg = str(nested)
                elif case == "profile":
                    prof = target / "debug"
                    prof.mkdir()
                    prof.chmod(0o777)
                elif case == "deps":
                    deps = target / "debug" / "deps"
                    deps.mkdir(parents=True)
                    deps.chmod(0o777)
                elif case == "relative":
                    root.chmod(0o777)
                    cwd = base
                    root_arg = os.path.relpath(root, REPO)
                env = dict(os.environ)
                env["PATH"] = str(base / "bin") + os.pathsep + env["PATH"]
                env["TESSERA_BUILD_ROOT"] = root_arg
                env["CARGO_TARGET_DIR"] = str(target)
                env.pop("TESSERA_SIGN_IDENTITY", None)
                result = subprocess.run(
                    ["/bin/zsh", str(REPO / "build.sh"), "--debug"],
                    cwd=cwd, env=env, capture_output=True, text=True, timeout=30,
                )
                leftovers = list((root / "app").glob(".Tessera.app.building.*"))
                return case, expected_msg, result, leftovers

        with concurrent.futures.ThreadPoolExecutor(max_workers=len(cases)) as pool:
            results = list(pool.map(run_case, cases))
        for case, expected_msg, result, leftovers in results:
            with self.subTest(case=case):
                self.assertEqual(result.returncode, 1, result.stdout)
                self.assertIn(expected_msg, result.stderr)
                self.assertEqual(leftovers, [])

    def test_bundle_reuses_only_identical_intent_objects(self):
        with tempfile.TemporaryDirectory(prefix="tessera-intents-") as tmp:
            root = Path(tmp)
            (root / "tools").mkdir()
            for name in ("build.sh", "rust-toolchain.toml", "tools/pinned_toolchain.zsh"):
                (root / name).write_bytes((REPO / name).read_bytes())
            stub(root / "tools/build_front_document_intents.sh",
                 'printf %s "$TEST_OBJECT" > "$1/TesseraFrontDocumentIntents.o"')
            rustc = pinned_rustc(root)
            # Stop at the first Cargo call, before packaging or signing.
            stub(root / "bin/rustup", f"""
                if [ "$1" = which ]; then echo "{rustc}"; exit 0; fi
                echo "$TESSERA_FRONT_INTENTS_OBJECT"
                exit 42
            """)
            env = dict(os.environ, TESSERA_BUILD_ROOT=str(root / "build"),
                       CARGO_TARGET_DIR=str(root / "target"),
                       PATH=str(root / "bin") + os.pathsep + os.environ["PATH"])

            def run(data, refusal=None):
                result = subprocess.run(
                    ["/bin/zsh", str(root / "build.sh")], env=dict(env, TEST_OBJECT=data),
                    capture_output=True, text=True, timeout=60,
                )
                if refusal:
                    self.assertEqual(result.returncode, 1, result.stderr)
                    self.assertIn(refusal, result.stderr)
                    return
                self.assertEqual(result.returncode, 42, result.stderr)
                return Path(result.stdout.strip().splitlines()[-1])

            first = run("one")
            modified = first.stat().st_mtime_ns
            self.assertEqual(first, run("one"))
            self.assertEqual(first.stat().st_mtime_ns, modified)
            self.assertEqual(first.read_bytes(), b"one")
            second = run("two")
            self.assertNotEqual(first, second)
            self.assertEqual(second.read_bytes(), b"two")
            self.assertEqual(first.stat().st_mtime_ns, modified)
            first.write_bytes(b"corrupt")
            run("one", f"mismatched App Intents object at {first}")
            self.assertEqual(first.read_bytes(), b"corrupt")
            first.unlink()
            first.symlink_to(second)
            run("one", "not a regular file; refusing to build")
            self.assertTrue(first.is_symlink())
            self.assertEqual(second.read_bytes(), b"two")

    def test_install_failure_restores_valid_app_with_existing_previous(self):
        # Execute the actual install block, changing only its destination to a fixture.
        source = (REPO / "build.sh").read_text()
        self.assertIn('mktemp -d "$HOME/Applications/.Tessera.app.incoming.XXXXXX"', source)
        install_block = source.split("if (( install )); then\n", 1)[1].split(
            '\nif (( open_after )); then', 1
        )[0]
        install_block = install_block.rsplit("\nfi", 1)[0]
        install_block = install_block.replace("$HOME/Applications", "$review_apps")
        with tempfile.TemporaryDirectory(prefix="tessera-review-") as directory:
            root = Path(directory)
            apps = root / "Applications"
            built = root / "built.app"
            for bundle, text in [
                (apps / "Tessera.app", "current"),
                (apps / ".Tessera.app.previous", "older"),
                (built, "new"),
            ]:
                (bundle / "Contents").mkdir(parents=True)
                (bundle / "Contents" / "Info.plist").write_text(text)
            env = dict(os.environ)
            env["REVIEW_APPS"] = str(apps)
            env["REVIEW_BUILT"] = str(built)
            harness = r'''
set -euo pipefail
review_apps="$REVIEW_APPS"
built="$REVIEW_BUILT"
mv() {
    if [[ "$1" == "$review_apps"/.Tessera.app.incoming.* ]]; then
        return 1
    fi
    /bin/mv "$@"
}
''' + install_block
            result = subprocess.run(
                ["/bin/zsh", "-c", harness], cwd=REPO, env=env,
                capture_output=True, text=True, timeout=60,
            )
            self.assertNotEqual(result.returncode, 0, result.stdout)
            restored = apps / "Tessera.app" / "Contents" / "Info.plist"
            self.assertTrue(restored.exists(), "rollback did not restore a valid app bundle")
            self.assertEqual(restored.read_text(), "current", "rollback restored the wrong build")

    def test_init_lanes_record_every_check_and_any_failure_fails_the_run(self):
        # The checks run in concurrent lanes: a failure in any lane must reach the exit status,
        # and every check must appear once in tests.json, in plan order. The stubs let every lane
        # pass; each case then breaks one check in one lane.
        real_python = os.path.realpath(os.sys.executable)
        cases = {
            "": None,
            "clippy": "clippy",            # build lane
            "test": "test",                # run lane, after the sanitizers
            "release": "release-build",    # run lane, parallel with test
            "sanitizers": "sanitizers",    # sanitizer lane
            "apple": "apple-tests",        # lane with no Cargo build
        }

        def run_case(item):
            broken, failing = item
            with tempfile.TemporaryDirectory(prefix="tessera-review-") as directory:
                root = Path(directory)
                bin_dir = root / "bin"
                rustc = pinned_rustc(root)
                stub(bin_dir / "rustup",
                     f'case "$1" in which) echo "{rustc}";; run) shift 2; exec "$@";; esac')
                stub(bin_dir / "cargo",
                     '[ "$BROKEN" = clippy ] && [ "$1" = clippy ] && exit 1\n'
                     'case "$*" in\n'
                     '  *--skip*) [ "$BROKEN" = test ] && exit 1;;\n'
                     '  *--release*) [ "$BROKEN" = release ] && exit 1;;\n'
                     '  *--message-format=json*) echo \'{"reason":"compiler-artifact",'
                     '"executable":"/stub/t","profile":{"test":true}}\';;\n'
                     'esac\nexit 0')
                stub(bin_dir / "nm",
                     'case "$1" in\n'
                     '  -gU) printf " T _tl_new\\n T _npp_regex_new\\n T _uchardet_new\\n";;\n'
                     '  -u) [ "$BROKEN" = sanitizers ] || printf "___asan_report_load4\\n___ubsan_handle_x\\n";;\n'
                     'esac')
                # The sanitizer script parses Cargo's JSON with python3 -c; the checks' own
                # Python tools are stubbed out.
                stub(bin_dir / "python3",
                     f'case "$*" in *" -c "*) exec "{real_python}" "$@";; esac\nexit 0')
                # swiftc "builds" a test binary that passes; clang comes from the real xcrun.
                stub(bin_dir / "xcrun",
                     'if [ "$1" = swiftc ]; then\n'
                     '  [ "$BROKEN" = apple ] && exit 1\n'
                     '  while [ $# -gt 0 ]; do\n'
                     '    [ "$1" = -o ] && { printf "#!/bin/sh\\nexit 0\\n" > "$2"; chmod +x "$2"; }\n'
                     '    shift\n'
                     '  done\n'
                     '  exit 0\n'
                     'fi\n'
                     'exec /usr/bin/xcrun "$@"')
                stub(bin_dir / "git",
                     'case "$*" in *describe*) echo v8.9.9;; *rev-parse*) echo ba940d2;; esac')
                build = root / "build"
                stub(build / "cargo-target-release" / "release" / "tessera", "exit 0")
                env = dict(os.environ)
                env.pop("CARGO_TARGET_DIR", None)
                env["PATH"] = str(bin_dir) + os.pathsep + env["PATH"]
                env["TESSERA_BUILD_ROOT"] = str(build)
                env["BROKEN"] = broken
                plan = subprocess.run(
                    ["/bin/zsh", str(REPO / "init.sh"), "--print-plan"],
                    cwd=REPO, env=env, capture_output=True, text=True, timeout=30,
                )
                planned = [line.split()[0] for line in plan.stdout.splitlines()
                           if not line.startswith(("results ", "env "))]
                json_path = root / "tests.json"
                result = subprocess.run(
                    ["/bin/zsh", str(REPO / "init.sh"), "--json", str(json_path)],
                    cwd=REPO, env=env, capture_output=True, text=True, timeout=120,
                )
                checks = json.loads(json_path.read_text())["checks"]
                return broken, failing, planned, checks, result

        with concurrent.futures.ThreadPoolExecutor(max_workers=len(cases)) as pool:
            outcomes = list(pool.map(run_case, cases.items()))
        for broken, failing, planned, checks, result in outcomes:
            with self.subTest(broken=broken or "none"):
                self.assertEqual([c["name"] for c in checks], planned, result.stdout)
                failed = [c["name"] for c in checks if c["status"] != "pass"]
                self.assertEqual(failed, [failing] if failing else [], result.stdout)
                self.assertEqual(result.returncode, 1 if failing else 0, result.stdout)

    def test_init_missing_json_arg_exits_2(self):
        result = subprocess.run(
            ["/bin/zsh", str(REPO / "init.sh"), "--json"],
            cwd=REPO, capture_output=True, text=True, timeout=60,
        )
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn("usage:", result.stderr)

    def test_init_escapes_control_chars_in_tests_json(self):
        with tempfile.TemporaryDirectory(prefix="tessera-review-") as directory:
            root = Path(directory)
            bin_dir = root / "bin"
            bin_dir.mkdir()
            pinned_rustc(root)
            rustc = root / "toolchain" / "bin" / "rustc"
            stub(
                bin_dir / "rustup",
                f'case "$1" in\n  which) echo "{rustc}";;\n  run) shift 2; "$@";;\nesac',
            )
            stub(
                bin_dir / "cargo",
                'printf "err\\twith\\r\\\\\\"quotes\\" and \\033[31mansi\\033[0m\\n"',
            )
            stub(bin_dir / "python3", "exit 0")
            stub(bin_dir / "xcrun", "exit 0")
            stub(bin_dir / "git", 'case "$*" in *describe*) echo v8.9.9;; *rev-parse*) echo ba940d2;; esac')
            env = dict(os.environ)
            env["PATH"] = str(bin_dir) + os.pathsep + env["PATH"]
            env["TESSERA_BUILD_ROOT"] = str(root / "build")
            json_path = root / "tests.json"
            subprocess.run(
                ["/bin/zsh", str(REPO / "init.sh"), "--json", str(json_path)],
                cwd=REPO, env=env, capture_output=True, text=True, timeout=60,
            )
            parsed = json.loads(json_path.read_text())
            self.assertTrue(parsed["checks"], parsed)
            self.assertIn('\t', parsed["checks"][0]["last"])

    def test_init_ends_when_nobody_reads_its_output(self):
        # With the reader gone (`./init.sh | head`, or a caller that gave up), SIGPIPE killed each
        # background check as it printed, before it gave its queue slot back: after four of them the
        # lane waited for a slot for ever, and outlived a killed init.sh.
        import signal
        import time

        with tempfile.TemporaryDirectory(prefix="tessera-review-") as directory:
            root = Path(directory)
            bin_dir = root / "bin"
            pinned_rustc(root)
            stub(bin_dir / "python3", "exit 0")
            stub(bin_dir / "xcrun", "exit 0")
            stub(bin_dir / "git", 'case "$*" in *describe*) echo v8.9.9;; *rev-parse*) echo ba940d2;; esac')
            env = dict(os.environ)
            env["PATH"] = str(bin_dir) + os.pathsep + env["PATH"]
            env["TESSERA_BUILD_ROOT"] = str(root / "build")
            env["INIT_OTHER_JOBS"] = "1"  # every check needs the slot the one before it held
            reader, writer = os.pipe()
            os.close(reader)
            proc = subprocess.Popen(
                ["/bin/zsh", str(REPO / "init.sh"), "--json", str(root / "tests.json")],
                cwd=REPO, env=env, stdout=writer, stderr=writer, start_new_session=True,
            )
            os.close(writer)
            try:
                # 3 s on a quiet Mac, over 180 s at load 900; only a hang reaches the limit.
                proc.wait(timeout=600)
            except subprocess.TimeoutExpired:
                self.fail("init.sh still waits for a queue slot after its reader went away")
            finally:
                if proc.poll() is None:
                    # Our own session, and its leader is alive, so the group is ours.
                    os.killpg(proc.pid, signal.SIGKILL)
                    proc.wait()
            self.assertEqual(proc.returncode, 1)
            self.assertIn("checks", json.loads((root / "tests.json").read_text()))
            deadline = time.monotonic() + 45
            while True:
                try:
                    os.killpg(proc.pid, 0)
                except ProcessLookupError:
                    break
                except PermissionError:  # only zombies are left, waiting to be reaped
                    pass
                self.assertLess(time.monotonic(), deadline, "init.sh left processes behind")
                time.sleep(0.2)

    def test_init_interrupt_kills_term_resistant_child(self):
        import signal
        import time

        with tempfile.TemporaryDirectory(prefix="tessera-review-") as directory:
            root = Path(directory)
            bin_dir = root / "bin"
            bin_dir.mkdir()
            pinned_rustc(root)
            rustc = root / "toolchain" / "bin" / "rustc"
            stub(
                bin_dir / "rustup",
                f'case "$1" in\n  which) echo "{rustc}";;\n  run) shift 2; "$@";;\nesac',
            )
            pid_file = root / "stubborn.pid"
            # Stub cargo spawns a TERM-ignoring child and records its PID.
            stub(
                bin_dir / "cargo",
                f'sh -c \'trap "" TERM; echo $$ > "{pid_file}"; sleep 30\' &\nwait',
            )
            stub(bin_dir / "python3", "exit 0")
            stub(bin_dir / "xcrun", "exit 0")
            stub(bin_dir / "git", 'case "$*" in *describe*) echo v8.9.9;; *rev-parse*) echo ba940d2;; esac')
            env = dict(os.environ)
            env["PATH"] = str(bin_dir) + os.pathsep + env["PATH"]
            env["TESSERA_BUILD_ROOT"] = str(root / "build")
            proc = subprocess.Popen(
                ["/bin/zsh", str(REPO / "init.sh"), "--json", str(root / "tests.json")],
                cwd=REPO, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                start_new_session=True,
            )
            child_pid = None
            try:
                deadline = time.monotonic() + 60
                while not pid_file.exists() or not pid_file.read_text().strip():
                    if time.monotonic() > deadline:
                        self.fail("stubborn child never wrote its PID")
                    time.sleep(0.05)
                child_pid = int(pid_file.read_text().strip())
                proc.send_signal(signal.SIGINT)
                rc = proc.wait(timeout=60)
                self.assertEqual(rc, 130)
                with self.assertRaises(ProcessLookupError):
                    os.kill(child_pid, 0)
            finally:
                # The leader has usually exited by now, and its process group id may belong to
                # another session's group (this machine runs several agents): signal only our own
                # live group, and treat a refused signal as "already gone".
                if proc.poll() is None:
                    try:
                        os.killpg(proc.pid, signal.SIGKILL)
                    except (ProcessLookupError, PermissionError):
                        pass
                    proc.kill()
                    try:
                        proc.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        pass
                if child_pid is not None:
                    try:
                        os.kill(child_pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass

    def test_init_overlaps_test_and_release_build_after_save_orderings(self):
        with tempfile.TemporaryDirectory(prefix="tessera-review-") as directory:
            root = Path(directory)
            bin_dir = root / "bin"
            rustc = pinned_rustc(root)
            events = root / "events.log"
            stub(bin_dir / "rustup",
                 f'case "$1" in which) echo "{rustc}";; run) shift 2; exec "$@";; esac')
            stub(bin_dir / "cargo",
                 f'case "$*" in\n'
                 f'  *--message-format=json*)\n'
                 f'    echo \'{{"reason":"compiler-artifact","executable":"/stub/t","profile":{{"test":true}}}}\'\n'
                 f'    ;;\n'
                 f'  *--skip*)\n'
                 f'    echo "test-start:$CARGO_TARGET_DIR" >> "{events}"\n'
                 f'    sleep 0.5\n'
                 f'    echo "test-end" >> "{events}"\n'
                 f'    ;;\n'
                 f'  *"documents::one_rule_checker::"*)\n'
                 f'    echo "save-start" >> "{events}"\n'
                 f'    sleep 0.3\n'
                 f'    echo "save-end" >> "{events}"\n'
                 f'    ;;\n'
                 f'  *--release*)\n'
                 f'    echo "release-start:$CARGO_TARGET_DIR" >> "{events}"\n'
                 f'    sleep 0.5\n'
                 f'    echo "release-end" >> "{events}"\n'
                 f'    ;;\n'
                 f'esac\nexit 0')
            stub(bin_dir / "nm",
                 'case "$1" in\n'
                 '  -gU) printf " T _tl_new\\n T _npp_regex_new\\n T _uchardet_new\\n";;\n'
                 '  -u) printf "___asan_report_load4\\n___ubsan_handle_x\\n";;\n'
                 'esac')
            real_python = os.path.realpath(os.sys.executable)
            stub(bin_dir / "python3",
                 f'case "$*" in *" -c "*) exec "{real_python}" "$@";; esac\nexit 0')
            stub(bin_dir / "xcrun",
                 'if [ "$1" = swiftc ]; then\n'
                 '  while [ $# -gt 0 ]; do\n'
                 '    [ "$1" = -o ] && { printf "#!/bin/sh\\nexit 0\\n" > "$2"; chmod +x "$2"; }\n'
                 '    shift\n'
                 '  done\n'
                 '  exit 0\n'
                 'fi\n'
                 'exec /usr/bin/xcrun "$@"')
            stub(bin_dir / "git",
                 'case "$*" in *describe*) echo v8.9.9;; *rev-parse*) echo ba940d2;; esac')
            build = root / "build"
            stub(build / "cargo-target-release" / "release" / "tessera", "exit 0")
            env = dict(os.environ)
            env.pop("CARGO_TARGET_DIR", None)
            env["PATH"] = str(bin_dir) + os.pathsep + env["PATH"]
            env["TESSERA_BUILD_ROOT"] = str(build)
            json_path = root / "tests.json"
            result = subprocess.run(
                ["/bin/zsh", str(REPO / "init.sh"), "--json", str(json_path)],
                cwd=REPO, env=env, capture_output=True, text=True, timeout=30,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            lines = events.read_text().splitlines()
            save_end = lines.index("save-end")
            test_start = next(i for i, l in enumerate(lines) if l.startswith("test-start:"))
            release_start = next(i for i, l in enumerate(lines) if l.startswith("release-start:"))
            test_end = lines.index("test-end")
            release_end = lines.index("release-end")
            # save-orderings finishes before either test or release-build starts.
            self.assertLess(save_end, test_start, lines)
            self.assertLess(save_end, release_start, lines)
            # test and release-build overlap (both start before either finishes) on separate dirs.
            self.assertLess(test_start, release_end, lines)
            self.assertLess(release_start, test_end, lines)
            self.assertEqual(lines[test_start], f"test-start:{build / 'cargo-target'}")
            self.assertEqual(lines[release_start], f"release-start:{build / 'cargo-target-release'}")

    def test_init_app_release_checks_apply_nice_and_job_cap(self):
        with tempfile.TemporaryDirectory(prefix="tessera-review-") as directory:
            root = Path(directory)
            pinned_rustc(root)
            env = dict(os.environ)
            env["PATH"] = str(root / "bin") + os.pathsep + env["PATH"]
            env["TESSERA_BUILD_ROOT"] = str(root / "build")
            env["INIT_RELEASE_JOBS"] = "3"
            plan = subprocess.run(
                ["/bin/zsh", str(REPO / "init.sh"), "--app", "--print-plan"],
                cwd=REPO, env=env, capture_output=True, text=True, timeout=60,
            )
            self.assertEqual(plan.returncode, 0, plan.stderr)
            app_lines = {
                line.split()[0]: line
                for line in plan.stdout.splitlines()
                if not line.startswith(("results ", "env "))
            }
            self.assertNotIn("release-build", app_lines, plan.stdout)
            self.assertIn("app", app_lines, plan.stdout)
            self.assertIn("perf-probe-off", app_lines, plan.stdout)
            self.assertIn("CARGO_BUILD_JOBS=3", app_lines["app"])
            self.assertIn("nice -n 15", app_lines["app"])

            base_plan = subprocess.run(
                ["/bin/zsh", str(REPO / "init.sh"), "--print-plan"],
                cwd=REPO, env=env, capture_output=True, text=True, timeout=60,
            )
            self.assertEqual(base_plan.returncode, 0, base_plan.stderr)
            base_lines = {
                line.split()[0]: line
                for line in base_plan.stdout.splitlines()
                if not line.startswith(("results ", "env "))
            }
            self.assertIn("release-build", base_lines, base_plan.stdout)
            self.assertNotIn("app", base_lines, base_plan.stdout)
            self.assertIn("CARGO_BUILD_JOBS=3", base_lines["release-build"])
            self.assertIn("nice -n 15", base_lines["release-build"])


class SweepMenu(unittest.TestCase):
    """The driver never lists a closed menu; the sweep reads the items its refusal names."""

    LEVELS = {
        (): ["File", "Edit", "Language"],
        ("File",): ["New", 'Say "hi"', "Save As…"],
        ("Language",): ["C", "XML"],
        ("Language", "C"): ["C", "C++"],
    }

    def setUp(self):
        spec = importlib.util.spec_from_file_location("sweep", REPO / "tools/sweep/sweep.py")
        self.sweep = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.sweep)
        self.asked = []
        self.sweep.cua = self.driver
        self.app = self.sweep.App(Path("Tessera.app"), Path("."), lambda _: None)
        self.app.proc = type("Process", (), {"pid": 1})()
        self.app.front = lambda: None
        self.app.wid = lambda: 1
        self.app.load_menu()

    def driver(self, _tool, args):
        *path, last = args["path"]
        if last != self.sweep.NO_ITEM:
            return 1, {"status": "refused", "refusal": self.refusal}
        self.asked.append(tuple(path))
        if tuple(path) not in self.LEVELS:
            return 1, {"refusal": {"message": "the menu did not open"}}
        items = ", ".join(json.dumps(i, ensure_ascii=False) for i in self.LEVELS[tuple(path)])
        return 1, {"refusal": {"message": f"\"x\" was not found. Items there: {items}. No menu is open."}}

    def test_paths_resolve_to_live_labels(self):
        for table, live in [
            (["File", "Save As..."], ["File", "Save As…"]),
            (["File", 'Say "hi"'], ["File", 'Say "hi"']),
            (["Language", "C", "C++"], ["Language", "C", "C++"]),
            (["Language", "X", "XML"], ["Language", "XML"]),  # a grouping level the live menu lacks
            (["File", "Gone"], None),
        ]:
            self.assertEqual(self.app.resolve(table), live)
        self.assertEqual(len(self.asked), len(set(self.asked)), "a level was read twice")

    def test_a_wildcard_reads_its_level_again(self):
        self.assertEqual(self.app.resolve(["File", "S*"]), ["File", 'Say "hi"'])
        with unittest.mock.patch.dict(self.LEVELS, {("File",): ["Send"]}):
            self.assertEqual(self.app.resolve(["File", "S*"]), ["File", "Send"])

    def test_only_a_refusal_of_the_item_itself_counts_as_disabled(self):
        self.app.start = lambda _: setattr(self.app, "state_key", None)
        self.app.alive = lambda: True
        self.app.shot = lambda *_: None
        self.app.dialogs = lambda: []
        run = self.sweep.Sweep(self.app, {"commands": {}}, Path("."), lambda _: None)
        row = {"menu": "File", "command": "New", "id": "IDM_TEST", "status": "missing: test", "performed": False}
        run.table = {"IDM_TEST": row}
        unavailable = "menu_path_unavailable"
        for code, message, result in [
            (unavailable, "invoke_menu: path segment 1 is disabled. No menu is open.", "disabled"),
            (unavailable, "invoke_menu: path segment 0 is disabled. No menu is open.", "fail"),
            (unavailable, 'invoke_menu: path segment 1 "New" was not found. Items there: "Show disabled"', "fail"),
            ("ax_error", "accessibility is disabled", "fail"),
        ]:
            self.refusal = {"code": code, "message": message}
            self.assertEqual(run.run_one(row)["result"], result, message)
        # A driver that does not answer fails this row and leaves the rest of the run to go on.
        with unittest.mock.patch.dict(self.LEVELS, clear=True):
            self.app.levels = {}
            failed = run.run_one(row)
        self.assertEqual(failed["result"], "fail")
        self.assertIn("did not open", failed["evidence"])

    def test_a_toggle_is_read_once_its_control_is_there(self):
        self.app.dialogs = lambda: []
        reads = iter([{}, {"Other": {"value": "0"}}, {"Word wrap": {"value": None}}, {"Word wrap": {"value": "0"}}])
        self.app.toggles = lambda: next(reads)
        run = self.sweep.Sweep(self.app, {"commands": {}}, Path("."), lambda _: None)
        context = type("Context", (), {"last": None, "baseline_shot": None})()
        before = run.capture(context, [{"kind": "toggle", "label": "Word wrap"}])
        self.assertEqual(before["toggles"], {"Word wrap": {"value": "0"}})

    def test_a_toggle_whose_first_value_is_unknown_does_not_pass(self):
        run = self.sweep.Sweep(self.app, {"commands": {}}, Path("."), lambda _: None)
        self.app.toggles = lambda: {"Word wrap": {"value": "0"}}
        context = type("Context", (), {"docs": {}, "last": None})()
        check = {"kind": "toggle", "label": "Word wrap"}
        for first, result in [(None, "fail"), ("0", "fail"), ("1", "pass")]:
            before = {"toggles": {"Word wrap": {"value": first}}}
            self.assertEqual(run.check(context, check, before)[0], result, first)

    def test_a_lost_window_or_a_failed_restart_fails_the_row_and_not_the_run(self):
        def lost(*_):
            raise self.sweep.DriverError("no main window")

        with tempfile.TemporaryDirectory(prefix="tessera-sweep-") as directory:
            self.app.wid = self.app.start = lost
            self.app.dialogs = lambda: []
            self.app.levels = {}
            run = self.sweep.Sweep(self.app, {"commands": {}}, Path(directory), lambda _: None)
            row = {"menu": "File", "command": "New", "id": "IDM_TEST", "status": "missing", "performed": False}
            run.table = {"IDM_TEST": row}
            self.app.proc = type("Process", (), {"pid": 1, "returncode": 1})()
            for alive in (True, False):
                self.app.alive = lambda alive=alive: alive
                failed = run.run_one(row)
                self.assertEqual((failed["result"], failed["shot"]), ("fail", None))
                self.assertIn("no main window", failed["evidence"])

    def test_a_panel_is_cancelled_in_any_language(self):
        clicked = []

        def driver(tool, args):
            if tool == "click":
                clicked.append(args["element_token"])
                return 0, {}
            return 0, {"elements": [
                {"role": "AXButton", "label": "Abrir", "automation_id": "OKButton", "element_token": "open"},
                {"role": "AXButton", "label": "Cancelar", "automation_id": "CancelButton", "element_token": "cancel"},
            ]}

        self.sweep.cua = driver
        self.app.main_window = lambda: None
        self.assertTrue(self.app.click_button(7, self.sweep.SYSTEM_CANCEL[0]))
        self.assertEqual(clicked, ["cancel"])


if __name__ == "__main__":
    unittest.main(verbosity=2)
