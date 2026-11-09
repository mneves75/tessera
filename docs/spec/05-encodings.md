# 05 — Encodings, EOL, load and save (M1)

Sources are at tag `v8.9.9`. Fixture ids refer to [14-conformance.md](14-conformance.md); every
behavior below is **unverified** until its fixture exists.

## Encoding model

Notepad++ tracks two things per buffer (`Buffer.h`): a `UniMode` and an integer code page
`encoding` (`-1` = none).

| UniMode | Meaning | BOM written |
|---|---|---|
| `uni8Bit` | "ANSI": bytes kept raw in the system code page | no |
| `uni7Bit` | pure ASCII, treated as ANSI | no |
| `uniUTF8` | UTF-8 with BOM | EF BB BF |
| `uniUTF8_NoBOM` | UTF-8 | no |
| `uni16BE`, `uni16LE` | UTF-16 with BOM | FE FF / FF FE |
| `uni16BE_NoBOM`, `uni16LE_NoBOM` | UTF-16 without BOM | no |

Scintilla's document content follows from that:

- `encoding != -1` (a code page chosen from Encoding > Character sets, or detected by uchardet):
  bytes are converted **to UTF-8** on load (`Buffer.cpp:2292–2298`) and back to that code page on
  save (`FileManager::saveBuffer`, `Buffer.cpp:1623–1638`; snapshot payloads `1380`, elevated save
  `1463`). The document is UTF-8.
- `encoding == -1` and Unicode modes: `Utf8_16_Read::convert` turns UTF-16 into UTF-8; the document
  is UTF-8.
- `encoding == -1` and `uni8Bit`/`uni7Bit`: bytes pass through unchanged and the document uses the
  system ANSI code page. Exception: with Windows "Beta: UTF-8 for worldwide language support" on,
  `uni8Bit` files are converted from `defaultCodepage()` instead (`Buffer.cpp:2309–2340`).

> Correction recorded for [01-architecture.md](01-architecture.md): a Scintilla document holds UTF-8
> except for undetected ANSI files, which hold raw bytes in the ANSI code page.

## Load: decision order (requirement ENC-LOAD-1)

On the first 128 KiB block (`blockSize = 128*1024 + 4`, `Buffer.cpp:56`):

1. **BOM** (`Utf8_16_Read::determineEncodingFromBOM`, `Utf8_16.cpp:275`): FE FF → UTF-16 BE,
   FF FE → UTF-16 LE, EF BB BF → UTF-8. A BOM clears any code page (`encoding = -1`).
2. Else, if the encoding is still unknown and *Preferences > MISC > Autodetect character encoding*
   is on: **uchardet** over that first block (`FileManager::detectCodepage`, `Buffer.cpp:1934`);
   the charset name maps to a code page via `EncodingMapper`. A **TIS-620** answer is ignored
   (uchardet confuses UTF-8 with it).
3. Else `Utf8_16_Read::determineEncoding` (`Utf8_16.cpp:222`): UTF-16 LE without BOM when the length
   is even, byte 0 ≠ 0, byte 1 = 0 and Windows `IsTextUnicode(IS_TEXT_UNICODE_STATISTICS)` agrees;
   otherwise `utf8_7bits_8bits()` (`Utf8_16.cpp:45`): any NUL → not UTF-8; valid UTF-8 sequences of
   2–4 bytes → `uniUTF8_NoBOM`; only ASCII → `uni7Bit`; anything else → `uni8Bit`. UTF-16 BE without
   BOM is never detected.
4. HTML/XML files: a declared `encoding="…"` or `<meta charset>` is applied before loading
   (`NppIO.cpp:443`, `Notepad_plus.cpp:1187`).

Later blocks are converted with the same decision; a multibyte character split across blocks is
carried into the next block (`incompleteMultibyteChar`, up to 8 bytes).

macOS adaptation:
- `IsTextUnicode` does not exist. ENC-LOAD-2: port its `IS_TEXT_UNICODE_STATISTICS` test as a
  C++ function in NppCore with fixtures from the reference build on the four profiles.
- "System ANSI code page" is a Tessera setting (default 1252), because macOS has no ACP. Every
  reference profile's ACP is a fixture parameter.

Edge cases with fixtures: empty file (UTF-8 default per New Document settings); one byte; file
ending mid-UTF-8 sequence; NUL inside otherwise valid UTF-8; UTF-16 LE odd length; a 128 KiB
boundary inside a 4-byte character; a file of 200 MB (large-file mode, no styling).

## EOL (ENC-EOL-1)

`getEOLFormatForm` (`Buffer.cpp:69`): the **first** line break in the file decides: CR LF →
Windows, lone CR → Mac (classic), LF → Unix; none → the New Document default. Mixed files keep
their bytes; Edit > EOL Conversion rewrites all of them. Detection runs on the converted UTF-8
bytes for Unicode files and on raw bytes for code-page files.

## Save (ENC-SAVE-1)

`FileManager::saveBuffer` (`Buffer.cpp:1510–1746`) writes with `Utf8_16_Write` in the buffer's
`UniMode` (adding the BOM it implies), converting from UTF-8 to `encoding` in 128 KiB chunks when a
code page is set. Characters with no mapping in the target code page are replaced by the converter
(lossy save); Notepad++ shows no warning.

macOS adaptation (exception, data safety): Notepad++ opens the target file and writes in place.
Tessera writes to a temporary file in the same directory and replaces the original with
`FileManager.replaceItemAt`, which keeps the original's permissions, extended attributes and
creation date; a symlink is resolved and its target replaced. If the directory is not writable but
the file is, Tessera falls back to an in-place write. Fixtures compare **bytes on disk** with the
reference build for every UniMode and code page.

## Encoding menu (ENC-MENU-1)

- *Encode in …* (ANSI, UTF-8, UTF-8-BOM, UTF-16 BE/LE BOM): reinterprets the file's bytes.
- *Convert to …*: converts the text, marks the buffer dirty.
- *Character sets*: 46 code pages in 16 groups (`Notepad_plus.rc`, Encoding menu): ISO 8859-x,
  Windows-125x, OEM 437/720/737/775/850/852/855/857/858/860–863/865/866/869, KOI8-R/U, Mac Cyrillic,
  Big5, GB2312, Shift-JIS, EUC-KR, Windows 949, TIS-620. Each maps to an ICU or CFStringEncoding
  converter in NppCore; a byte round-trip fixture per code page proves the mapping, and any code
  page whose ICU table differs from Windows' is listed as an exception with its differing bytes.

## Documented exceptions (M1)

- ENC-EX-1 — end of file inside a multibyte character (code-page files): upstream copies the carry
  bytes from `data + blockSize - incomplete` even after a short final block (`Buffer.cpp:2352`) and
  re-processes stale bytes. Tessera carries the real tail and converts a dangling remainder
  leniently, so no bytes vanish or repeat. Fixture `ENC-EOF-01` records both outputs.
- ENC-EX-2 — `Utf8_16_Write::convert()` reads one unit past its input (`Utf8_16.cpp:492–498`);
  Notepad++ saves through `writeFile`, so the façade reproduces `writeFile`'s loop over the vendored
  `Utf8_Iter` and `k_Boms`. Saved bytes equal `writeFile`'s.
- Under review: "Encode in …" on a buffer with a code page. Upstream warns that undo is lost,
  clears the code page and reloads with uchardet off, so the reload's BOM/UTF-8 scan decides the
  mode (`NppCommands.cpp:3060–3088`); M1 keeps the chosen mode.

## Implementation plan for M1

NppCore extracts `Utf8_16.cpp/.h` (Windows file I/O and `Parameters` dependency replaced by a
byte-buffer interface), `uchardet/` (portable C++, compiled as-is), `EncodingMapper.cpp`, and
`WcharMbcsConvertor` (replaced by ICU-backed conversion with the same signature). Each is a row in
[portability-ledger.csv](portability-ledger.csv).
