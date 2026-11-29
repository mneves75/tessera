# BBEdit-inspired macOS power-editor features (0.5.0)

Normative specification for the 13 Tessera-only features adopted from the BBEdit 16.1 feature review.
None of these changes alter any Notepad++ v8.9.9 XML format (`config.xml`, `shortcuts.xml`,
`session.xml`, `langs.xml`, `stylers.xml`, `contextMenu.xml`) or `menu_table.rs` (`IDM_*` ids stay
unchanged). Every Tessera-only preference is stored under `UserDefaults` (`MAC-PREF-1`) or in a
`0600` private file inside Tessera's settings folder.

## Menu placement (Option A)

- All Tessera-only interactive commands live under **`Tools › Tessera`** (plus **`Command Palette…`**
  and **`Open File by Name…`** in the **`Tessera`** application menu, with non-conflicting shortcuts
  `⌥⌘P` and `⌘⇧O`; `⌘⇧P` stays bound to Notepad++'s `IDM_MACRO_PLAYBACKRECORDEDMACRO`).
- Notepad++'s generated menu bar (`npp_core::menu::MAIN_MENU`, `command-coverage.md`) remains
  unchanged at 478/480 commands.

## Features

### 1. Command Palette & Open File by Name (`MAC-NAV-1`)
- **Command Palette (`⌥⌘P`)**: searchable modal listing all performed Notepad++ menu commands
  (localized labels + category path) and all Tessera-only commands. Selecting an item executes it on
  the active workspace window.
- **Open File by Name (`⌘⇧O`)**: searchable modal fuzzy-matching open tabs, Folder as Workspace
  files (bounded scan), and Project Panel entries; selecting opens or activates the file.

### 2. CLI `results`, `find`, and `diff` (`MAC-CLI-2`, closing `12-macos-integration.md` line 646)
- **`<cmd> | tessera results [-p PATTERN] [-t TITLE]`**: reads up to `MAX_STDIN` (8 MiB), parses
  diagnostic lines (`file:line[:col]: [error|warning|note:] message`, or a custom Boost regex pattern
  with capture groups), and displays them as clickable hits in the Search Results panel.
- **`tessera find <query> <paths...> [-g|--regex] [-e|--extended] [-n|--case] [-w|--word] [--gui]`**:
  searches files using `npp_core::search` + `uchardet` encoding detection; prints `file:line: text`
  to stdout by default, or sends hits to the running app's Results panel with `--gui`.
- **`tessera diff <left> <right>`**: opens both files in Tessera and opens the Compare view.
- `crates/tessera_cli/tessera.1` documents all three subcommands and flags and passes `mandoc -T lint`.

### 3. Unix Text Filters (`MAC-FILTER-1`)
- **`Apply Unix Text Filter…`** and **`Paste Using Filter…`**: pipes the current selection (or whole
  document when no selection, or clipboard for Paste Using Filter) into an explicit user-chosen
  local shell command or executable script from `<settings>/Text Filters/`, bounded at 16 MiB stdout
  and a 15 s timeout, and replaces the target range in one undo step (`O3` user-initiated action).
  Non-zero exit status surfaces stderr and leaves the buffer untouched.
  The filter runs in its own process group, and one thread drives its pipes without blocking.
  As soon as the shell exits, while it is still unreaped (so its ID cannot have been reused), the
  group is killed once and the shell reaped. A job it left behind, such as `cmd >/dev/null &`,
  can neither outlive the run nor hold a pipe open. Nothing is signalled after the reap or after
  a failed wait. A success is complete at stdout's end of file. A failure is complete at
  stderr's end of file, or at the deadline, and is reported with its exit status and the first
  64 KiB of stderr, even while a helper outside the group holds stdout. The rest of stderr is
  read and dropped, so a filter writing more is not killed by `SIGPIPE`. A shell still running at
  the deadline is killed with its group and reported as timed out. A shell that exited with
  success but whose stdout has not ended by the deadline reports an output timeout. Input is
  written at most 8 KiB per pass, so a large selection never holds up the deadline. At the deadline every pipe end the run
  holds is closed, so a helper outside the group cannot keep a reader waiting (`tessera-formal`
  FINDINGS-rpc.md §7, §9).

### 4. Expanded Shortcuts App Intents (`MAC-INT-1` parity with BBEdit 16)
- Sandboxed `TesseraIntents.appex` (`crates/shortcuts_text` + `apple/Intents/TextActions.{h,swift}`)
  adds:
  - **Extract Lines Containing** (`tessera_extract_lines_containing`)
  - **Delete Lines Containing** (`tessera_delete_lines_containing`)
  - **Process Duplicate Lines** (`tessera_process_duplicate_lines`)
  - **Transform Text** (`tessera_transform_text` — 19 operations: upper, lower, title/word/sentence/line/alternate case,
    strip trailing whitespace, remove blank lines, remove line breaks, ensure line break at EOF,
    normalize line endings, normalize spaces, educate/straighten quotes, precompose/decompose Unicode,
    strip diacriticals, convert to ASCII).
- Main-app foreground intents (`apple/FrontDocumentIntents/` + `crates/tessera/src/shortcuts_host.rs`):
  - **Get Front Document Text** adds `source` (`Entire Document` / `Selection` / `Selection or Entire Document`, default `Entire Document`).
  - **Set Front Document Text** adds `target` (`Entire Document` / `Selection`, default `Entire Document`).
  - **Set Front Document Selection Range** (start UTF-8/character offset + length, local-device authenticated).
- `tools/check_bundle.py` verifies all 8 extension intents and all 3 main-app intents.

### 5. Search Extract, Process Lines Containing & Find & Select All (`MAC-SRCH-1`)
- **Extract Matches to New Document**: runs the active Find query/options (Normal/Extended/Regex) and
  places every match (or expanded replacement when non-empty) on its own line in a new untitled tab.
- **Process Lines Containing…**: extracts or deletes lines matching (or not matching) a query using
  `npp_core::search` (Normal/Extended/Regex).
- **Find & Select All**: converts all matches of the active query in the current document into live
  multi-selections in the editor.

### 6. Pattern Playground (`MAC-REGEX-1`)
- Non-modal scratch window wired directly to `crates/npp_regex` (Boost.Regex): editable pattern,
  replacement, flags (`Match case`, `. matches newline`), sample text (seeded from selection if any),
  live match list with capture groups (`$0`, `$1`…), live replacement preview, and a compact Boost
  syntax cheat sheet.

### 7. Zap Gremlins & Unicode / Whitespace Hygiene (`MAC-TEXT-1`)
- Pure `npp_core::text_tools` operations exposed under `Tools › Tessera › Text & Unicode` and the
  Command Palette, each applying in one undo transaction:
  - **Zap Gremlins** (delete, replace with `\xNN`/`\u{NNNN}` escapes, or replace with `•` for
    non-ASCII, control chars, NUL, and zero-width/format chars).
  - **Precompose Unicode (NFC)**, **Decompose Unicode (NFD)**, **Strip Diacriticals**,
    **Convert to ASCII**, **Normalize Spaces (NBSP → space)**, **Educate Quotes**,
    **Straighten Quotes**.

### 8. Built-in Diff / Compare (`MAC-DIFF-1`)
- Uses `imara-diff` in `npp_core::inspect::unified_diff`:
  - **Compare Active Views**: diffs the active documents in Main View and Sub View (or the two most
    recent tabs) into a new read-only `Diff`-highlighted untitled document showing summary + unified
    hunks.
  - **Compare Against Disk File**: reads the active file's current on-disk bytes through `safe_save`
    and diffs them against the in-memory buffer so users can inspect edits or external changes before
    saving/reloading.

### 9. Highlight Patterns (`MAC-HL-1`)
- Persistent user-defined literal or Boost regex rules (name, pattern, regex flag, case flag, enabled,
  RGBA color), stored `0600` in `<settings>/tessera-highlight-patterns.json`.
- Painted live on every open non-large editor via `HighlightKey::HighlightsTreeView(100 + idx)` with
  a per-document character cap (1 MiB) to prevent typing stalls (`T1`).
- Each repaint shares 4096 matches across all patterns, including empty matches which advance
  one Unicode character. Scanning checks an 8 ms deadline between matches and retains the
  highlights already found.
- One find cannot be cut short: a regular expression that runs into Boost's complexity cap
  (`error_complexity`) has run its whole state budget first. Such a rule paints nothing and is
  switched off for that editor's buffer until the buffer is edited or the rule changes, so a
  repaint with neither does not run it again. Saving the rules drops that state for every rule
  that changed or was removed. The pattern scan runs off the UI thread on a background task. A
  repaint with the same buffer, buffer version and rules keeps the scan in flight; any other
  repaint supersedes it. Highlights are applied only if the buffer ID, buffer version, and rules
  still match (one capped find took 0.56–20.6 s in release on a loaded machine, 2026-11-29; security audit run 2,
  `highlight-regex-aggregate-unbounded`; tests
  `a_rule_at_the_complexity_cap_is_off_until_the_buffer_or_the_rule_changes`,
  `superseded_highlight_scan_does_not_apply_stale_highlights`).
- Managed via `Tools › Tessera › Highlight Patterns…` modal.

### 10. Native macOS Spell Checking (`MAC-SPELL-1`)
- Uses AppKit's offline `NSSpellChecker` (respecting macOS system languages including `pt-BR` and
  `en-US`) behind an opt-in `UserDefaults` toggle `spellCheckAsYouType` (default `false`) plus
  **Check Spelling / Toggle Spell Check** and **Find Next Misspelled Word**.
- Capped at 1 MiB per document and skipped in large-file mode. Highlights misspelled spans via
  `HighlightKey::HighlightsTreeView(99)`.

### 11. Power Text Transforms (`MAC-TEXT-2`)
- **Regex-keyed Sort Lines…** and **Regex-keyed Process Duplicate Lines…** (Boost regex capture key).
- **CSV / TSV Columns…** (RFC-4180 quote-aware extract, delete, or rearrange columns).
- **Canonize…** (2-column lookup-table batch search/replace, literal or Boost regex).
- **Prefix / Suffix Lines…**, **Hard Wrap…** (preserving `>` quote prefixes when enabled).
- **Copy & Append**, **Cut & Append**, **Paste & Match Indentation**.
- **Copy as Styled HTML** and **Copy as Styled RTF** (using the active document's Lexilla highlight
  spans).

### 12. Read-Only Hex Dump & Transparent `.gz`/`.bz2` Open (`MAC-INSPECT-1`)
- **Hex Dump Front Document**: opens a new read-only untitled document containing a canonical
  hex+ASCII dump of the active document's encoded bytes (capped at 4 MiB output).
- **Transparent `.gz` / `.bz2` Open**: gated by `transparentCompressedFiles` (default `true`);
  decompresses `.gz` (`flate2`) and `.bz2` (`bzip2`) streams with a strict 64 MiB decompressed cap
  (`T1` zip-bomb defense) and opens the buffer **read-only** so a plain Save never silently overwrites
  a compressed archive with uncompressed bytes.

### 13. Ergonomic Defaults & Navigation (`MAC-ERG-1`)
- **`autoWrapLongLines`** (`UserDefaults`, default `true`): enables soft wrap for an opened non-large
  buffer when any line exceeds 8,192 bytes, without mutating Notepad++'s global wrap preference.
- **`honorEditorConfigIndent`** (`UserDefaults`, default `false`): reads nearest `.editorconfig`
  `indent_style` and `indent_size`/`tab_width` for display/editing only; NEVER mutates EOL or
  encoding on save (`ENC-EOL-1`).
- **Open Counterpart**: switches to or opens a sibling counterpart file (`.h`/`.hpp` ↔ `.c`/`.cpp`/`.m`/`.mm`,
  `foo.ts` ↔ `foo.test.ts`/`.spec.ts`, `foo.rs` ↔ `foo_test.rs`).

## Testing & Verification Contract

- Follow the `cccc` rule: measure every new/changed Rust file with `cccc --no-cache --min 0` and
  write unit tests only for functions with cognitive complexity `> 5` or containing regular
  expressions.
- Run `./init.sh --app --advisories`, `mneves-prune-tests`, `code-review`, `mneves-security`, and
  independent cross-model `mneves-verify`.
