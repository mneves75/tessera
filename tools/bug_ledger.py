#!/usr/bin/env python3
"""Build docs/formal/bug-ledger.csv: one row per bug-fix commit in Tessera's history.

Run with `python3 -I tools/bug_ledger.py --history PATH [--out PATH]` from the repository root.

The pre-squash history is a bare repository (read only): `git clone --bare` of the bundle
`tessera-full-history-2026-11-27.bundle` the owner keeps on the external SSD. A commit is a fix when its conventional
type is `fix` or `revert`, or when another non-merge, non-docs subject says it fixes a bug. Each
row gets a disposition:

- property-test: a proptest added under docs/formal's campaign covers it (table PROPERTY below).
- regression-test: the fix commit, or the test-first commit just before it on the same branch,
  added a test whose name still exists on main.
- app-only: product code only in crates/tessera, vendor/zed, Sources/Tessera, Sources/EditorKit
  or apple/ (GPUI/AppKit), with no pure seam.
- rule-excluded: pure-crate code whose changed functions all measure cognitive complexity <= 5
  with `cccc --no-cache --min 0` and contain no regular expression.
- docs/build: no product code changed (docs, build scripts, tooling, tests only).

Hand-checked overrides live in OVERRIDES; they win over the automatic classification.
"""

from __future__ import annotations

import argparse
import csv
import hashlib
import json
import re
import subprocess
import tempfile
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

PURE_CRATES = {
    "npp_core",
    "safe_save",
    "npp_regex",
    "pi_rpc",
    "plugin_rpc",
    "tessera_cli",
    "shortcuts_text",
    "uchardet",
    "lexilla",
}
FIX_TYPE = re.compile(r"^(fix|revert)\b", re.I)
FIX_WORDS = re.compile(r"\b(fix(es|ed)?|bug|regression|crash(es)?|leak)\b", re.I)
NOT_FIX_WORDS = re.compile(r"fixture", re.I)
TEST_ATTR = re.compile(r"^\+\s*#\[(?:[\w:]+::)?test\b|^\+\s*#\[test_case|^\+\s*proptest!")
FN_DEF = re.compile(r"^\+\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(\w+)")
SWIFT_TEST = re.compile(r"^\+\s*(?:@MainActor\s+)?func\s+(test\w+)\s*\(")
SWIFT_TESTING = re.compile(r"^\+\s*@Test\b")
SWIFT_FUNC = re.compile(r"^\+\s*(?:@MainActor\s+)?func\s+(\w+)\s*\(")
HUNK = re.compile(r"^@@ [^@]* @@\s*(.*)$")
CTX_FN = re.compile(r"\bfn\s+(\w+)")
REGEX_USE = re.compile(r"\bRegex(Builder)?::new\b|\bRegex\b|regex::|LazyLock<Regex|fancy_regex")

_NPP = "crates/npp_core/tests/properties.rs::"
_ROUND_TRIP = _NPP + "decode_then_encode_gives_the_bytes_back"
_SORT = _NPP + "every_sort_is_a_stable_ordering_by_its_key"
_TAGS = _NPP + "only_rgi_flag_sequences_hide_their_tags"
_MASKS = _NPP + "filter_masks_match_as_wine_does"
_GLOB = _NPP + "editorconfig_sections_match_by_character"
_CARET = _NPP + "dash_p_lands_on_the_next_caret_stop"
_HEX = (
    "crates/npp_regex/tests/properties.rs::"
    "wide_hex_escapes_are_refused_and_the_rest_formats_as_boost_does"
)
_SAVE = (
    "crates/safe_save/src/properties.rs::"
    "a_failed_save_leaves_the_old_bytes_or_the_new_ones_and_no_staging"
)
_DRAIN = "crates/pi_rpc/src/properties.rs::each_stderr_line_is_logged_once_and_cut_at_the_cap"
_CLI = "crates/tessera_cli/tests/properties.rs::"
_RUN = "crates/run_workspace/tests/properties.rs::"
_CONTEXT = _RUN + "markdown_context_spans_the_whole_note_however_far_apart"
_TRASH = _RUN + "a_trashed_note_keeps_its_origin_only_through_its_own_inode"
_ANCESTORS = _RUN + "ancestor_checks_climb_search_only_folders_and_refuse_shared_ones"

# commit (short, 8) -> (property test path::name, note). The note keeps the fix's own regression
# test, when it has one, after the property that generalizes it.
PROPERTY: dict[str, tuple[str, str]] = {
    "79206c00": (_ROUND_TRIP, "generalizes tests/doc.rs::cr_lf_split_by_the_block_boundary_is_mac"),
    "fd7758ff": (_ROUND_TRIP, "generalizes tests/formats.rs::line_ends_and_bom_round_trip"),
    "2a3ded9e": (_SORT, "generalizes sort.rs::numeric_sorts_never_panic_on_any_lines"),
    "48d1d627": (_SORT, "generalizes sort.rs::numeric_sorts_never_panic_on_any_lines"),
    "5f24f2dc": (_SORT, "generalizes sort.rs::decimal_sorts"),
    "2350d808": (_SORT, "generalizes sort.rs::lexicographic_length_and_reverse"),
    "45b9154d": (_TAGS, "generalizes symbols.rs::bidi_controls_and_tags_are_always_shown"),
    "6b762bb1": (_TAGS, "generalizes symbols.rs::only_a_valid_emoji_tag_sequence_hides_its_tags"),
    "2c7d9cbc": (_TAGS, "generalizes symbols.rs::bidi_controls_and_tags_are_always_shown"),
    "4f8fdce7": (_MASKS, "generalizes tests/filters.rs::a_supplementary_character_takes_two_question_marks"),
    "52fab01c": (_GLOB, "generalizes inspect.rs::parse_and_walk_editorconfig_respects_root_and_ignores_eol; "
                 "found `?` matched one byte, fixed in glob_match_slice"),
    "fee2fcbf": (_GLOB, "editorconfig glob part (cccc 8, 59); the ACL/settings part: safe_save settings tests"),
    "9e629074": (_CARET, "generalizes command_line.rs::position_counts_the_code_page_bytes"),
    "19781a99": (_HEX, "generalizes npp_regex tests/search.rs::pathological_pattern_returns"),
    "c47161a8": (_HEX, "generalizes npp_regex tests/search.rs::replacement"),
    "5c59f3b5": (_HEX, "generalizes npp_regex tests/search.rs::random_patterns_and_inputs_never_panic"),
    "e9df7a89": (_SAVE, "generalizes settings_checker.rs::private_folders_and_files_drop_inherited_acls"),
    "33c3a1ca": (_SAVE, "generalizes tests.rs::enc_save_1_6_fails_when_the_folder_refuses_a_temporary_file"),
    "bce967ad": (_DRAIN, "generalizes lib.rs::a_stderr_line_with_no_end_is_cut_and_the_drain_goes_on"),
    "a5488103": (_CLI + "any_arguments_parse_without_panicking",
                 "generalizes lib.rs::a_multibyte_flag_is_unknown_and_ignored"),
    "2caead76": (_CLI + "printed_names_and_text_carry_no_terminal_controls",
                 "generalizes terminal_output.rs::command_errors_escape_terminal_controls"),
    "85facc9b": (_CONTEXT, "whole-document excluded notes; the Linux O_PATH part: "
                 + _ANCESTORS + " (macOS runs O_SEARCH)"),
    "87cb9a2f": (_CONTEXT, "whole-document included notes; also " + _TRASH + " (symmetric folding, root "
                 "union) and " + _ANCESTORS + " (O_SEARCH)"),
    "a5052380": (_TRASH, "N02 inode binding; the windowed scan it added is refuted by " + _CONTEXT),
    "f7b3058b": (_ANCESTORS, "descriptor walk of the ancestor chain; generalizes "
                 "dir.rs and safe_save ancestor tests"),
    "21990872": (_ANCESTORS, "verify_unshared_parent introduced here; other parts keep their unit tests"),
}

_GONE = "the changed code is no longer on main"
_BACKUP = "crates/safe_save/src/lib.rs::write_atomically_with_backup_restores_previous_backup_without_rename_swap"
# commit (short, 8) -> (disposition, test, note). Hand-checked rows.
OVERRIDES: dict[str, tuple[str, str, str]] = {
    "ac9e3bec": ("rule-excluded", "", f"Linux-only sys layer; {_GONE}"),
    "f4b904a8": ("rule-excluded", "", f"Linux-only sys layer; {_GONE}"),
    "3af8008e": ("docs/build", "", "Linux compile/lint fix (a no-op cast); the build is the check"),
    "f4712589": ("docs/build", "", "Linux compile fix (struct built field by field); the build is the check"),
    "42e613e8": ("docs/build", "", "compile/lint fix (no unit-struct default); the build is the check"),
    "9234243e": ("rule-excluded", "", "agentnotes crate exists only on feat/agentnotes, not on main"),
    "8854f9fe": ("rule-excluded", "", "agentnotes crate exists only on feat/agentnotes, not on main"),
    "9e289fa3": ("rule-excluded", "", "vendored C++ lexer, outside cccc's Rust measure; "
                 "covered by: crates/lexilla/tests/fuzz.rs randomized lexing (path not verified)"),
    "b307a1ad": ("rule-excluded", "", "vendored C++ lexers; only build.rs (cccc 1) is Rust; "
                 "covered by: crates/lexilla/tests/fuzz.rs randomized lexing (path not verified)"),
    "f97f6661": ("rule-excluded", "", "vendored C++ detector type width, outside cccc's Rust measure; "
                 "covered by: crates/npp_core/tests/fuzz_loader.rs (detection on random bytes)"),
    "f2a808bd": ("rule-excluded", "", "allocation-failure abort; cannot be induced in-process"),
    "d4dd59a5": ("rule-excluded", "", "cccc max 3: lib.rs:replace=3; allocation-failure abort"),
    "c3ad6f53": ("rule-excluded", "", "archived Swift 0.2.x build; owned by archive/swift tests"),
    "e3e5e0a5": ("rule-excluded", "", "archived Swift 0.2.x build; owned by archive/swift tests"),
    "8c44af37": ("regression-test", _BACKUP, "hand-checked: backup restore path test on main"),
    "4c71a20f": ("regression-test", _BACKUP, "hand-checked: backup rollback path test on main"),
    "f2100e79": ("regression-test", _BACKUP, "hand-checked: safe_save part; tessera/quicklook parts app-only"),
    "ff42d624": ("regression-test",
                 "crates/safe_save/src/tests.rs::k9_g1_a_kept_deletion_whose_acl_denied_a_reader_comes_back_owner_only",
                 "hand-checked: deny-only ACL path (has_allow_acl cog 9); a noowners mount cannot be made in a test"),
    "238db93d": ("regression-test", "crates/plugin_rpc/src/folder.rs::enabling_clears_inherited_acls",
                 "hand-checked: inherited store ACLs; the Seatbelt allowlist is profile text (cccc 0)"),
    "1fee6adc": ("regression-test", "crates/plugin_rpc/src/client/tests.rs::no_group_kill_follows_the_reap",
                 "hand-checked: nearest group-kill test on main; kill cog 9"),
    "7b91c655": ("regression-test",
                 "crates/plugin_rpc/src/client/tests.rs::plugin_bytes_reach_the_log_only_as_counts",
                 "hand-checked: stderr, a record that is not JSON and a rejected shortcut key; handle cog 8"),
}


CODE_EXT = (".rs", ".c", ".cc", ".cpp", ".cxx", ".h", ".hpp", ".hxx")
CACHE: Path | None = None
# Git's built-in Rust and C++ function-name drivers, so hunk headers name the enclosing fn. The
# file lives in this run's private temporary folder (set by main).
ATTRS: Path | None = None
ATTRS_TEXT = "*.rs diff=rust\n*.cpp diff=cpp\n*.cxx diff=cpp\n*.h diff=cpp\n*.hpp diff=cpp\n"
FULL_SHA = re.compile(r"^[0-9a-f]{40}$")


def show_diff(history: Path, sha: str) -> str:
    assert ATTRS is not None, "main sets the attributes file"
    return git(history, "-c", f"core.attributesFile={ATTRS}", "show", "--format=", "-U0", "--no-color", sha)


def git(history: Path, *args: str) -> str:
    # Only output addressed by a full commit hash is cached: a commit's content is fixed by its
    # hash, so the entry holds for any history and any refs. Everything else (the log over every
    # ref) is read fresh. The attributes path changes per run; its content (ATTRS_TEXT) does not.
    key = None
    if CACHE is not None and any(FULL_SHA.match(a) for a in args):
        parts = [ATTRS_TEXT if a.startswith("core.attributesFile=") else a for a in args]
        key = CACHE / (hashlib.sha256("\0".join(parts).encode()).hexdigest() + ".txt")
        if key.exists():
            return key.read_text()
    out = subprocess.run(
        ["git", "-C", str(history), *args],
        check=True,
        capture_output=True,
        text=True,
        errors="replace",
    ).stdout
    if key is not None:
        key.write_text(out)
    return out


def is_fix(kind: str, subject: str) -> bool:
    if FIX_TYPE.match(subject):
        return True
    if kind in {"merge", "docs", "test", "style"} or subject.lower().startswith("merge"):
        return False
    words = FIX_WORDS.findall(subject)
    return bool(words) and not NOT_FIX_WORDS.search(subject.replace("fixtures", "fixture"))


def crate_of(path: str) -> str:
    parts = path.split("/")
    if parts[0] == "crates" and len(parts) > 1:
        return parts[1]
    if parts[0] == "vendor" and len(parts) > 2:
        return f"vendor/zed/{parts[2]}"
    if parts[0] in {"Sources", "Tests"} and len(parts) > 1:
        return f"swift/{parts[1]}"
    if parts[0] == "archive":
        return "archive"
    return parts[0]


def is_test_path(path: str) -> bool:
    return (
        "/tests/" in path
        or path.startswith("Tests/")
        or path.endswith("_test.py")
        or path.endswith("_tests.rs")
        or "/fixtures/" in path
        or "/testdata/" in path
    )


def is_product_path(path: str) -> bool:
    if is_test_path(path):
        return False
    if path.startswith("crates/") and path.endswith(CODE_EXT):
        return True
    if path.startswith(("Sources/", "apple/", "vendor/zed/")) and not path.endswith(".md"):
        return True
    return False


def app_path(path: str) -> bool:
    return path.startswith(
        ("crates/tessera/", "vendor/zed/", "Sources/Tessera", "Sources/EditorKit", "apple/")
    )


def main_test_index() -> dict[str, list[str]]:
    """Map every test function on main (Rust `#[test]`-style or Swift test) to its files."""
    index: dict[str, list[str]] = defaultdict(list)
    attr = re.compile(r"^\s*#\[(?:[\w:]+::)?test\b|^\s*@Test\b")
    rust_fn = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(\w+)")
    swift_fn = re.compile(r"^\s*(?:@MainActor\s+)?(?:override\s+)?func\s+(\w+)\s*\(")
    for root in (ROOT / "crates", ROOT / "archive/swift", ROOT / "apple"):
        for path in [*root.rglob("*.rs"), *root.rglob("*.swift")]:
            rel = str(path.relative_to(ROOT))
            pending = 0
            for line in path.read_text(errors="replace").splitlines():
                if attr.match(line):
                    pending = 4
                    continue
                m = rust_fn.match(line) or swift_fn.match(line)
                if m and (pending or (rel.endswith(".swift") and m.group(1).startswith("test"))):
                    index[m.group(1)].append(rel)
                    pending = 0
                elif pending:
                    pending -= 1
    return index


def parse_diff(diff: str) -> tuple[list[str], dict[str, set[str]]]:
    """Return (added test names, changed function contexts per file)."""
    tests: list[str] = []
    contexts: dict[str, set[str]] = defaultdict(set)
    current = ""
    pending_test = False
    for line in diff.splitlines():
        if line.startswith("+++ "):
            current = line[6:] if line.startswith("+++ b/") else ""
            pending_test = False
            continue
        m = HUNK.match(line)
        if m:
            fm = CTX_FN.search(m.group(1))
            if fm and current:
                contexts[current].add(fm.group(1))
            continue
        if line.startswith("-") and not line.startswith("---"):
            fm = FN_DEF.match("+" + line[1:])
            if fm and current:
                contexts[current].add(fm.group(1))
            continue
        if not line.startswith("+") or line.startswith("+++"):
            continue
        fm = FN_DEF.match(line)
        if fm and current:
            contexts[current].add(fm.group(1))
        if TEST_ATTR.match(line) or SWIFT_TESTING.match(line):
            pending_test = True
            continue
        if pending_test and (fm or SWIFT_FUNC.match(line)):
            tests.append((fm or SWIFT_FUNC.match(line)).group(1))
            pending_test = False
            continue
        sm = SWIFT_TEST.match(line)
        if sm:
            tests.append(sm.group(1))
    return tests, contexts


def test_home(crate: str) -> str:
    """Where a touched crate's tests live on main (the Swift build moved under archive/swift)."""
    if crate.startswith("swift/"):
        return "archive/swift/"
    if crate.startswith("vendor/zed/"):
        return crate + "/"
    return f"crates/{crate}/"


def surviving(tests: list[str], index: dict[str, list[str]], crates: list[str]) -> str:
    """First added test still on main in a crate the commit touched, as path::name."""
    homes = {test_home(c) for c in crates}
    for name in tests:
        for path in index.get(name, []):
            if any(path.startswith(h) for h in homes):
                return f"{path}::{name}"
    return ""


_CCCC: dict[str, list[dict]] = {}


def cccc_functions(path: str) -> list[dict]:
    if path not in _CCCC:
        full = ROOT / path
        if not full.exists():
            _CCCC[path] = []
        else:
            out = subprocess.run(
                ["cccc", "--no-cache", "--min", "0", path],
                cwd=ROOT,
                capture_output=True,
                text=True,
            ).stdout
            try:
                files = json.loads(out)["files"]
                _CCCC[path] = files[0]["functions"] if files else []
            except (json.JSONDecodeError, KeyError, IndexError):
                _CCCC[path] = []
    return _CCCC[path]


def nearest_tests(product: list[str], index: dict[str, list[str]]) -> str:
    """Test files on main next to the touched app files, with their test counts."""
    counts: dict[str, int] = defaultdict(int)
    stems = {Path(p).with_suffix("").as_posix() for p in product}
    for paths in index.values():
        for path in paths:
            base = Path(path).with_suffix("").as_posix()
            if base in stems or base.removesuffix("_tests") in stems:
                counts[path] += 1
    return ", ".join(f"{p} ({n})" for p, n in sorted(counts.items()))


def measure(contexts: dict[str, set[str]], index: dict[str, list[str]]) -> tuple[int, bool, list[str]]:
    """Max cognitive score and regex use over changed pure-crate functions still on main."""
    best, regex, found = -1, False, []
    tests = set(index)
    for path, names in contexts.items():
        if crate_of(path) not in PURE_CRATES or not path.endswith(CODE_EXT) or is_test_path(path):
            continue
        names = names - tests
        funcs = cccc_functions(path)
        if not funcs:
            continue
        lines = (ROOT / path).read_text(errors="replace").splitlines()
        starts = sorted(f["line"] for f in funcs)
        for f in funcs:
            if f["name"] not in names:
                continue
            nxt = next((s for s in starts if s > f["line"]), len(lines) + 1)
            body = "\n".join(lines[f["line"] - 1 : nxt - 1])
            uses = bool(REGEX_USE.search(body))
            regex |= uses
            best = max(best, f["cognitive"])
            found.append(f"{path.split('/')[-1]}:{f['name']}={f['cognitive']}{'+re' if uses else ''}")
    return best, regex, found


def classify(history: Path) -> list[dict]:
    log = git(history, "log", "--all", "--topo-order", "--format=%H%x09%P%x09%s")
    commits = [line.split("\t", 2) for line in log.splitlines()]
    by_sha = {c[0]: c for c in commits}
    index = main_test_index()
    rows = []
    for sha, parents, subject in commits:
        kind = re.split(r"[(:!\s]", subject, maxsplit=1)[0].lower()
        if len(parents.split()) > 1 or not is_fix(kind, subject):
            continue
        short = sha[:8]
        files = [f for f in git(history, "show", "--format=", "--name-only", sha).splitlines() if f]
        crates = sorted({crate_of(f) for f in files})
        product = [f for f in files if is_product_path(f)]
        tests, contexts = parse_diff(show_diff(history, sha))
        test = surviving(tests, index, crates)
        note = ""
        if not test:
            # A test the fix extended: a changed function that is a test on main.
            extended = [n for names in contexts.values() for n in sorted(names)]
            test = surviving(extended, index, crates)
            note = "existing test extended by the fix commit" if test else ""
        if not test:
            # Test-first: the commit(s) just before on the first-parent chain.
            parent = parents.split()[0] if parents else ""
            for _ in range(3):
                prev = by_sha.get(parent)
                if not prev:
                    break
                if prev[2].lower().startswith("test"):
                    ptests, _ = parse_diff(show_diff(history, prev[0]))
                    test = surviving(ptests, index, crates)
                    if test:
                        note = f"test-first commit {prev[0][:8]}"
                        break
                parent = prev[1].split()[0] if prev[1] else ""
        if short in PROPERTY:
            disposition, (test, note) = "property-test", PROPERTY[short]
        elif test:
            disposition = "regression-test"
            note = note or "test added by the fix commit"
        elif not product:
            disposition = "docs/build"
            touched_tests = any(is_test_path(f) or f.endswith(".rs") for f in files)
            note = "test or tooling only" if touched_tests else "docs, build or tooling only"
        elif all(app_path(f) for f in product):
            disposition = "app-only"
            near = nearest_tests(product, index)
            note = "GPUI/AppKit path, no pure seam; " + (
                f"nearest tests on main: {near}" if near else "covered by: none"
            )
        else:
            score, regex, found = measure(contexts, index)
            if score < 0:
                disposition = "unmeasured"
                note = "changed pure functions no longer on main; " + ",".join(
                    sorted({crate_of(f) for f in product})
                )
            elif score <= 5 and not regex:
                disposition = "rule-excluded"
                note = "cccc max " + str(score) + ": " + "; ".join(found)
            else:
                disposition = "candidate"
                note = "cccc max " + str(score) + (" regex" if regex else "") + ": " + "; ".join(found)
        if short in OVERRIDES:
            disposition, test, note = OVERRIDES[short]
        rows.append(
            {
                "commit": short,
                "subject": subject,
                "files_crates": ";".join(crates),
                "disposition": disposition,
                "test": test,
                "note": note,
            }
        )
    return rows


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--history", type=Path, required=True)
    ap.add_argument("--out", type=Path, default=ROOT / "docs/formal/bug-ledger.csv")
    ap.add_argument("--cache", type=Path, help="folder caching git output between runs over one history (a cache "
                    "made with other git settings or a deeper clone gives stale hunks)")
    args = ap.parse_args()
    global ATTRS, CACHE
    if args.cache:
        args.cache.mkdir(parents=True, exist_ok=True)
        CACHE = args.cache
    with tempfile.TemporaryDirectory(prefix="bug_ledger-") as private:
        ATTRS = Path(private) / "gitattributes"
        ATTRS.write_text(ATTRS_TEXT)
        rows = classify(args.history)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    with args.out.open("w", newline="") as fh:
        writer = csv.DictWriter(
            fh,
            fieldnames=["commit", "subject", "files_crates", "disposition", "test", "note"],
            lineterminator="\n",
        )
        writer.writeheader()
        writer.writerows(rows)
    counts: dict[str, int] = defaultdict(int)
    for row in rows:
        counts[row["disposition"]] += 1
    print(f"{len(rows)} rows -> {args.out.relative_to(ROOT) if args.out.is_relative_to(ROOT) else args.out}")
    for key in sorted(counts):
        print(f"  {key}: {counts[key]}")


if __name__ == "__main__":
    main()
