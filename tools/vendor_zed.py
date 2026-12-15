#!/usr/bin/env python3
"""Rebuild vendor/zed/<crate> for each crate in CRATES from cargo's checkout of the pinned Zed
revision (ADR 0016, ADR 0018).

Each tree is upstream's crates/<crate> byte for byte and mode for mode, without the symlinks named
in OMITTED_SYMLINKS, with vendor/zed/<crate>.patch applied when that file exists; --check also
fails on an extra symlink or empty folder. Cargo.toml is the one generated file:
outside Zed's workspace no `workspace = true` key parses, so each one is written out from Zed's root
Cargo.toml (a Zed crate becomes a git dependency at the pinned tag), and [lints] and
[dev-dependencies], which only Zed's own workspace builds, are left out.

The revision comes from Cargo.lock's Zed source; the checkout is the one cargo keeps under
$CARGO_HOME/git/checkouts (run `cargo fetch` when it is missing). Files are read from the objects
committed at that revision, never from the checkout's working tree, and a checkout with local
changes in the crate or the root Cargo.toml is refused. The patch is applied with `git apply`,
which refuses context that does not match. Tests: tools/vendor_zed_test.py.

usage: python3 -I tools/vendor_zed.py [--check]
  --check  build the trees elsewhere and exit 1 when a vendor/zed/<crate> differs from its own.
"""
import argparse
import concurrent.futures
import csv
import filecmp
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib

ROOT = pathlib.Path(__file__).resolve().parent.parent
# The Zed crates Tessera vendors, each with a row in docs/spec/portability-ledger.csv.
CRATES = ("agent_servers", "editor", "gpui", "gpui_apple", "language", "paths", "project", "project_panel", "ui", "workspace")
APACHE_CRATES = {"gpui", "gpui_apple"}
ZED_URL = "https://github.com/zed-industries/zed"
DROPPED_SECTIONS = {"lints", "dev-dependencies"}
FILE_MODES = {"100644": 0o644, "100755": 0o755}
# Upstream symlinks left out of the vendored tree, each with its reason; any other one fails.
OMITTED_SYMLINKS = {
    "LICENSE-GPL": "points at Zed's root ../../LICENSE-GPL, outside the crate; Tessera is GPL-3 too",
}


def fail(message):
    print(f"vendor_zed: {message}", file=sys.stderr)
    sys.exit(1)


def pinned_zed():
    """(tag, rev) of the Zed source in Cargo.lock; every Zed package must name the same one."""
    lock = (ROOT / "Cargo.lock").read_text(encoding="utf-8")
    pattern = r'source = "git\+' + re.escape(ZED_URL) + r'\?tag=([^#"]+)#([0-9a-f]{40})"'
    sources = set(re.findall(pattern, lock))
    if len(sources) != 1:
        fail(f"Cargo.lock names {len(sources)} Zed sources, expected one: {sorted(sources)}")
    return sources.pop()


def check_cargo_toml_tags(cargo_toml_path, expected_tag):
    """Verify every Zed git dependency in Cargo.toml uses `expected_tag`."""
    data = tomllib.loads(cargo_toml_path.read_text(encoding="utf-8"))
    deps = data.get("workspace", {}).get("dependencies", {}) or data.get("dependencies", {})
    zed_tags = {
        name: spec.get("tag")
        for name, spec in deps.items()
        if isinstance(spec, dict) and spec.get("git") == ZED_URL
    }
    bad = {name: tag for name, tag in zed_tags.items() if tag != expected_tag}
    if bad:
        fail(f"Cargo.toml Zed dependencies do not match tag {expected_tag}: {bad}")
    if not zed_tags:
        fail("Cargo.toml has no Zed git dependencies")


def _expand_braces(text):
    match = re.search(r"\{([^{}]+)\}", text)
    if not match:
        return [text]
    out = []
    for part in match.group(1).split(","):
        out.extend(_expand_braces(text[: match.start()] + part.strip() + text[match.end() :]))
    return out


def check_portability_ledger(ledger_path, patches_dir):
    """Verify every file modified by vendor/zed/*.patch has a row in portability-ledger.csv."""
    covered = set()
    with ledger_path.open(encoding="utf-8", newline="") as handle:
        for row in csv.DictReader(handle):
            for path in _expand_braces(row["tessera_path"]):
                covered.add(path)
            upstream = row["upstream_path"]
            if upstream.startswith("zed:crates/"):
                body = upstream.removeprefix("zed:crates/").split("@", 1)[0]
                for path in _expand_braces(body):
                    covered.add(f"vendor/zed/{path}")
            if row["tessera_path"].startswith("vendor/zed/"):
                crate = row["tessera_path"].split("/")[2]
                for rel in re.findall(r"\bsrc/[A-Za-z0-9_/.-]+\.rs\b", row["reason"]):
                    covered.add(f"vendor/zed/{crate}/{rel}")
    missing = set()
    for patch in sorted(patches_dir.glob("*.patch")):
        crate = patch.stem
        for line in patch.read_text(encoding="utf-8").splitlines():
            rel = None
            if line.startswith("--- a/"):
                rel = line.removeprefix("--- a/")
            elif line.startswith("+++ b/"):
                rel = line.removeprefix("+++ b/")
            if rel is not None and rel != "/dev/null":
                full = f"vendor/zed/{crate}/{rel}"
                if full not in covered:
                    missing.add(full)
    if missing:
        fail(f"patched files missing from {ledger_path.name}: {sorted(missing)}")


def checkout(rev):
    cargo_home = pathlib.Path(os.environ.get("CARGO_HOME", pathlib.Path.home() / ".cargo"))
    for candidate in sorted(cargo_home.glob(f"git/checkouts/zed-*/{rev[:7]}")):
        head = subprocess.run(
            ["git", "-C", str(candidate), "rev-parse", "HEAD"],
            capture_output=True,
            text=True,
        )
        if head.returncode == 0 and head.stdout.strip() == rev:
            return candidate
    fail(f"no cargo checkout of Zed {rev} under {cargo_home}/git/checkouts; run `cargo fetch`")


def target(crate):
    return ROOT / "vendor/zed" / crate


def patch_file(crate):
    return ROOT / "vendor/zed" / f"{crate}.patch"


def toml_value(value):
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, str):
        return json.dumps(value)
    if isinstance(value, list):
        return "[" + ", ".join(toml_value(item) for item in value) + "]"
    fail(f"cannot write {value!r} as TOML")


def resolve_dependency(name, local, workspace_deps, tag):
    """One dependency line, with its workspace entry written out as Cargo inherits it."""
    if name not in workspace_deps:
        fail(f"{name} is not in Zed's [workspace.dependencies]")
    inherited = workspace_deps[name]
    spec = {"version": inherited} if isinstance(inherited, str) else dict(inherited)
    if "path" in spec:
        del spec["path"]
        spec = {"git": ZED_URL, "tag": tag, **spec}
    unknown = set(local) - {"workspace", "features", "optional", "default-features"}
    if unknown:
        fail(f"{name}: cannot inherit with {sorted(unknown)}")
    features = list(spec.get("features", []))
    features += [f for f in local.get("features", []) if f not in features]
    if features:
        spec["features"] = features
    if local.get("optional"):
        spec["optional"] = True
    if "default-features" in local:
        spec["default-features"] = local["default-features"]
    if list(spec) == ["version"]:
        return f"{name} = {toml_value(spec['version'])}"
    fields = ", ".join(f"{key} = {toml_value(value)}" for key, value in spec.items())
    return f"{name} = {{ {fields} }}"


def manifest(crate, upstream_text, zed_manifest, tag):
    workspace = tomllib.loads(zed_manifest)["workspace"]
    out = [
        f"# Generated by tools/vendor_zed.py from Zed {tag}'s crates/{crate}/Cargo.toml; do not edit.",
        "# Zed's workspace keys are written out; [lints] and [dev-dependencies] are left out (ADR 0016).",
    ]
    section = None
    lines = iter(upstream_text.splitlines())
    for line in lines:
        header = re.fullmatch(r"\[\[?([^\]]+)\]\]?", line.strip())
        if header:
            section = header.group(1).rsplit(".", 1)[-1]
        if section in DROPPED_SECTIONS:
            continue
        # An inherited key (`edition.workspace = true`, `{ workspace = true }`): not a value that
        # names the workspace crate (`name = "workspace"`), nor a feature list item such as
        # "workspace/test-support" (editor's).
        inherits = re.search(r"\bworkspace\s*=\s*true\b", line)
        if inherits and re.match(r"\s*[A-Za-z0-9_.-]+\s*=", line):
            if line.rstrip().endswith("["):
                for continuation in lines:
                    line += "\n" + continuation
                    if continuation.strip() == "] }":
                        break
            parsed = tomllib.loads(line)
            ((key, local),) = parsed.items()
            if not (isinstance(local, dict) and local.get("workspace") is True):
                fail(f"unexpected workspace line: {line}")
            if section == "package":
                line = f"{key} = {toml_value(workspace['package'][key])}"
            elif section in {"dependencies", "build-dependencies"}:
                line = resolve_dependency(key, local, workspace["dependencies"], tag)
            else:
                fail(f"workspace key in [{section}]: {line}")
        out.append(line)
    out.extend(
        [
            "",
            "[lints.rust]",
            "unexpected_cfgs = { level = \"warn\", check-cfg = ['cfg(rust_analyzer)'] }",
        ]
    )
    text = "\n".join(out) + "\n"
    # A dependency may be named `workspace` (project_panel's); only an inherited key is refused.
    if '"workspace": true' in json.dumps(tomllib.loads(text)):
        fail("the generated Cargo.toml still names the workspace")
    return text


def git_bytes(zed_root, *args):
    result = subprocess.run(["git", "-C", str(zed_root), *args], capture_output=True)
    if result.returncode != 0:
        fail(f"git {' '.join(args)} in {zed_root}: {result.stderr.decode(errors='replace')}")
    return result.stdout


def batch_blobs(zed_root, shas):
    """Read all `shas` from `zed_root` in one `git cat-file --batch` invocation."""
    if not shas:
        return []
    payload = ("\n".join(shas) + "\n").encode("ascii")
    result = subprocess.run(
        ["git", "-C", str(zed_root), "cat-file", "--batch"],
        input=payload,
        capture_output=True,
    )
    if result.returncode != 0:
        fail(f"git cat-file --batch in {zed_root}: {result.stderr.decode(errors='replace')}")
    raw = result.stdout
    pos = 0
    blobs = []
    for expected_sha in shas:
        nl = raw.find(b"\n", pos)
        if nl == -1:
            fail(f"git cat-file --batch truncated at {expected_sha}")
        header = raw[pos:nl].decode("ascii")
        pos = nl + 1
        parts = header.split(" ")
        if len(parts) != 3 or parts[0] != expected_sha or parts[1] != "blob":
            fail(f"git cat-file --batch unexpected header for {expected_sha}: {header}")
        size = int(parts[2])
        blobs.append(raw[pos : pos + size])
        pos += size + 1
    return blobs


def upstream_entries(crate, zed_root, rev):
    """(mode, relative path, bytes) of every entry of the crate committed at `rev`."""
    prefix = f"crates/{crate}/"
    listing = git_bytes(zed_root, "ls-tree", "-r", "-z", "--full-tree", rev, "--", prefix)
    items = []
    for record in listing.split(b"\0"):
        if not record:
            continue
        meta, path = record.decode("utf-8").split("\t", 1)
        mode, kind, sha = meta.split(" ")
        if kind != "blob":
            fail(f"{path} is a {kind}, not a file")
        items.append((mode, path.removeprefix(prefix), sha))
    blobs = batch_blobs(zed_root, [sha for _, _, sha in items])
    return [(mode, rel, blob) for (mode, rel, _), blob in zip(items, blobs)]


def build(crate, into, zed_root, tag, rev):
    """The vendored tree, from the objects committed at `rev`: the checkout's files are never read."""
    # Cargo builds the checkout's working tree, so a local change there is refused, not ignored.
    changed = git_bytes(
        zed_root, "status", "--porcelain", "--untracked-files=all", "--", f"crates/{crate}", "Cargo.toml"
    )
    if changed:
        fail(f"cargo's checkout {zed_root} has local changes:\n{changed.decode(errors='replace')}")
    upstream_manifest = None
    omitted = set()
    for mode, relative, content in upstream_entries(crate, zed_root, rev):
        if crate in APACHE_CRATES and mode == "120000" and relative == "LICENSE-APACHE" and content == b"../../LICENSE-APACHE":
            mode = "100644"
            content = git_bytes(zed_root, "show", f"{rev}:LICENSE-APACHE")
        if mode == "120000":
            if relative not in OMITTED_SYMLINKS:
                fail(f"crates/{crate}/{relative} is a symlink; vendor it or name it in OMITTED_SYMLINKS")
            omitted.add(relative)
            continue
        if mode not in FILE_MODES:
            fail(f"crates/{crate}/{relative} has mode {mode}")
        target = into / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(content)
        target.chmod(FILE_MODES[mode])
        if relative == "Cargo.toml":
            upstream_manifest = content.decode("utf-8")
    expected_omissions = set() if crate in APACHE_CRATES else set(OMITTED_SYMLINKS)
    if omitted != expected_omissions:
        fail(f"crates/{crate} omitted {sorted(omitted)}, expected {sorted(expected_omissions)}")
    if upstream_manifest is None:
        fail(f"crates/{crate}/Cargo.toml is missing at {rev}")
    zed_manifest = git_bytes(zed_root, "show", f"{rev}:Cargo.toml").decode("utf-8")
    (into / "Cargo.toml").write_text(manifest(crate, upstream_manifest, zed_manifest, tag), encoding="utf-8")
    patch = patch_file(crate)
    if not patch.exists():
        return
    # The ceiling keeps git from treating an enclosing repository as the patch's root.
    env = {**os.environ, "GIT_CEILING_DIRECTORIES": str(into.parent)}
    applied = subprocess.run(
        ["git", "apply", "--whitespace=nowarn", str(patch)],
        cwd=into,
        env=env,
        capture_output=True,
        text=True,
    )
    if applied.returncode != 0:
        fail(f"{patch.name} does not apply to Zed {tag}:\n{applied.stderr}")


def entries(tree):
    """Every path under `tree` with its kind: file, executable, symlink or folder."""
    found = {}
    for path in tree.rglob("*"):
        if path.is_symlink():
            kind = "symlink"
        elif path.is_dir():
            kind = "folder"
        else:
            kind = "executable" if os.access(path, os.X_OK) else "file"
        found[path.relative_to(tree).as_posix()] = kind
    return found


def differences(expected, actual):
    if not actual.is_dir():
        return [f"{actual} is missing"]
    want, have = entries(expected), entries(actual)

    def label(name, kinds):
        return f"folder {name}" if kinds[name] == "folder" else name

    found = [f"missing {label(name, want)}" for name in sorted(set(want) - set(have))]
    found += [f"extra {label(name, have)}" for name in sorted(set(have) - set(want))]
    for name in sorted(set(want) & set(have)):
        if want[name] != have[name]:
            found.append(f"{'mode' if have[name] in ('file', 'executable') else 'differs'} {name}")
        elif want[name] != "folder" and not filecmp.cmp(expected / name, actual / name, shallow=False):
            found.append(f"differs {name}")
    return found


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    tag, rev = pinned_zed()
    if args.check:
        check_cargo_toml_tags(ROOT / "Cargo.toml", tag)
        check_portability_ledger(ROOT / "docs/spec/portability-ledger.csv", ROOT / "vendor/zed")
    zed_root = checkout(rev)
    with tempfile.TemporaryDirectory(prefix="vendor-zed-") as scratch:
        built = {}
        workers = min(len(CRATES), max(1, os.cpu_count() or 4))

        def build_crate(crate):
            dest = pathlib.Path(scratch) / crate
            dest.mkdir()
            build(crate, dest, zed_root, tag, rev)
            return dest

        pool = concurrent.futures.ThreadPoolExecutor(max_workers=workers)
        try:
            futures = {crate: pool.submit(build_crate, crate) for crate in CRATES}
            for crate in CRATES:
                built[crate] = futures[crate].result()
            diff_futures = (
                {crate: pool.submit(differences, built[crate], target(crate)) for crate in CRATES}
                if args.check
                else {}
            )
            failed = False
            for crate in CRATES:
                plus = f" plus {patch_file(crate).name}" if patch_file(crate).exists() else ""
                if args.check:
                    found = diff_futures[crate].result()
                    if found:
                        print("\n".join(found), file=sys.stderr)
                        print(f"vendor_zed: vendor/zed/{crate} differs from Zed {tag}{plus}", file=sys.stderr)
                        failed = True
                    else:
                        print(f"vendor/zed/{crate} matches Zed {tag} ({rev[:7]}){plus}")
                    continue
                if target(crate).exists():
                    shutil.rmtree(target(crate))
                shutil.copytree(built[crate], target(crate))
                print(f"wrote vendor/zed/{crate} from Zed {tag} ({rev[:7]}){plus}")
        except BaseException:
            pool.shutdown(wait=True, cancel_futures=True)
            raise
        else:
            pool.shutdown(wait=True)
        if failed:
            fail("rerun tools/vendor_zed.py")


if __name__ == "__main__":
    main()
