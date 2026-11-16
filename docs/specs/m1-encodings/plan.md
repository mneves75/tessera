# M1 plan: encodings and line endings

Written by the planner seat (Fable 5.2) on 2026-11-16, read-only against Zed v1.28.1 (`e8bc16a`).
Verdict: **experiment first** — ticket 1 runs the four seams this design reads but has not run,
before anything depends on them. Normative behavior: [05-encodings.md](../../spec/05-encodings.md).

## Objective and acceptance

Notepad++ parity for load, save, reload and conversions. Done when the 16 E2 fixtures (tracked
under `crates/npp_core/tests/fixtures/e2/`) save byte-exact through Zed's real loader, each of the
46 code pages round-trips, malformed and 200 MB input pass, `./init.sh --app` is green, and each
flow is checked live.

## Spine

Zed's rope stays UTF-8 with LF only (`text/src/text.rs:1947` normalizes every edit, so no loader
patch can keep a CR). Notepad++'s identity of a document (UniMode, code page, EOL mode, per-break
exceptions) lives in a Tessera registry per buffer. `npp_core` owns the pure
`bytes -> (text, format)` and `(text, format) -> bytes`; `TesseraFs` calls them at its doors.
Zed's `buffer.encoding` is always UTF-8.

Zed citations are under `~/.cargo/git/checkouts/zed-a70e2ad075855582/e8bc16a/crates/<crate>/src/`.

## Decisions

Every chosen approach vendors 0 lines of Zed; its upgrade risk is a seam moving at a weekly bump,
caught by ticket 1's probes, which stay as bump canaries.

| Gap | Chosen | Strongest rejected |
|---|---|---|
| Detection bypass, NUL, binary | `open_sync` returns `EF BB BF` + the decoded UTF-8. `for_bom` (`file_content.rs:46`) skips the binary and UTF-16 gate (`worktree.rs:7284-7288`), the ESC bail (`7371`) and chardetng; reload passes the same gate (`buffer.rs:1711`). Saves no longer pass `Fs` (ADR 0018); the BOM matters only on the way in. Two transient copies per save. NUL shows as a control picture (`invisibles.rs:51`). | Vendored `file_content` (1,072 lines): streaming saves, but saves lose the tag, so an unclaimed save cannot be refused. Fallback. |
| CR-only, lone CR, mixed | EOL mode = first break (ENC-EOL-1). Breaks that differ from the majority ending are held as anchors. A save encodes its buffer's text in the format the registry has for it when the save starts (ADR 0018); the registry keeps the last 8 snapshots for adoption and dirty state. CRLF added by Zed (`.editorconfig`, `buffer_store.rs:1924-1943`) is collapsed first. | `LineEnding::Mac` in vendored `text`: matched in 18 crates; text + language + worktree + project is 175,327 lines, with no per-line state gained. |
| Code pages | Own tables. encoding_rs has no DOS pages, 28591 or 28599 (WHATWG folds them into 1252/1254), and writes unmappables as `&#N;` (`encoding_rs lib.rs:452`), not best fit plus default (ENC-CP-1). | encoding_rs where it overlaps: two engines, two behaviors. |
| Save identity | Done the fallback way ([ADR 0018](../../adr/0018-vendored-project-save-identity.md), Codex m1f): vendored `project` with a `BufferWriter` global that `save_local_buffer` calls with the buffer in place of `write_file` (`buffer_store.rs:389-455`); Tessera's writer takes the text and format in the turn Zed takes the version (`402-406`). The writer result carries a guard through Zed adoption; each load/save id releases only itself, and pending loads block owner saves. Raw Fs mutations are confined to Tessera state and system temp (ADR 0018 caller audit). The Save As panel (`use_system_path_prompts` off; `workspace.rs:3439`, `3481`, `3528-3534`) only refuses a file another tab has open; the path is adopted on `FileHandleChanged`. Load still binds path to document (M2 ticket `docs/specs/m2-lifecycle/issues/01-read-side-save-identity.md`). | The earlier tags (UTF-8 BOM for own saves, UTF-16LE for a Save As claim) were removed: a held write could still be encoded from another document. |
| Conversions dirty | Dirty is structural (`text.rs:2841-2856`); `set_line_ending`/`set_encoding` never dirty. A marker transaction replaces one non-break character with itself. EOL conversions follow undo and redo; encoding conversions forget the transaction and empty undo (ENC-MENU-1). ENC-EX-6: an empty or all-break document cannot be dirtied; explicit Save still writes (`pane.rs:2309`). | Vendored `language` (28,571 lines) with a flag in `is_dirty`. Fallback if ticket 1 fails. |
| "new N" | Lowest free number (`Buffer.cpp:1747`), pure. `MultiBuffer::set_title` (`multi_buffer.rs:2257`) outranks the file name (`2199`) and cannot be cleared, so Tessera re-sets it on `FileHandleChanged`. | A fake `language::File`: `can_save` would skip Save As. |
| Read-only | `Buffer::set_capability` (`buffer.rs:1645`); unwritable files already open read-only (`buffer_store.rs:706`). | Editor-level `set_read_only`: per view, not per document. |

Rules that follow:

- **Read doors.** `open_sync` serves only text reads (`worktree.rs:7278`, `project_search.rs:838`)
  and always decodes. `load_bytes` also serves images (`worktree.rs:1673`, `image_store.rs:203`):
  it decodes only a path with a live claim, with that code page (ENC-RELOAD-1).
- **Adoption.** `Reloaded` is emitted on both branches (`buffer.rs:1756`, `1767`), so a format is
  adopted only when the buffer text equals the decoded text.
- **Zed's selectors go.** `encoding_selector` and `line_ending_selector` are removed from
  `crates/tessera/src/main.rs`; Tessera's status items replace them.

## Sourcing (no new third-party crate)

- **uchardet**: Notepad++'s copy from `archive/swift/Sources/NppCore/upstream/uchardet`, compiled
  by `cc` (1.4.3, already locked) in a new `crates/uchardet`. Needs ADR 0014 (ADR 0011 admits C++
  only by ADR). Rejected: a Rust port (~6,900 lines to re-verify); `chardetng` (locked, different
  answers).
- **Tables**: `tools/gen_codepages.py [--check]`, ported from
  `archive/swift/tools/gen-codepages.swift` with the same pinned sources and SHA-256s, emitting one
  binary table for `include_bytes!`.
- **Utf8_16, EncodingMapper, WcharMbcs, IsTextUnicode**: Rust ports in `npp_core`, with the
  archived tests ported.

## Tickets

`T` = `rustup run 1.98.1 cargo test`. Each named test fails before its change. Tickets 2–4 are pure
and run beside ticket 1; tickets 5–9 wait for it.

1. **Seam probes** (`crates/tessera/src/seams.rs`, kept as bump canaries); a failing probe selects
   its fallback before ticket 5. `T -p tessera seams`: `bom_prefixed_text_bypasses_detection` (NUL,
   ESC, a PNG header; open and reload), `noop_replace_dirties_undo_cleans`,
   `path_prompts_reach_tessera`, `set_title_names_the_tab`.
2. **Unicode modes and EOL model** (`crates/npp_core/src/doc.rs`, fixtures
   `crates/npp_core/tests/fixtures/e2/`): `e2_unicode_fixtures_round_trip`,
   `majority_ending_bounds_exceptions`.
3. **Code pages** (`crates/npp_core/src/codepage/`, generator): `every_code_page_round_trips`,
   `tables_match_archive`, `unknown_code_page_is_an_error`; `python3 -I tools/gen_codepages.py --check`.
4. **Detection** (`crates/uchardet`, ADR 0014, ledger rows): `uchardet_matches_archive_corpus`,
   `load_order_follows_enc_load_1` (default code page injected, never this Mac's locale),
   `e2_all_16_round_trip`, the ENC-EX-1 and ENC-EX-5 fixtures, `random_bytes_round_trip_without_panic`.
5. **Wire load, save, reload, status bar** (`fs.rs`, new `documents.rs`, `main.rs`):
   `e2_fixtures_byte_exact_through_project`, `mixed_file_keeps_untouched_endings_after_edit`,
   `save_racing_an_edit_writes_the_text_it_took`, `reload_keeps_code_page`,
   `fs_writes_raw_only_where_no_document_is_open`, `image_bytes_are_not_transcoded`,
   `editorconfig_crlf_changes_no_byte`.
6. **Save As and "new N"**: `save_as_keeps_format_between_identical_twins`,
   `untitled_reuses_lowest_free_number` (npp_core), `tab_shows_file_name_after_save_as`.
7. **EOL conversion**: `to_mac_saves_cr_and_dirties`, `undo_restores_ending_and_clean`; replaces
   `mac_cr_conversion_stays_missing_until_m1`; coverage regenerated.
8. **Encoding menu** (ENC-MENU-1, 46 character sets, MAC-SAVE-1):
   `convert_dirties_and_empties_undo`, `character_set_reloads_with_code_page`, `lossy_save_warns`.
9. **Read-only**: `toggle_blocks_edits_and_restores`, `unwritable_file_opens_read_only`.
10. **Scale and exit**: a 200 MB fixture byte-exact with peak memory recorded, the fuzz target
    ported from `archive/swift/tools/fuzz`, `./init.sh --app`, a live pass per flow.

## Red-team (six months on)

1. **A weekly bump moves a seam** (Zed reworks `file_content` or save routing): every document
   misdetected or every save refused. Experiment: run ticket 1's probes against `v1.29.1-pre`.
2. **Registry and buffer drift** (a save flow skipping the prompt callback, edits racing a save of
   a mixed file): a spurious "Failed to save" — the refusal is what prevents silent normalization.
   Experiment: random edit/undo/save interleavings against a pure model in ticket 5.
3. **Tables exact against themselves, wrong against Notepad++** (first real cp932 or best-fit
   save): silent byte changes. Experiment: a Windows oracle dump; none exists, so ENC-CP-1 rows
   stay reported unverified.

## Decisions taken (main session, 2026-11-16)

- Undoable conversions: chapter 05 wins. Only EOL conversion is undoable; Convert to an encoding
  empties undo (ENC-MENU-1). The roadmap's M1 line is corrected to say so.
- Fixture 09 (`61 00 62 0A`): assert bytes only; the ported statistics test decides its mode.
- No Windows oracle: M1 exits with those ENC-CP-1 rows reported unverified.
- ENC-EX-6 accepted and documented in chapter 05.
- Save memory at 200 MB: measured in ticket 10; the `file_content` fallback only on evidence.

## Ticket 1 results (seam probes, df10a81)

These are the results as found. The BOM and UTF-16LE tags and the Save As claim they describe
were replaced by ADR 0018 (each save carries its buffer); the probes now named
`bom_prefixed_text_bypasses_detection` and `path_prompts_reach_tessera` check only the way in and
the panel, and `hooked_save_matches_write_file` checks the writer.

- `bom_tagged_text_bypasses_detection`: confirmed. A BOM-led read opens NUL, ESC and a PNG-like
  prefix as UTF-8 text with `has_bom`; reload through `load_bytes` matches; the save reaches
  `Fs::write` with the BOM. Without the BOM the same bytes are refused as binary.
- `noop_replace_dirties_undo_cleans`: confirmed, with a limit. `forget_transaction` removes the
  marker from undo but does not empty undo; a marker that overlaps an earlier edit leaves that
  edit's undo a no-op. Ticket 8 must find (and probe first) a way to empty undo, and the marker
  must never overlap an earlier transaction's range.
- `path_prompts_reach_tessera`: confirmed, with limits. The callback runs inside Zed's pane
  update, so it must defer reading the active item to the next turn. Save As writes through
  `Fs::save` without the BOM tag, so "a tagged write without a claim is refused" does not cover
  it: Save As is identified by the path claimed in the callback, and an unclaimed untagged
  `Fs::save` of a document is refused. Symlinked paths reach `Fs::save` unresolved.
  Ticket 6: Tessera now tags untitled buffers too (`has_bom`), so every Save As arrives at
  `Fs::write` tagged and is written by the document that claimed its path; the probe records that.
- `set_title_names_the_tab`: refuted in part. The tab shows the file name after Save As without a
  re-set; `title()` and the suggested file name keep "new 1", so the re-set on
  `FileHandleChanged` stays, for `title()` readers.

## Tickets 2-3 results and decisions (main session, 2026-11-16)

- Exceptions are the breaks that differ from the EOL mode (the first break), so an inserted line
  break takes the EOL mode as in Notepad++; a CR LF split by the 131,076-byte block boundary is
  read as Notepad++ reads it.
- Ticket 4 gives `doc::decode` a way to be told "UTF-8" (uchardet's answer, ENC-EX-5).
- Ticket 5: a file whose bytes Rust text cannot hold (invalid UTF-8 after a BOM or after the first
  block, malformed UTF-16) opens read-only with its reason in the status bar, and its save is
  refused; it is never rewritten silently. Notepad++ opens and rewrites such files; this is a
  documented exception (ENC-EX-7, data safety) in chapter 05.
- `doc.rs` keeps the Utf8_16 notice and credits Wine's statistics test (LGPL 2.1+), each with a
  portability-ledger row.

## Ticket 4 decision (main session, 2026-11-16)

Notepad++'s order can pick a code page that cannot hold the bytes (uchardet says gb18030, mapped to
936, `EncodingMapper.cpp:65`; or an ISO-8859 page with unassigned bytes), and Notepad++ then
rewrites them on save (`Buffer.cpp:2296`). `load` keeps Notepad++'s choice and reports whether
the decode is lossless (re-encoding gives back the input bytes). Ticket 5 opens a lossy document
read-only with its reason, as ENC-EX-7 does; the user can pick a character set from the Encoding
menu to reload it (ENC-RELOAD-1).

## Tickets 5-8 results and open items (main session, 2026-11-16)

- Zed itself loses an edit typed while it reloads a changed file: `Buffer::reload_impl`
  (`language/src/buffer.rs:1685-1774`) checks the buffer version only around its diff (:1740),
  then `did_reload` (:1777) marks the buffer clean, and `buffer_store.rs:812-830` adds no check.
  The typed text is replaced and the tab reads as saved. It was data loss in 0.3.0 too. Fixed by
  M2's vendored `language` (ADR 0016), merged into M1 at 477fad3; the probe is now
  `reload_in_flight_keeps_typed_edit`.
- MAC-SAVE-1 is partial: Save asks Save Anyway / Save as UTF-8 / Cancel; Save All and the close
  question refuse a lossy save instead of asking; `warnOnLossySave` is not built (M7).
- Undo of an EOL conversion restores the EOL mode, where Notepad++ keeps the new one (ENC-EX-8).
- Save As started from a pane that is not the active one (Save All, Close All with two views) is
  untested. Since ADR 0018 nothing is claimed at the panel: the save carries its buffer, so this
  case is no longer a refusal risk, only an untested path.
