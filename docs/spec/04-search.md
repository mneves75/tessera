# 04 — Search and replace (M3)

Sources at tag `v8.9.9`: `PowerEditor/src/ScintillaComponent/FindReplaceDlg.cpp/.h`,
`boostregex/BoostRegExSearch.cxx`, `boostregex/UTF8DocumentIterator.cxx`. Every rule is
unverified until its fixture exists ([14-conformance.md](14-conformance.md)).

## Search modes

| Mode | Query handling | Scintilla flags |
|---|---|---|
| Normal | literal bytes | `SCFIND_MATCHCASE?`, `SCFIND_WHOLEWORD?` |
| Extended | escapes converted first (below), then literal | same as Normal |
| Regular expression | Boost.Regex (ECMAScript grammar + `icase`), whole buffer | `SCFIND_REGEXP | SCFIND_POSIX`, `SCFIND_REGEXP_DOTMATCHESNL` when ". matches newline" is on |

`Searching::buildSearchFlags` (`FindReplaceDlg.h:124–129`) composes those; every operation then adds
Notepad++'s own flags (`BoostRegexSearch.h`):

| Operation | Added flags | Source |
|---|---|---|
| Find Next / Previous | `EMPTYMATCH_ALL | SKIPCRLFASONE` | `FindReplaceDlg.cpp:3067` |
| Replace (next) | `EMPTYMATCH_NOTAFTERMATCH | SKIPCRLFASONE` | `:3071` |
| Find next for replace | `EMPTYMATCH_ALL | EMPTYMATCH_ALLOWATSTART | SKIPCRLFASONE` | `:3075` |
| Replace All, Find All, Count, Mark All | `SKIPCRLFASONE | EMPTYMATCH_NOTAFTERMATCH` | `:3540–3545` |

SRCH-CRLF-1: when the search starts between a CR and an LF, empty matches are disabled for that
search (`EMPTYMATCH_NONE`, `:3083–3087`), so a zero-length match never lands inside a line break.

## Regex semantics that must match

- Engine: Notepad++'s `BoostRegExSearch.cxx` compiled unmodified (M0 proves lookbehind, `\K`,
  multi-line). Replacement uses Boost `format_all` (`$1`, `\1`, `$&`, `(?1yes:no)`, `\U…\E`,
  `\L…\E`), as the manual describes.
- UTF-8 documents are iterated as UTF-16 code units (`UTF8DocumentIterator.cxx:155–165`): a
  character above U+FFFF is two units for `.`, `{n}` and lookbehind lengths. Fixture SRCH-SMP-*.
- ANSI documents use `AnsiDocumentIterator.h` with the document's code page.
- Invalid patterns return -2 and the Boost message through message 5000; the dialog shows it.
- Backward regex search is disabled unless the advanced setting enables it (manual, Searching).

## Extended mode (SRCH-EXT-1)

`Searching::convertExtendedToString` (`FindReplaceDlg.cpp:132`) works on the query as UTF-16 units:

| Escape | Result |
|---|---|
| `\r` `\n` `\t` `\0` `\\` | CR, LF, TAB, NUL, backslash |
| `\bNNNNNNNN` | 8 binary digits |
| `\oNNN` | 3 octal digits |
| `\dNNN` | 3 decimal digits |
| `\xHH` | 2 hex digits |
| `\uHHHH` | 4 hex digits (one UTF-16 unit) |
| anything else, or too few digits | kept literally: backslash + character |

The converted UTF-16 string is then encoded to the document's encoding. Because the unit is
UTF-16 on Windows, `😀` forms one emoji; macOS `wchar_t` is 32-bit, so the port keeps the
conversion on explicit UTF-16 units. Fixtures SRCH-EXT-01…12 cover each escape, the fallbacks, NUL
search and a surrogate pair.

## Operations

Find Next/Previous (wrap around, direction), Count, Find All in current / all open documents,
Replace, Replace All (current, all open documents), Replace in Files, Find in Files (filters,
directory, sub-folders, hidden folders, "prefer disk content over open buffers"), Mark (style or
bookmark lines, purge each search, copy marked text), incremental search bar, Search Results panel
(styled by `LexSearchResult`), Find (Volatile) Next/Previous, Select and Find Next/Previous.
Each gets a requirement block in this chapter when M3 starts, with its dialog options and their
`config.xml` keys (`FindHistory`).

## Fixtures to capture (M3)

`SRCH-EMPTY-*` zero-length patterns (`^`, `$`, `\b`, `(?=x)`) under Find Next, Replace All and
Count, including CRLF files; `SRCH-SMP-*` supplementary characters; `SRCH-EXT-*` as above;
`SRCH-REPL-*` replacement syntax; `SRCH-ANSI-*` code-page documents (1252, 932);
`SRCH-WORD-*` whole-word with Notepad++'s word characters setting.
