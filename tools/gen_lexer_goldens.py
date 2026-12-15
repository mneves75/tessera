#!/usr/bin/env python3
"""Records the lexer-setup goldens from the archived extract (ADR 0017, "The lexer-setup recorder").

    python3 -I tools/gen_lexer_goldens.py [--check] [--only NAME...]

Builds tools/gen_lexer_goldens/recorder.cpp with the system clang++ against the archived extract
(tools/gen_lexer_goldens/oracle: the editview, compat and pugixml files of the Swift build's
Sources/NppCore at tag v0.5.0, nothing else) and crates/lexilla's Lexilla and bridge.
Objects go to $CARGO_TARGET_DIR/gen_lexer_goldens (default
~/Library/Developer/Tessera/cargo-target/gen_lexer_goldens), outside the repository. Then, for every
<Language> of crates/npp_core/tests/fixtures/npp/langs.model.xml, it records what
ScintillaEditView::defineDocType sends with three styles files:

  light  stylers.model.xml
  dark   themes/DarkModeDefault.xml
  own    stylers.model.xml with own keywords on every style that names a keywordClass
         (own_keywords below; the Rust test makes the same bytes)

and writes crates/npp_core/tests/fixtures/lexer_goldens/<name>.txt and its SHA256SUMS. --check
regenerates in memory and fails if a file or SHA256SUMS differs. Never run by the app or by cargo.
"""

import concurrent.futures
import hashlib
import os
import re
import subprocess
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CORE = ROOT / "tools/gen_lexer_goldens/oracle"
LEXILLA = ROOT / "crates/lexilla"
FIXTURES = ROOT / "crates/npp_core/tests/fixtures/npp"
GOLDENS = ROOT / "crates/npp_core/tests/fixtures/lexer_goldens"
RECORDER = ROOT / "tools/gen_lexer_goldens/recorder.cpp"

COMMON = ["-std=c++20", "-O1", "-DNDEBUG", "-w"]
LEXILLA_FLAGS = COMMON + [
    "-I", str(LEXILLA / "upstream/scintilla/include"),
    "-I", str(LEXILLA / "upstream/lexilla/include"),
    "-I", str(LEXILLA / "upstream/lexilla/lexlib"),
    "-I", str(LEXILLA / "compat"),
]
# The archived NppCore target's settings (Package.swift:109-134 at tag v0.5.0), with Scintilla's
# and Lexilla's headers from crates/lexilla (byte-identical, crates/lexilla/SHA256SUMS).
EXTRACT_FLAGS = COMMON + [
    "-I", str(CORE / "upstream"),
    "-I", str(CORE / "upstream/MISC/Common"),
    "-I", str(CORE / "upstream/pugixml"),
    "-I", str(CORE / "compat"),
    "-I", str(CORE / "editview"),
    "-I", str(LEXILLA / "upstream/scintilla/include"),
    "-I", str(LEXILLA / "upstream/lexilla/include"),
    "-D_stricmp=strcasecmp",
    "-D_wcsicmp=wcscasecmp",
]

OWN_TAG = re.compile(rb"<WordsStyle\b[^>]*>")


def own_keywords(styles: bytes) -> bytes:
    """Gives every <WordsStyle> that has a keywordClass attribute and no text the keywords
    `own_<n>`, n counting such styles from 0 in file order. Self-closing and empty elements only:
    a style that ships keywords (html's USER ATTRIBUTES1) keeps them."""
    out = bytearray()
    at = 0
    n = 0
    for match in OWN_TAG.finditer(styles):
        tag = match.group(0)
        out += styles[at:match.start()]
        at = match.end()
        if b' keywordClass="' not in tag:
            out += tag
            continue
        word = b"own_%d" % n
        if tag.endswith(b"/>"):
            out += tag[:-2].rstrip() + b">" + word + b"</WordsStyle>"
            n += 1
        elif styles.startswith(b"</WordsStyle>", at):
            out += tag + word
            n += 1
        else:
            out += tag
    out += styles[at:]
    return bytes(out)


def target_dir() -> Path:
    base = os.environ.get("CARGO_TARGET_DIR") or str(
        Path.home() / "Library/Developer/Tessera/cargo-target")
    return Path(base) / "gen_lexer_goldens"


def compile_all(build: Path) -> Path:
    units = []
    for sub in ("lexlib", "lexers"):
        for src in sorted((LEXILLA / "upstream/lexilla" / sub).glob("*.cxx")):
            units.append((src, LEXILLA_FLAGS))
    for src in ("src/document.cxx", "src/bridge.cxx"):
        # As crates/lexilla/build.rs: the mirror uses Scintilla's SplitVector and Partitioning.
        units.append((LEXILLA / src, LEXILLA_FLAGS + [
            "-I", str(LEXILLA / "upstream/scintilla/src"), "-I", str(LEXILLA / "src")]))
    for src in sorted((CORE / "editview").glob("*.cpp")):
        units.append((src, EXTRACT_FLAGS))
    units.append((CORE / "upstream/pugixml/pugixml.cpp", EXTRACT_FLAGS))
    for src in ("compat/Common.cpp", "compat/Win32CodePages.cpp", "compat/codepages/CodePageTables.cpp"):
        units.append((CORE / src, EXTRACT_FLAGS))
    units.append((RECORDER, EXTRACT_FLAGS))

    jobs = []
    objects = []
    for src, flags in units:
        rel = src.relative_to(ROOT)
        obj = build / (str(rel).replace("/", "__") + ".o")
        objects.append(obj)
        jobs.append((src, flags, obj))

    jobs.sort(key=lambda item: item[0].stat().st_size, reverse=True)

    def compile_one(job):
        src, flags, obj = job
        # Always rebuilt: an object kept by its source's date would miss a header.
        proc = subprocess.run(["clang++", *flags, "-c", str(src), "-o", str(obj)])
        if proc.returncode != 0:
            sys.exit("gen_lexer_goldens: a compile failed")

    workers = max(1, os.cpu_count() or 4)
    with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
        list(pool.map(compile_one, jobs))
    exe = build / "recorder"
    if subprocess.run(["clang++", *map(str, objects), "-o", str(exe)]).returncode != 0:
        sys.exit("gen_lexer_goldens: the link failed")
    return exe


STYLE_SETTERS = {
    b"STYLESETFORE": b"fore", b"STYLESETBACK": b"back", b"STYLESETFONT": b"font",
    b"STYLESETBOLD": b"bold", b"STYLESETITALIC": b"italic", b"STYLESETUNDERLINE": b"underline",
    b"STYLESETSIZE": b"size",
}


def unescape(text: bytes) -> bytes:
    """The recorder's escapes (recorder.cpp, escaped) undone."""
    out = bytearray()
    i = 0
    while i < len(text):
        if text[i:i + 1] == b"\\":
            out += {b"\\": b"\\", b"t": b"\t", b"r": b"\r", b"n": b"\n"}[text[i + 1:i + 2]]
            i += 2
        else:
            out += text[i:i + 1]
            i += 1
    return bytes(out)


def digest(text: bytes) -> bytes:
    text = unescape(text)
    return b"%d %s" % (len(text), hashlib.sha256(text).hexdigest()[:16].encode())


def compact(lines):
    """The golden form of the recorder's lines (lexer_setup tests apply the same rules):
    a run of style setters on one style is one `STYLE <id>` line with `name=value` items in
    message order, colours as six hex digits of the COLORREF; keyword and identifier text is
    its byte length and the first 16 hex digits of its SHA-256."""
    out = []
    style = None
    for line in lines:
        head, _, rest = line.partition(b" ")
        if head in STYLE_SETTERS:
            ident, _, value = rest.replace(b"\t", b" ", 1).partition(b" ")
            if head in (b"STYLESETFORE", b"STYLESETBACK"):
                value = b"%06X" % (int(value) & 0xFFFFFF)
            item = STYLE_SETTERS[head] + b"=" + value
            if style == ident:
                out[-1] += b"\t" + item
            else:
                out.append(b"STYLE " + ident + b"\t" + item)
                style = ident
            continue
        style = None
        if head in (b"SETKEYWORDS", b"SETIDENTIFIERS"):
            ident, _, text = rest.partition(b"\t")
            out.append(head + b" " + ident + b" " + (b"null" if text == b"<null>" else digest(text)))
        else:
            out.append(line)
    return out


def record(exe: Path, styles: Path, names) -> dict:
    run = subprocess.run([str(exe), str(FIXTURES / "langs.model.xml"), str(styles)],
                         input="".join(n + "\n" for n in names).encode(),
                         capture_output=True, check=False)
    if run.returncode != 0:
        sys.exit("gen_lexer_goldens: recorder failed: " + run.stderr.decode(errors="replace"))
    out = {}
    current = None
    for line in run.stdout.split(b"\n")[:-1]:
        if line.startswith(b"== "):
            current = line[3:].split(b" ")[0].decode()
            out[current] = [line]
        else:
            out[current].append(line)
    return out


def main():
    args = sys.argv[1:]
    check = "--check" in args
    only = args[args.index("--only") + 1:] if "--only" in args else None
    langs = (FIXTURES / "langs.model.xml").read_bytes()
    names = [e.get("name") for e in ET.fromstring(langs).iter("Language")]
    if only:
        names = [n for n in names if n in only]
    build = target_dir()
    build.mkdir(parents=True, exist_ok=True)
    exe = compile_all(build)
    own = build / "stylers.own.xml"
    own.write_bytes(own_keywords((FIXTURES / "stylers.model.xml").read_bytes()))
    style_files = {
        "light": FIXTURES / "stylers.model.xml",
        "dark": FIXTURES / "themes/DarkModeDefault.xml",
        "own": own,
    }
    with concurrent.futures.ThreadPoolExecutor(max_workers=3) as pool:
        futures = {key: pool.submit(record, exe, path, names) for key, path in style_files.items()}
        sections = {key: futures[key].result() for key in style_files}
    files = {}
    for name in names:
        text = bytearray(b"# tools/gen_lexer_goldens.py from the archived extract; do not edit\n")
        for section, recorded in sections.items():
            text += b"[" + section.encode() + b"]\n"
            text += b"\n".join(compact(recorded[name])) + b"\n"
        files[name + ".txt"] = bytes(text)
    sums = "".join(f"{hashlib.sha256(b).hexdigest()}  {n}\n" for n, b in sorted(files.items()))
    if only:
        for n, b in files.items():
            sys.stdout.buffer.write(b)
        return
    if check:
        bad = [n for n, b in files.items() if not (GOLDENS / n).exists() or (GOLDENS / n).read_bytes() != b]
        extra = sorted(p.name for p in GOLDENS.glob("*.txt") if p.name not in files)
        if (GOLDENS / "SHA256SUMS").read_text() != sums:
            bad.append("SHA256SUMS")
        if bad or extra:
            sys.exit(f"gen_lexer_goldens: out of date: {bad + extra}")
        print(f"lexer goldens match the extract ({len(files)} languages)")
        return
    GOLDENS.mkdir(exist_ok=True)
    for stale in GOLDENS.glob("*.txt"):
        if stale.name not in files:
            stale.unlink()
    for n, b in files.items():
        (GOLDENS / n).write_bytes(b)
    (GOLDENS / "SHA256SUMS").write_text(sums)
    print(f"wrote {len(files)} goldens to {GOLDENS.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
