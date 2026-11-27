"""Tests for tools/vendor_zed.py: what --check must catch, and what must never enter the vendored
tree. They read cargo's checkout of the pinned Zed revision and never write to it; changes are
made in temporary copies and in a shared scratch clone.

usage: python3 -I tools/vendor_zed_test.py
"""
import contextlib
import importlib.util
import io
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

TOOLS = pathlib.Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("vendor_zed", TOOLS / "vendor_zed.py")
vendor_zed = importlib.util.module_from_spec(spec)
spec.loader.exec_module(vendor_zed)

TAG, REV = vendor_zed.pinned_zed()
CHECKOUT = vendor_zed.checkout(REV)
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


def git(*args, cwd):
    subprocess.run(
        ["git", "-c", "user.name=test", "-c", "user.email=test@invalid", *args],
        cwd=cwd,
        check=True,
        capture_output=True,
    )


class VendorZedTest(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory(prefix="vendor-zed-test-")
        self.addCleanup(scratch.cleanup)
        self.scratch = pathlib.Path(scratch.name)

    def expected(self, crate, zed_root=CHECKOUT, rev=REV):
        built = self.scratch / "expected" / crate
        built.mkdir(parents=True)
        vendor_zed.build(crate, built, zed_root, TAG, rev)
        return built

    def vendored_copy(self, crate):
        copy = self.scratch / "vendored" / crate
        shutil.copytree(vendor_zed.target(crate), copy, symlinks=True)
        return copy

    def refused(self, crate, zed_root, rev=REV):
        with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()) as err:
            self.expected(crate, zed_root, rev)
        return err.getvalue()

    def clone(self, crate):
        """A shared clone of cargo's checkout with only the vendored crate checked out."""
        clone = self.scratch / "zed" / crate
        git("clone", "--quiet", "--shared", "--no-checkout", str(CHECKOUT), str(clone), cwd=self.scratch)
        git("sparse-checkout", "set", "--no-cone", f"/crates/{crate}/", cwd=clone)
        git("checkout", "--quiet", "--detach", REV, cwd=clone)
        return clone

    def committed(self, clone, message):
        git("add", "-A", cwd=clone)
        git("commit", "--quiet", "-m", message, cwd=clone)
        return subprocess.run(
            ["git", "rev-parse", "HEAD"], cwd=clone, check=True, capture_output=True, text=True
        ).stdout.strip()

    def each_crate(self):
        for crate in vendor_zed.CRATES:
            with self.subTest(crate=crate):
                yield crate, SOURCES[crate]

    def test_cargo_toml_mismatched_tag_is_refused(self):
        bad_toml = self.scratch / "Cargo.toml"
        bad_toml.write_text(
            '[dependencies]\neditor = { git = "https://github.com/zed-industries/zed", tag = "v1.0.0" }\n',
            encoding="utf-8",
        )
        with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()) as err:
            vendor_zed.check_cargo_toml_tags(bad_toml, TAG)
        self.assertIn("do not match tag", err.getvalue())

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
        text = vendor_zed.manifest("workspace", upstream, zed, TAG)
        self.assertIn('name = "workspace"', text)
        self.assertIn('edition = "2024"', text)

    def test_a_mode_flip_is_found(self):
        for crate, source in self.each_crate():
            copy = self.vendored_copy(crate)
            (copy / source).chmod(0o755)
            self.assertEqual(vendor_zed.differences(self.expected(crate), copy), [f"mode {source}"])

    def test_an_extra_symlink_is_found(self):
        for crate, source in self.each_crate():
            copy = self.vendored_copy(crate)
            (copy / "src/link.rs").symlink_to(pathlib.Path(source).name)
            self.assertEqual(vendor_zed.differences(self.expected(crate), copy), ["extra src/link.rs"])

    def test_an_empty_folder_is_found(self):
        for crate, _ in self.each_crate():
            copy = self.vendored_copy(crate)
            (copy / "src/empty").mkdir()
            self.assertEqual(
                vendor_zed.differences(self.expected(crate), copy), ["extra folder src/empty"]
            )

    def test_a_modified_checkout_is_refused(self):
        for crate, source in self.each_crate():
            clone = self.clone(crate)
            with open(clone / f"crates/{crate}" / source, "a", encoding="utf-8") as file:
                file.write("// local change\n")
            self.assertIn("local changes", self.refused(crate, clone))

    def test_an_untracked_file_in_the_checkout_is_refused(self):
        for crate, _ in self.each_crate():
            clone = self.clone(crate)
            (clone / f"crates/{crate}/src/untracked.rs").write_text("", encoding="utf-8")
            self.assertIn("local changes", self.refused(crate, clone))

    def test_the_committed_mode_is_vendored(self):
        for crate, source in self.each_crate():
            clone = self.clone(crate)
            committed = f"crates/{crate}/{source}"
            os.chmod(clone / committed, 0o755)
            git("update-index", "--chmod=+x", committed, cwd=clone)
            built = self.expected(crate, clone, self.committed(clone, "exec bit"))
            self.assertTrue(os.access(built / source, os.X_OK), "the committed mode is kept")

    def test_an_unexpected_upstream_symlink_is_refused(self):
        for crate, source in self.each_crate():
            clone = self.clone(crate)
            (clone / f"crates/{crate}/src/link.rs").symlink_to(pathlib.Path(source).name)
            self.assertIn("src/link.rs", self.refused(crate, clone, self.committed(clone, "symlink")))

    def test_a_feature_naming_the_workspace_crate_is_kept(self):
        zed = '[workspace]\n[workspace.package]\nedition = "2024"\n[workspace.dependencies]\n'
        upstream = '[package]\nedition.workspace = true\n[features]\ntest-support = [\n    "workspace/test-support",\n]\n'
        text = vendor_zed.manifest("editor", upstream, zed, TAG)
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
