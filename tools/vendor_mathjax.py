#!/usr/bin/env python3
"""Vendors the MathJax files Agents Notes embeds, and checks them.

The set is chosen by category, not by what some test formulas loaded, because MathJax loads TeX
extensions and font ranges on demand: startup, core, the liteDOM adaptor, TeX input with every
extension, and SVG output with every New Computer Modern range.

    tools/vendor_mathjax.py --from <node_modules>   copy the set and rewrite MANIFEST.sha256
    tools/vendor_mathjax.py --check                 every file matches the manifest, none extra
"""

import argparse
import hashlib
import shutil
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEST = ROOT / "crates/agentnotes/vendor/mathjax"
MANIFEST = DEST / "MANIFEST.sha256"
VERSIONS = {"mathjax": "4.1.3", "@mathjax/mathjax-newcm-font": "4.1.3"}
CORE = [
    "mathjax/startup.js",
    "mathjax/core.js",
    "mathjax/adaptors/liteDOM.js",
    "mathjax/input/tex.js",
    "mathjax/output/svg.js",
    "@mathjax/mathjax-newcm-font/svg.js",
]
TREES = ["mathjax/input/tex/extensions", "@mathjax/mathjax-newcm-font/svg/dynamic"]
# The font package declares Apache-2.0 in package.json and ships no LICENSE; mathjax/LICENSE is that text.
NOTICES = ["mathjax/LICENSE", "@mathjax/mathjax-newcm-font/package.json"]


def wanted(modules: Path) -> list[str]:
    files = list(CORE) + list(NOTICES)
    for tree in TREES:
        files += sorted(
            p.relative_to(modules).as_posix() for p in (modules / tree).rglob("*.js")
        )
    return files


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def vendor(modules: Path) -> None:
    for package, version in VERSIONS.items():
        import json

        found = json.loads((modules / package / "package.json").read_text())["version"]
        if found != version:
            sys.exit(f"{package} is {found}, the pin is {version}")
    if DEST.exists():
        shutil.rmtree(DEST)
    lines = [f"# {name} {version}" for name, version in VERSIONS.items()]
    for rel in wanted(modules):
        target = DEST / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(modules / rel, target)
        lines.append(f"{digest(target)}  {rel}")
    MANIFEST.write_text("\n".join(lines) + "\n")
    print(f"vendored {len(lines) - len(VERSIONS)} files into {DEST.relative_to(ROOT)}")


def check() -> int:
    if not MANIFEST.is_file():
        print(f"{MANIFEST.relative_to(ROOT)} is missing")
        return 1
    listed = {}
    for line in MANIFEST.read_text().splitlines():
        if line and not line.startswith("#"):
            sha, rel = line.split("  ", 1)
            listed[rel] = sha
    present = {
        p.relative_to(DEST).as_posix()
        for p in DEST.rglob("*")
        if p.is_file() and p != MANIFEST
    }
    problems = [f"extra: {rel}" for rel in sorted(present - listed.keys())]
    for rel, sha in sorted(listed.items()):
        if rel not in present:
            problems.append(f"missing: {rel}")
        elif digest(DEST / rel) != sha:
            problems.append(f"changed: {rel}")
    for problem in problems:
        print(problem)
    if not problems:
        print(f"{len(listed)} MathJax files match MANIFEST.sha256")
    return 1 if problems else 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--from", dest="modules", type=Path)
    group.add_argument("--check", action="store_true")
    args = parser.parse_args()
    if args.check:
        return check()
    vendor(args.modules.resolve())
    return check()


if __name__ == "__main__":
    sys.exit(main())
