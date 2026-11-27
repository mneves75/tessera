#!/usr/bin/env python3
"""Generate crates/npp_core/src/codepage/tables.bin, Notepad++'s 46 code pages (ENC-CP-1).

A port of archive/swift/tools/gen-codepages.swift, reading the same pinned sources in place
(archive/swift/tools/codepages/sources) and checking every SHA-256 that
archive/swift/tools/codepages/SOURCES.md records before anything is parsed: a mismatch stops the
run, because the tables are evidence, not editable data.

Input formats (see WindowsBestFit/readme.txt):
- Microsoft WindowsBestFit/bestfit<cp>.txt: CODEPAGE, CPINFO, MBTABLE, DBCSRANGE + DBCSTABLE per
  lead byte, WCTABLE, ENDCODEPAGE. Read as bytes (latin-1); everything after ';' is ignored.
- unicode.org "Format A": `0xXX<tab>0xUUUU<tab>#name`; `#UNDEFINED` or a missing record is an
  unassigned byte. The byte -> unit table's inverse is the unit -> byte table (lowest byte wins).
- 51949 is 949 restricted to single bytes 00-7F and lead/trail A1-FE; 10007 maps 00-1F and 7F to
  themselves (the Apple file starts at 0x20 and stops at 0x7E).

Output, all little endian:
  "NPCP", u16 version (1), u16 page count, then per page (ascending code page)
  u32 code page, u8 flags (1 = double byte), u8 default byte, u16 default unit, u32 offset;
  at each offset: 32-byte assigned-byte bitset, 256 x u16 byte -> unit, 32-byte lead-byte bitset,
  256 x u16 trail -> unit per lead byte in ascending order (0 = unassigned), u32 count and
  count x (u16 unit, u16 value) ascending by unit, value = lead << 8 | trail or a single byte.

usage: tools/gen_codepages.py [--check]
  --check  exit 1 when the checked-in table differs from what would be generated.
"""
import argparse
import hashlib
import pathlib
import re
import struct
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
PINNED = ROOT / "archive/swift/tools/codepages"
SOURCES = PINNED / "sources"
OUTPUT = ROOT / "crates/npp_core/src/codepage/tables.bin"
VERSION = 1


def fail(message):
    print(f"gen_codepages: {message}", file=sys.stderr)
    sys.exit(1)


def pinned_hashes():
    hashes = {}
    for line in (PINNED / "SOURCES.md").read_text(encoding="utf-8").splitlines():
        cells = [cell.strip() for cell in line.split("|")]
        path = next((c[1:-1] for c in cells if len(c) > 2 and c[0] == c[-1] == "`" and "/" in c), None)
        digest = next((c.strip("`").lower() for c in cells if re.fullmatch(r"`?[0-9a-fA-F]{64}`?", c)), None)
        if path and digest:
            hashes[path] = digest
    if not hashes:
        fail("SOURCES.md lists no files")
    return hashes


def verify_sources():
    for path, expected in sorted(pinned_hashes().items()):
        source = SOURCES / path
        if not source.is_file():
            fail(f"missing source {path}")
        actual = hashlib.sha256(source.read_bytes()).hexdigest()
        if actual != expected:
            fail(f"hash mismatch for {path}: SOURCES.md says {expected}, file is {actual}")


class CodePage:
    def __init__(self, number, dbcs, mb_default, wc_default, mb, pairs, wc, leads):
        self.number = number
        self.dbcs = dbcs
        self.mb_default = mb_default
        self.wc_default = wc_default
        self.mb = mb  # 256 entries, None = unassigned
        self.pairs = pairs  # {lead << 8 | trail: unit}
        self.wc = wc  # [(unit, value)] ascending by unit
        self.leads = leads  # sorted lead bytes, from DBCSRANGE


def inverse_wc(mb, pairs):
    """Unit -> bytes as the inverse of the byte tables; the lowest byte sequence wins."""
    by_unit = {}
    for byte, unit in enumerate(mb):
        if unit is not None and (unit not in by_unit or byte < by_unit[unit]):
            by_unit[unit] = byte
    for index, unit in pairs.items():
        if unit not in by_unit or index < by_unit[unit]:
            by_unit[unit] = index
    return sorted(by_unit.items())


def hexfield(field):
    text = field[2:] if field.lower().startswith("0x") else field
    try:
        return int(text, 16)
    except ValueError:
        fail(f"not a hex field: {field}")


def decimal(field):
    try:
        return int(field, 10)
    except ValueError:
        fail(f"not a decimal field: {field}")


def best_fit_lines(path):
    # Split on the byte 0x0A; '\r' and NEL (U+0085) are whitespace, as in the Swift generator.
    lines = []
    for raw in path.read_bytes().split(b"\n"):
        text = raw.decode("latin-1")
        fields = [f for f in re.split(r"[ \t\r\x85]+", text.split(";", 1)[0]) if f]
        if fields:
            lines.append((fields, text))
    return lines


def ordered_lead(offset, ranges):
    for low, high in ranges:
        count = high - low + 1
        if offset < count:
            return low + offset
        offset -= count
    return None


def commented_lead(raw):
    marker = raw.find("LeadByte")
    if marker < 0:
        return None
    match = re.match(r"[^\n]*?0x([0-9a-fA-F]+)", raw[marker + len("LeadByte"):])
    return int(match.group(1), 16) if match else None


def parse_best_fit(path):
    name = path.name
    number = 0
    dbcs = False
    mb_default, wc_default = 0x3F, 0x003F
    mb = [None] * 256
    pairs = {}
    wc = []
    section, pending = "", 0
    lead_ranges, previous_lead, ranges_left, lead_cursor, lead = [], -1, 0, 0, -1

    for fields, raw in best_fit_lines(path):
        head = fields[0]
        if head == "CODEPAGE":
            number, section = decimal(fields[1]), ""
        elif head == "CPINFO":
            dbcs = fields[1] == "2"
            mb_default = hexfield(fields[2]) & 0xFF
            wc_default = hexfield(fields[3]) & 0xFFFF
            section = ""
        elif head == "DBCSRANGE":
            ranges_left, lead_ranges = decimal(fields[1]), []
            section, pending, lead_cursor = "DBCSRANGE", 0, 0
        elif head == "DBCSTABLE":
            # The lead byte follows ascending order across the declared ranges, and the comment
            # names it too. bestfit932.txt writes its second range (0xE0-0xFC) only after 0x9F's
            # last trail, so once the ranges run out the comment decides if it continues the run.
            ordered = ordered_lead(lead_cursor, lead_ranges)
            commented = commented_lead(raw)
            if ordered is not None and commented is not None:
                if ordered != commented:
                    fail(f"{name}: DBCSTABLE comment says lead byte {commented:x}, order says {ordered:x}")
                lead = ordered
            elif ordered is not None:
                lead = ordered
            elif commented is not None:
                if commented <= previous_lead:
                    fail(f"{name}: DBCSTABLE lead byte {commented:x} does not continue the sequence")
                lead = commented
            else:
                fail(f"{name}: DBCSTABLE without a lead byte range or a comment")
            previous_lead = lead
            lead_cursor += 1
            pending, section = decimal(fields[1]), "DBCSTABLE"
        elif head == "MBTABLE":
            pending, section = decimal(fields[1]), "MBTABLE"
        elif head == "WCTABLE":
            pending, section = decimal(fields[1]), "WCTABLE"
        elif head == "ENDCODEPAGE":
            section = ""
        elif section == "MBTABLE":
            if pending > 0:
                pending -= 1
                mb[hexfield(fields[0])] = hexfield(fields[1])
        elif section == "WCTABLE":
            if pending > 0:
                pending -= 1
                wc.append((hexfield(fields[0]) & 0xFFFF, hexfield(fields[1]) & 0xFFFF))
        elif section == "DBCSRANGE":
            if ranges_left > 0:
                ranges_left -= 1
                lead_ranges.append((hexfield(fields[0]), hexfield(fields[1])))
        elif section == "DBCSTABLE":
            if pending > 0:
                pending -= 1
                pairs[lead << 8 | hexfield(fields[0])] = hexfield(fields[1])
            elif (ranges_left > 0 and len(fields) == 2
                  and all(f.lower().startswith("0x") for f in fields)):
                ranges_left -= 1
                lead_ranges.append((hexfield(fields[0]), hexfield(fields[1])))

    if number == 0:
        fail(f"no CODEPAGE record in {name}")
    if ranges_left != 0:
        fail(f"{name}: {ranges_left} declared lead byte range(s) are missing")
    units = [unit for unit, _ in wc]
    if len(set(units)) != len(units):
        fail(f"{name}: WCTABLE maps a unit twice")
    wc.sort()
    leads = sorted(b for low, high in lead_ranges for b in range(low, high + 1)) if dbcs else []
    return CodePage(number, dbcs, mb_default, wc_default, mb, pairs if dbcs else {}, wc, leads)


def parse_format_a(path, number):
    mb = [None] * 256
    for raw in path.read_bytes().split(b"\n"):
        line = raw.decode("latin-1").strip()
        if not line or line.startswith("#"):
            continue
        fields = line.replace("\t", " ").split()
        if not fields[0].lower().startswith("0x"):
            continue
        try:
            byte = int(fields[0][2:], 16)
        except ValueError:
            continue
        if not 0 <= byte < 256:
            continue
        if len(fields) < 2 or fields[1].startswith("#") or not fields[1].lower().startswith("0x"):
            continue
        try:
            mb[byte] = int(fields[1][2:], 16)
        except ValueError:
            continue
    return CodePage(number, False, 0x3F, 0x003F, mb, {}, inverse_wc(mb, {}), [])


BEST_FIT = [874, 932, 936, 949, 950, 1250, 1251, 1252, 1253, 1254, 1255, 1256, 1257, 1258]

FORMAT_A = [
    (437, "PC/CP437.TXT"), (720, "derived/CP720.TXT"), (737, "PC/CP737.TXT"),
    (775, "PC/CP775.TXT"), (850, "PC/CP850.TXT"), (852, "PC/CP852.TXT"), (855, "PC/CP855.TXT"),
    (857, "PC/CP857.TXT"), (858, "derived/CP858.TXT"), (860, "PC/CP860.TXT"),
    (861, "PC/CP861.TXT"), (862, "PC/CP862.TXT"), (863, "PC/CP863.TXT"), (865, "PC/CP865.TXT"),
    (866, "PC/CP866.TXT"), (869, "PC/CP869.TXT"),
    (28591, "ISO8859/8859-1.TXT"), (28592, "ISO8859/8859-2.TXT"), (28593, "ISO8859/8859-3.TXT"),
    (28594, "ISO8859/8859-4.TXT"), (28595, "ISO8859/8859-5.TXT"), (28596, "ISO8859/8859-6.TXT"),
    (28597, "ISO8859/8859-7.TXT"), (28598, "ISO8859/8859-8.TXT"), (28599, "ISO8859/8859-9.TXT"),
    (28603, "ISO8859/8859-13.TXT"), (28604, "ISO8859/8859-14.TXT"),
    (28605, "ISO8859/8859-15.TXT"),
    (20866, "MISC/KOI8-R.TXT"), (21866, "MISC/KOI8-U.TXT"), (10007, "APPLE/CYRILLIC.TXT"),
]


def build():
    verify_sources()
    pages = [parse_best_fit(SOURCES / f"WindowsBestFit/bestfit{cp}.txt") for cp in BEST_FIT]
    for cp, file in FORMAT_A:
        page = parse_format_a(SOURCES / file, cp)
        if cp == 10007:
            for byte in list(range(0x20)) + [0x7F]:
                page.mb[byte] = byte
            page.wc = inverse_wc(page.mb, {})
        pages.append(page)

    korean = next(p for p in pages if p.number == 949)
    mb = [korean.mb[b] if b < 0x80 else None for b in range(256)]
    pairs = {i: u for i, u in korean.pairs.items() if 0xA1 <= i >> 8 <= 0xFE and 0xA1 <= i & 0xFF <= 0xFE}
    pages.append(CodePage(51949, True, 0x3F, 0x003F, mb, pairs, inverse_wc(mb, pairs),
                          list(range(0xA1, 0xFF))))

    pages.sort(key=lambda p: p.number)
    if len(pages) != 46:
        fail(f"expected 46 code pages, built {len(pages)}")
    return pages


def bitset(members):
    bits = bytearray(32)
    for byte in members:
        bits[byte // 8] |= 1 << (byte % 8)
    return bytes(bits)


def encode(pages):
    directory_size = 8 + 12 * len(pages)
    directory = bytearray(b"NPCP" + struct.pack("<HH", VERSION, len(pages)))
    bodies = bytearray()
    for page in pages:
        if any(page.pairs.get(i) == 0 for i in page.pairs):
            fail(f"{page.number}: a pair maps to U+0000, which the table uses for unassigned")
        directory += struct.pack("<IBBHI", page.number, 1 if page.dbcs else 0, page.mb_default,
                                 page.wc_default, directory_size + len(bodies))
        bodies += bitset(b for b in range(256) if page.mb[b] is not None)
        bodies += struct.pack("<256H", *[u if u is not None else 0 for u in page.mb])
        bodies += bitset(page.leads)
        for lead in page.leads:
            bodies += struct.pack("<256H", *[page.pairs.get(lead << 8 | t, 0) for t in range(256)])
        bodies += struct.pack("<I", len(page.wc))
        for unit, value in page.wc:
            bodies += struct.pack("<HH", unit, value)
    return bytes(directory + bodies)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()

    generated = encode(build())
    if args.check:
        current = OUTPUT.read_bytes() if OUTPUT.is_file() else b""
        if current != generated:
            print(f"gen_codepages: {OUTPUT.relative_to(ROOT)} is stale; run tools/gen_codepages.py",
                  file=sys.stderr)
            return 1
        return 0
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_bytes(generated)
    print(f"gen_codepages: wrote {OUTPUT.relative_to(ROOT)} ({len(generated)} bytes, 46 code pages)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
