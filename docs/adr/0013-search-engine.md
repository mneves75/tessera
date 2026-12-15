# ADR 0013 — Regex engine for Notepad++ search

Status: accepted, 2026-11-16 (M3, ticket 1 of [the M3 plan](../specs/m3-search/plan.md)). Proposed
2026-11-15.

## Context

Notepad++ v8.9.9 searches with Boost.Regex 1.92 through its own wrapper,
`boostregex/BoostRegExSearch.cxx`, over a UTF-16 view of the UTF-8 document
(`UTF8DocumentIterator.cxx:155–165`). It formats replacements with Boost `format_all`
(`BoostRegExSearch.cxx:466–478`). The wrapper is stateful: whether a zero-length match may repeat
depends on the last match and on the edits since (`_lastMatch.isContinuationSearch`, `:104–112`,
`:296–330`, the watcher at `:144–167`). Zed v1.28.1's search (`crates/project/src/search.rs`) uses
`fancy-regex` 0.19 and its `$1`/`${name}` expansion, inside a closed `SearchQuery` enum.

## Decision

Option 3: Boost through Notepad++'s own wrapper, in `crates/npp_regex`, the pattern of ADR 0014.

- **Sources.** `crates/npp_regex/upstream/` tracks the v8.9.9 tree: `boostregex/`
  (`BoostRegExSearch.cxx`, `UTF8DocumentIterator.{cxx,h}`, `AnsiDocumentIterator.h` and the
  Boost.Regex 1.92 headers they include), `scintilla/src/` (`UniConversion.{cxx,h}`, `Position.h`,
  `Debugging.h`, `SplitVector.h`), `scintilla/include/` (`ScintillaTypes.h`, `BoostRegexSearch.h`) and
  `scintilla/License.txt`: 76 files, pinned by `SHA256SUMS`. Two targeted patches are carried and
  recorded in `docs/spec/portability-ledger.csv`: `BoostRegExSearch.cxx` restores `_match = bestMatch`
  before returning from `FindTextBackward` so `format_all` formats the winning backward match, and
  `UniConversion.cxx` bounds-checks `i < wsv.length()` in `UTF8FromUTF16` before reading a trailing
  lone surrogate's pair. The test `upstream_matches_sha256sums` fails when a file changes, appears or
  disappears. `.gitattributes` keeps the CR LF files and BOMs as they are.
- **Pruning.** Notepad++ ships 180 Boost files. Only the 64 that `-M` lists for this build are
  vendored: the closure of Apple clang on macOS, plus GCC 16 and clang with libstdc++ on Linux
  (Agents Notes), which add `compiler/gcc.hpp`, `platform/linux.hpp` and `stdlib/libstdcpp3.hpp`.
  Another compiler or platform may need files that were left out. The 116 omitted files are whole
  files: `config/compiler/*` except `clang.hpp`, `clang_version.hpp` and `gcc.hpp`,
  `config/platform/*` except `macos.hpp` and `linux.hpp`, `config/stdlib/*` except `libcpp.hpp`
  and `libstdcpp3.hpp`, `config/abi/*`, `config/no_tr1/*`, the
  `config/assert_cxx*.hpp` checks, `config/{abi_prefix, abi_suffix, auto_link, header_deprecated,
  pragma_message, requires_threads, warning_disable}.hpp`, `exception/*` except `exception.hpp`, `regex/icu.hpp`,
  `regex/mfc.hpp`, `regex/concepts.hpp`, `regex/pending/*`, and `regex/v5/{cregex, icu,
  iterator_traits, u32regex_iterator, u32regex_token_iterator, unicode_iterator,
  w32_regex_traits}.hpp`. No file is edited.
- **Stand-ins.** `crates/npp_regex/standin/` holds Tessera's headers for the Scintilla includes the
  wrapper names but does not use. They are empty, except `CharClassify.h`, which has a forward
  declaration. `Document.h` declares only what the wrapper calls, with Scintilla's signatures:
  `CharAt`, `Length`, `CodePage` (always `SC_CP_UTF8`, ADR 0006), `MovePositionOutsideChar`,
  `NextPosition`, `AddWatcher` and `RemoveWatcher`, plus `DocWatcher`, `DocModification` and
  `RegexSearchBase` (`Document.h:139–151`, `:694–750`). `bridge/npp_regex.cpp` gives the bodies. The bytes live in Scintilla's own gap buffer, a
  `SplitVector<char>` as in `CellBuffer` (`CellBuffer.h:102`, `CellBuffer.cxx:345-401`), so a
  Replace All of adjacent matches moves no text, as in Notepad++; Rust reads the two sides of the
  gap (`SearchDocument::parts`) and only `text()` joins them. The
  positioning functions transliterate the UTF-8 branches of `Document.cxx:760–930`. `FindText`
  and `SubstituteByPosition` follow `Document.cxx:2352–2364` and `:2569–2574`, including the empty
  search string that returns `minPos`. Edits notify the watchers as `DeleteChars` and
  `InsertString` do (`:1473–1574`): `BeforeDelete`/`DeleteText`, then
  `BeforeInsert`/`InsertText`, flagged `User`, `Undo` or `Redo`. `~Document` sends
  `NotifyDeleted` (`:204–208`).
- **Build.** `build.rs` compiles the two wrapper `.cxx` files, `UniConversion.cxx` and the bridge
  with `cc` 1.4.3 as C++20. It defines `SCI_OWNREGEX` and `BOOST_REGEX_STANDALONE`
  (`boostregex/nppSpecifics.mak:18`) and `NDEBUG`, as Notepad++'s release builds do
  (`scintilla/win32/Scintilla.vcxproj:149`), so `PLATFORM_ASSERT` and Boost's asserts compile out.
  It includes `<cstdint>` ahead of every file (`-include cstdint`): `ScintillaTypes.h` uses
  `intptr_t` and `uintptr_t`, which MSVC and libc++ reach through other headers and libstdc++
  does not, and Agents Notes builds this crate on Linux.
  It uses `-O2` in every profile: the complexity limit counts states, so the time an unoptimized
  build takes to reach it grows. The only dependency is `cc`, which was already in the lock.
- **API.** `SearchDocument::new(&str)` makes one document. Keep one per buffer and one per Find in
  Files worker. The API has three calls:
  - `find(pattern, from, to, FindFlags)` is `SCI_SEARCHINTARGET`; `from > to` searches backward.
    The positions are signed, as Notepad++ sends them: an upward Find from 0 targets −1..0, and
    the wrapper's continuation rule reads that raw −1.
    `FindFlags` maps to the `SCI_SETSEARCHFLAGS` word: `SCFIND_REGEXP | SCFIND_POSIX`, plus Match
    case, Whole word (passed through, ignored by the wrapper), `DOTMATCHESNL`, the `EMPTYMATCH_*`
    mode, `ALLOWATSTART` and `SKIPCRLFASONE`.
  - `format_all(format)` is `SCI_REPLACETARGETRE`'s substitution over the last match, as a
    `String`.
  - `replace(range, &str, EditSource)` applies an edit and notifies the watcher.

  The flags each Notepad++ operation adds (`FindReplaceDlg.cpp:3063–3087`, `:3540–3545`) stay in
  `npp_core::search`, and so do Normal and Extended search. `npp_core` depends on `npp_regex`
  for that (M3 ticket 2): `npp_core` stays free of Zed, and `npp_regex` depends only on `cc`.
- **Errors.** The wrapper returns −2 for `regex_error`, which includes Boost's complexity limit
  (`perl_matcher_non_recursive.hpp:206`, `pattern_except.hpp:93–98`), so a catastrophic pattern
  reads "Invalid Regular Expression" with Boost's complexity text. It returns −3 for other
  exceptions. Each becomes `Error::InvalidRegex` or `Error::Search` with `g_exceptionMessage`. The
  bridge catches every exception its entry points can see. `SubstituteByPosition` catches none:
  formatting an unmatched result throws `logic_error` (`match_results.hpp:113–114`). The bridge
  refuses before that (next point) and still returns any throw as `Error::Format`.
- **Safety.**
  - `g_exceptionMessage`, which every `FindText` clears (`BoostRegExSearch.cxx:274`, `:284`),
    is `thread_local` in the vendored copy (a ledger row), so each thread reads its own find's
    message. Searches in different documents run at once: no lock spans a find. (Revised
    2026-11-28: one process-wide lock covered each `FindText`, so a capped find on one thread
    held every other search for its whole run; security audit run 2, `g_findLock`. The other
    mutable state the engine reaches, Boost's object and memory-block caches and the traits'
    message catalog, is guarded inside Boost. The build defines `BOOST_HAS_THREADS` before
    the first include. Standalone Regex otherwise parses `object_cache.hpp:69-75` before
    `boost/config.hpp` defines it. ThreadSanitizer found simultaneous list writes at
    `object_cache.hpp:121` with eight concurrent searches. The cache mutex protects only
    lookup and insertion, leaving independent matches free to run in parallel.)
  - `SubstituteByPosition` frees its last buffer before formatting (`:467–471`). An exception
    after an earlier success would leave that pointer to be freed again. Only an allocation
    failure can throw then, and the bridge aborts, as a failed Rust allocation does.
  - Boost's `match_results` keeps iterators at the byte positions of the text it matched. After
    an edit they point into other characters: a trail byte decoded as a lead indexes past
    `m_firstByteMask` (`UTF8DocumentIterator.cxx:92`, `:130–140`, `:178`). The bridge's
    `Document` counts edits, and only its `FindText` regex branch records the count, when the
    engine returns a match. `format_all` fails unless that record equals the current count, so
    an edit, or a search that never reached the engine (the empty search returns its start
    first, `Document.cxx:2355`), leaves nothing to format until the engine matches again. The
    continuation state the watcher keeps is unchanged (found in review, 2026-11-16).
  - `format_all` refuses a replacement that Boost would turn into a unit above FFFF. Boost puts
    a `\x{…}` value as one `wchar_t` (`regex_format.hpp:536–558`), which is 32 bits on macOS.
    Scintilla's `UTF8Length` counts 3 bytes for a unit above FFFF, but `UTF8AppendCharacter`
    writes 4 (`UniConversion.cxx:66–103`), so `wcharToUtf8`'s buffer would overflow. Windows cuts
    the value to 16 bits instead, so this is a recorded divergence. The check scans the
    replacement as `basic_regex_formatter::format_all` does: an escape consumes the next
    character, so `\\x{1F600}` is literal text (`:222–224`), and nothing else is skipped: `$`
    forms and `$+{…}` names are scanned as text, which can only refuse more (a skip would have
    to model `format_perl` exactly; `$$+{\x{1F600}}` is an escape after a literal `$`). The
    digits are read by `trivial_format_traits` (`:69–71`, the default for
    `match_results::format`, `:1080`) through `global_toi`, which gives −1 on overflow and is
    cast to `int`. A negative or unclosed value is put as literal `x` (`:540–555`). The check
    cannot sit on the formatted string, because `SubstituteByPosition` formats and converts in
    one expression of a vendored file (`BoostRegExSearch.cxx:476`), and `wcharToUtf8` and
    `UTF8Length` are vendored too (`:492–501`, `UniConversion.cxx:66–103`).
  - The text is always valid UTF-8. `new` and `replace` take `&str`, and `replace` refuses
    non-boundary ranges. On invalid bytes, upstream's iterator indexes past `m_firstByteMask` for
    a 0xFE or 0xFF lead (`UTF8DocumentIterator.cxx:130–139`). Stepping back it also skips a stray
    trail byte that stepping forward counted (`:113–115`), which can end a match before it starts.
  - Valid UTF-8 is not enough on its own. `UTF8Classify` also flags the noncharacters (U+FFFE,
    U+FFFF, U+FDD0–FDEF and each plane's last two code points) invalid, with their full width
    (`UniConversion.cxx:372–393`), and Scintilla's `InGoodUTF8` and `NextPosition` then step over
    them a byte at a time. A backward search stepped onto a trail byte and started the iterator
    there, and `readCharacter` read past `m_firstByteMask` (AddressSanitizer, security audit
    2026-11-26). The bridge treats such a result as a character of its width (Tessera's text
    cannot hold the invalid sequences Scintilla guards against), and the vendored `readCharacter`
    stops its length count at 6, so a later slip only misreads a character.
- **Licence.** Boost Software License 1.0 for Boost, Scintilla's licence (`License.txt`) for
  Scintilla, GPL for Notepad++'s wrapper files. All are compatible with GPL-3.0-or-later.

## Behavior table

The Boost column is the expected value, taken from the cited Boost or Notepad++ source and
asserted by `adr_0013_table` and its neighbours in `crates/npp_regex/tests/search.rs`. Two rows
were written, failed on the first run, and were then re-derived from the source: `(?<=ab|c)d`
and `$&` after `.` on U+1F600. The values now in the table are the source's, and a Windows
capture should confirm both. The fancy-regex column is the 2026-11-15 spike
(`.scratch/spike-e2`).

| Case | fancy-regex 0.19 | Boost through the wrapper | Source of the Boost value |
|---|---|---|---|
| `(?<=a)b`, `foo=\Kbar`, `a\r?\nb` | same | `1..2`, `4..7`, `0..4` | archived EngineTests |
| `(?>a+)b`, `a++b`, `(a)?(?(1)b\|c)`, `[[:digit:]]`, `(?<name>…)` | same | match | Boost syntax |
| `(?<=ab\|c)d` | `2..3` | invalid regular expression | `basic_regex_creator.hpp:1009–1011`: lookbehind alternatives must have one length |
| `(?<=ab\|cd)e` on `cde` | — | `2..3` | same rule |
| `\Qa.b\E` on `axb a.b` | compile error | `4..7` | Boost syntax |
| `a\hb` on `a b` | no match (silent) | `0..3` | Boost syntax |
| `\((?:[^()]\|(?R))*\)` on `(a(b))` | `2..5` | `0..6` | Boost syntax |
| `^.{2}$` on U+1F600 | no match | `0..4` (two UTF-16 units) | `UTF8DocumentIterator.cxx:155–165` |
| `.` on U+1F600 | — | `0..0`: one unit ends inside the character, at its first byte, and `$&` then copies nothing | `UTF8DocumentIterator.h:45–48`, `:71–74` |
| `(?<=a.)x`, `(?<=a..)x` on `a`U+1F600`x` | — | no match, `5..6` | lookbehind counts units |
| `(a)\1` on `xaa` | — | `1..3` | backreference |
| `^` and `$` in `a\r\nb` (Replace All scan) | — | `^` at 0, 3; `$` at 1, 4 | `perl_matcher_common.hpp:390`, `:419` |
| `^` three times, Find Next from the caret | — | 0, 3, 6 in `ab\ncd\nef` | `BoostRegExSearch.cxx:321–326` |
| `(a+)+b` on 30 `a` | — | invalid regular expression (complexity) | `perl_matcher_common.hpp:178–182`, `regex/config.hpp:291–292` |
| replacement `\2=\1`, `[$&]`, `\U$1\E!`, `(?1yes:no)` | left literal | `v=k`, `[ab]`, `AB!`, `no` | Boost `format_all` |

The 2026-11-15 table listed `(?<=ab|c)d` as "same" without checking Boost. Boost 1.92 rejects it.

## Rejected options

1. **`fancy-regex` with a pattern translator** (`\Q…\E`, `\h`, `\v`, `\<`, `\>`) and a Tessera
   `format_all`. It is pure Rust and already in the dependency graph, but it counts code points,
   not UTF-16 units (`^.{2}$` on U+1F600), differs on `(?R)`, and rejects nothing it does not
   know: an untranslated `\h` fails silently. Every Boost feature would become a translation
   rule to verify, and so would every difference in replacement syntax.
2. **A Rust `format_all`** next to Boost's search. It duplicates a formatter that exists, and its
   case escapes, conditionals and named groups would have to match Boost's parser
   (`regex_format.hpp`) case by case. Boost's own formatter reads the same `match_results` as the
   search.
3. **PCRE2** (`pcre2` crate) plus a formatter. It covers `\Q…\E`, `\h` and `(?R)`, but not Boost's
   `\<`/`\>` or UTF-16 unit semantics, and it adds a C library without bringing parity.
4. **The archive's headless Scintilla `Document`** instead of a stand-in. This is the fallback if
   the stand-in fails. It compiles about 20 Scintilla files to provide six functions.

## Open points

- Boost selects `cpp_regex_traits` off Windows (`regex_traits.hpp`). Notepad++ on Windows uses
  `w32_regex_traits`. `\w`, `[[:alpha:]]` and case folding on non-ASCII text may differ (the M3
  plan's red-team item 2) until a Windows capture runs.
- A pattern escape above FFFF, such as `\x{1F600}`, compiles to one 32-bit unit that no
  document unit can equal. Windows' 16-bit `wchar_t` handles it differently. Unverified until a
  Windows capture runs.
- A match that ends between the two units of a supplementary character is empty, as in
  Notepad++: the iterator's `==` ignores which unit it is on (`UTF8DocumentIterator.h:45–48`), so
  `$&` after `.` on U+1F600 copies nothing. When a lone surrogate does reach the formatter,
  `UTF8FromUTF16` pairs it with the next unit or the terminating 0 (`UniConversion.cxx:119–126`),
  so the result is always UTF-8 and `format_all` returns a `String`.
