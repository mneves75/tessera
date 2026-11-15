"""Failure-injection tests for init.sh and build.sh (from the 0.3.0 review); they never build or
install the real app. Run: python3 -I tests/scripts_test.py"""

import os
from pathlib import Path
import subprocess
import tempfile
import unittest


REPO = Path(__file__).resolve().parents[1]


class ScriptReview(unittest.TestCase):
    def test_init_fails_when_results_cannot_be_written(self):
        with tempfile.TemporaryDirectory(prefix="tessera-review-") as directory:
            root = Path(directory)
            bin_dir = root / "bin"
            bin_dir.mkdir()
            # Isolate the runner's result handling from the cost/outcome of its checks.
            for name, body in {
                "rustup": "exit 0",
                "python3": "exit 0",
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
                cwd=REPO, env=env, capture_output=True, text=True, timeout=15,
            )
            self.assertFalse(result_path.exists())
            self.assertNotEqual(
                result.returncode, 0,
                f"runner reported success without results: {result.stdout}\n{result.stderr}",
            )

    def test_install_failure_restores_valid_app_with_existing_previous(self):
        # Execute the actual install block, changing only its destination to a fixture.
        source = (REPO / "build.sh").read_text()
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
                capture_output=True, text=True, timeout=15,
            )
            self.assertNotEqual(result.returncode, 0, result.stdout)
            restored = apps / "Tessera.app" / "Contents" / "Info.plist"
            self.assertTrue(restored.exists(), "rollback did not restore a valid app bundle")
            self.assertEqual(restored.read_text(), "current", "rollback restored the wrong build")


if __name__ == "__main__":
    unittest.main(verbosity=2)
