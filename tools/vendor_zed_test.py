"""Tests for tools/vendor_zed.py: what --check must catch, and what must never enter the vendored
tree. They read cargo's checkout of the pinned Zed revision and never write to it; changes are
made in temporary copies and in a shared scratch clone.

usage: python3 -I tools/vendor_zed_test.py
"""
import concurrent.futures
import contextlib
import importlib.util
import io
import os
import pathlib
import shutil
import subprocess
import tempfile
import threading
import unittest

TOOLS = pathlib.Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("vendor_zed", TOOLS / "vendor_zed.py")
vendor_zed = importlib.util.module_from_spec(spec)
spec.loader.exec_module(vendor_zed)

PINS = {url: vendor_zed.pinned(url) for url in (vendor_zed.ZED_URL, vendor_zed.GPUI_URL)}
CHECKOUTS = {url: vendor_zed.checkout(source) for url, source in PINS.items()}
ZED = PINS[vendor_zed.ZED_URL]
# One committed source file of each vendored crate, for the tests that change one.
SOURCES = {
    "agent_servers": "src/acp/v1.rs",
    "editor": "src/hover_links.rs",
    "gpui": "src/text_system.rs",
    "gpui_apple": "src/text_system.rs",
    "language": "src/text_diff.rs",
    "paths": "src/paths.rs",
    "project": "src/buffer_store.rs",
    "project_panel": "src/project_panel.rs",
    "ui": "src/components/tab.rs",
    "workspace": "src/pane.rs",
}


def pin(crate):
    return PINS[vendor_zed.source_url(crate)]


def checkout(crate):
    return CHECKOUTS[vendor_zed.source_url(crate)]


def git(*args, cwd):
    subprocess.run(
        # The clone is disposable. Background Git maintenance can race its cleanup.
        ["git", "-c", "maintenance.auto=false", "-c", "user.name=test", "-c", "user.email=test@invalid", *args],
        cwd=cwd,
        check=True,
        capture_output=True,
    )


_STDERR_LOCK = threading.Lock()
_WORKERS = min(len(vendor_zed.CRATES), max(1, os.cpu_count() or 4))


class VendorZedTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._class_scratch = tempfile.TemporaryDirectory(prefix="vendor-zed-expected-")
        base = pathlib.Path(cls._class_scratch.name)

        def build_default(crate):
            built = base / crate
            built.mkdir(parents=True)
            vendor_zed.build(crate, built, checkout(crate), pin(crate))
            return crate, built

        with concurrent.futures.ThreadPoolExecutor(max_workers=_WORKERS) as pool:
            cls._default_expected = dict(pool.map(build_default, vendor_zed.CRATES))

    @classmethod
    def tearDownClass(cls):
        cls._class_scratch.cleanup()

    def setUp(self):
        scratch = tempfile.TemporaryDirectory(prefix="vendor-zed-test-")
        self.addCleanup(scratch.cleanup)
        self.scratch = pathlib.Path(scratch.name)

    def expected(self, crate, upstream_root=None, rev=None):
        if upstream_root is None and rev is None:
            return self._default_expected[crate]
        built = self.scratch / "expected" / crate
        built.mkdir(parents=True, exist_ok=True)
        source = pin(crate)
        vendor_zed.build(crate, built, upstream_root, source._replace(rev=rev or source.rev))
        return built

    def vendored_copy(self, crate):
        copy = self.scratch / "vendored" / crate
        shutil.copytree(vendor_zed.target(crate), copy, symlinks=True)
        return copy

    def refused(self, crate, upstream_root, rev=None):
        with _STDERR_LOCK, self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()) as err:
            self.expected(crate, upstream_root, rev)
        return err.getvalue()

    def clone(self, crate):
        """A shared clone of cargo's checkout with only the vendored crate checked out."""
        clone = self.scratch / "zed" / crate
        git("clone", "--quiet", "--shared", "--no-checkout", str(checkout(crate)), str(clone), cwd=self.scratch)
        git("sparse-checkout", "set", "--no-cone", f"/crates/{crate}/", cwd=clone)
        git("checkout", "--quiet", "--detach", pin(crate).rev, cwd=clone)
        return clone

    def committed(self, clone, message):
        git("add", "-A", cwd=clone)
        git("commit", "--quiet", "-m", message, cwd=clone)
        return subprocess.run(
            ["git", "rev-parse", "HEAD"], cwd=clone, check=True, capture_output=True, text=True
        ).stdout.strip()

    def map_crates(self, fn):
        with concurrent.futures.ThreadPoolExecutor(max_workers=_WORKERS) as pool:
            return list(pool.map(lambda crate: (crate, fn(crate, SOURCES[crate])), vendor_zed.CRATES))

    def test_cargo_toml_mismatched_pins_are_refused(self):
        for source, stale in ((ZED, 'tag = "v1.0.0"'), (PINS[vendor_zed.GPUI_URL], f'rev = "{"0" * 40}"')):
            with self.subTest(source=source):
                bad_toml = self.scratch / "Cargo.toml"
                bad_toml.write_text(
                    f'[dependencies]\nstale = {{ git = "{source.url}", {stale} }}\n', encoding="utf-8"
                )
                with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()) as err:
                    vendor_zed.check_cargo_toml_pins(bad_toml, source)
                self.assertIn("do not match", err.getvalue())

    def test_two_revisions_of_one_repository_are_refused(self):
        lock = "".join(
            f'source = "git+{vendor_zed.GPUI_URL}?rev={rev * 40}#{rev * 40}"\n' for rev in "ab"
        )
        with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()) as err:
            vendor_zed.pinned(vendor_zed.GPUI_URL, lock)
        self.assertIn("names 2 sources", err.getvalue())

    def test_missing_patch_file_in_ledger_is_refused(self):
        ledger = self.scratch / "portability-ledger.csv"
        ledger.write_text("upstream_path,tessera_path,class,reason,milestone\n", encoding="utf-8")
        patches = self.scratch / "patches"
        patches.mkdir()
        (patches / "editor.patch").write_text("--- a/src/unlisted.rs\n", encoding="utf-8")
        with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()) as err:
            vendor_zed.check_portability_ledger(ledger, patches)
        self.assertIn("vendor/zed/editor/src/unlisted.rs", err.getvalue())

    def test_a_crate_named_workspace_keeps_its_name(self):
        zed = '[workspace]\n[workspace.package]\nedition = "2024"\n[workspace.dependencies]\n'
        upstream = '[package]\nname = "workspace"\nedition.workspace = true\n'
        text = vendor_zed.manifest("workspace", upstream, zed, ZED)
        self.assertIn('name = "workspace"', text)
        self.assertIn('edition = "2024"', text)

    def test_a_mode_flip_is_found(self):
        def check(crate, source):
            copy = self.vendored_copy(crate)
            (copy / source).chmod(0o755)
            return source, vendor_zed.differences(self.expected(crate), copy)

        for crate, (source, diffs) in self.map_crates(check):
            with self.subTest(crate=crate):
                self.assertEqual(diffs, [f"mode {source}"])

    def test_an_extra_symlink_is_found(self):
        def check(crate, source):
            copy = self.vendored_copy(crate)
            (copy / "src/link.rs").symlink_to(pathlib.Path(source).name)
            return vendor_zed.differences(self.expected(crate), copy)

        for crate, diffs in self.map_crates(check):
            with self.subTest(crate=crate):
                self.assertEqual(diffs, ["extra src/link.rs"])

    def test_an_empty_folder_is_found(self):
        def check(crate, _source):
            copy = self.vendored_copy(crate)
            (copy / "src/empty").mkdir()
            return vendor_zed.differences(self.expected(crate), copy)

        for crate, diffs in self.map_crates(check):
            with self.subTest(crate=crate):
                self.assertEqual(diffs, ["extra folder src/empty"])

    def test_a_modified_checkout_is_refused(self):
        def prepare(crate, source):
            clone = self.clone(crate)
            with open(clone / f"crates/{crate}" / source, "a", encoding="utf-8") as file:
                file.write("// local change\n")
            return clone

        for crate, clone in self.map_crates(prepare):
            with self.subTest(crate=crate):
                self.assertIn("local changes", self.refused(crate, clone))

    def test_an_untracked_file_in_the_checkout_is_refused(self):
        def prepare(crate, _source):
            clone = self.clone(crate)
            (clone / f"crates/{crate}/src/untracked.rs").write_text("", encoding="utf-8")
            return clone

        for crate, clone in self.map_crates(prepare):
            with self.subTest(crate=crate):
                self.assertIn("local changes", self.refused(crate, clone))

    def test_the_committed_mode_is_vendored(self):
        def check(crate, source):
            clone = self.clone(crate)
            committed = f"crates/{crate}/{source}"
            os.chmod(clone / committed, 0o755)
            git("update-index", "--chmod=+x", committed, cwd=clone)
            built = self.expected(crate, clone, self.committed(clone, "exec bit"))
            return os.access(built / source, os.X_OK)

        for crate, is_exec in self.map_crates(check):
            with self.subTest(crate=crate):
                self.assertTrue(is_exec, "the committed mode is kept")

    def test_an_unexpected_upstream_symlink_is_refused(self):
        def prepare(crate, source):
            clone = self.clone(crate)
            (clone / f"crates/{crate}/src/link.rs").symlink_to(pathlib.Path(source).name)
            return clone, self.committed(clone, "symlink")

        for crate, (clone, rev) in self.map_crates(prepare):
            with self.subTest(crate=crate):
                self.assertIn("src/link.rs", self.refused(crate, clone, rev))

    def test_a_feature_naming_the_workspace_crate_is_kept(self):
        zed = '[workspace]\n[workspace.package]\nedition = "2024"\n[workspace.dependencies]\n'
        upstream = '[package]\nedition.workspace = true\n[features]\ntest-support = [\n    "workspace/test-support",\n]\n'
        text = vendor_zed.manifest("editor", upstream, zed, ZED)
        self.assertIn('    "workspace/test-support",\n', text)
        self.assertIn('edition = "2024"\n', text)

    def test_a_new_file_patch_requires_a_ledger_row(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            patches_dir = root / "patches"
            patches_dir.mkdir()
            (patches_dir / "editor.patch").write_text(
                "--- /dev/null\n+++ b/src/brand_new.rs\n@@ -0,0 +1 @@\n+// added\n",
                encoding="utf-8",
            )
            ledger = root / "ledger.csv"
            ledger.write_text(
                "tessera_path,upstream_path,reason\n"
                "vendor/zed/editor,zed:crates/editor/src/existing.rs@v1.28.1,existing\n",
                encoding="utf-8",
            )
            import contextlib
            import io

            stderr = io.StringIO()
            with contextlib.redirect_stderr(stderr), self.assertRaises(SystemExit) as raised:
                vendor_zed.check_portability_ledger(ledger, patches_dir)
            self.assertEqual(raised.exception.code, 1)
            self.assertIn("vendor/zed/editor/src/brand_new.rs", stderr.getvalue())


if __name__ == "__main__":
    unittest.main()
