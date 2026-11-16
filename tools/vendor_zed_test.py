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
SOURCE_FILE = f"crates/{vendor_zed.CRATE}/src/text_diff.rs"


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

    def expected(self, zed_root=CHECKOUT, rev=REV):
        built = self.scratch / "expected"
        built.mkdir()
        vendor_zed.build(built, zed_root, TAG, rev)
        return built

    def vendored_copy(self):
        copy = self.scratch / "vendored"
        shutil.copytree(vendor_zed.TARGET, copy, symlinks=True)
        return copy

    def refused(self, zed_root, rev=REV):
        with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()) as err:
            self.expected(zed_root, rev)
        return err.getvalue()

    def clone(self):
        """A shared clone of cargo's checkout with only the vendored crate checked out."""
        clone = self.scratch / "zed"
        git("clone", "--quiet", "--shared", "--no-checkout", str(CHECKOUT), str(clone), cwd=self.scratch)
        git("sparse-checkout", "set", "--no-cone", f"/crates/{vendor_zed.CRATE}/", cwd=clone)
        git("checkout", "--quiet", "--detach", REV, cwd=clone)
        return clone

    def test_the_vendored_tree_matches(self):
        self.assertEqual(vendor_zed.differences(self.expected(), vendor_zed.TARGET), [])

    def test_an_extra_symlink_is_found(self):
        copy = self.vendored_copy()
        (copy / "src/link.rs").symlink_to("text_diff.rs")
        self.assertEqual(vendor_zed.differences(self.expected(), copy), ["extra src/link.rs"])

    def test_a_modified_checkout_is_refused(self):
        clone = self.clone()
        with open(clone / SOURCE_FILE, "a", encoding="utf-8") as file:
            file.write("// local change\n")
        self.assertIn("local changes", self.refused(clone))

    def test_an_untracked_file_in_the_checkout_is_refused(self):
        clone = self.clone()
        (clone / f"crates/{vendor_zed.CRATE}/src/untracked.rs").write_text("", encoding="utf-8")
        self.assertIn("local changes", self.refused(clone))



if __name__ == "__main__":
    unittest.main()
