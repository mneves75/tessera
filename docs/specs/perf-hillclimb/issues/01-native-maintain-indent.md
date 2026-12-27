# 01 — Notepad++'s advanced indentation, native; Zed's grammars out

Status: resolved
Type: feature (performance)
Owner: unassigned

## Why

Zed's tree-sitter grammars are attached to every document in the 12 languages `zed_language`
maps (`crates/tessera/src/highlight.rs`). They parse the whole buffer. Measured interleaved on the
50 MiB C file (`spec.md`, P2+P3), grammars on cost 8.8 s of CPU to idle and 2.44 GB peak
footprint; grammars off, 0.84 s and 0.58 GB. Lexilla styles only what is visible.

The only Tessera behavior that reads the grammars is `MaintainIndent="2"` (advanced), mapped to
Zed's `AutoIndentMode::SyntaxAware`:

- Colouring is Lexilla's (ADR 0017).
- Folding is by indentation (`display_map.rs` `crease_for_buffer_row`).
- Brace matching is `crates/tessera/src/matching.rs`.
- Comments are `commands/comment.rs`.
- The Function List is Notepad++'s own.
- Zed's autoclose and bracket highlighting are replaced or patched off.

A search of `crates/tessera/src` found no other reader. The base keymap binds no syntax-node,
enclosing-bracket, outline or comment action of Zed's, and the command palette lists only
Tessera's commands. Zed's word movement may read a language's word characters, so check the
`commands/words.rs` tests.

Zed's syntax-aware indent is also not Notepad++'s algorithm, and covers 12 languages where
Notepad++ covers 19. A native port is both faster and closer to Notepad++.

## Behavior to port

Port `Notepad_plus::maintainIndentation(wchar_t ch)` (`PowerEditor/src/Notepad_plus.cpp:3834-4060`
at `v8.9.9`, clone in `.scratch/upstream/npp`) with its helpers:

- `isConditionExprLine` (`:3782-3803`), regex `((else[ \t]+)?if|for|while)[ \t]*[(].*[)][ \t]*|else[ \t]*`;
- `findMachedBracePos` (`:3805-3832`), backward only, byte-wise, no style check;
- the Python colon rule, regex `:[ \t]*(#|$)`, kept only when the style at the match is
  `SCE_P_OPERATOR`.

It runs from `SCN_CHARADDED` (`NppNotification.cpp:202-221`), before auto-insert and auto-completion.
Read the whole function; the points below are the ones easy to get wrong:

1. All three modes share the early return: Enter on a line whose previous line has length 0.
   Check what `getLineLength` counts, with or without EOL, in `ScintillaEditView.h`. Then each mode
   searches back for the previous non-empty line.
2. `getLineIndent` / `setLineIndent` are columns, not bytes: a tab advances to the next tab stop.
   `setLineIndent` writes tabs or spaces from the document's tab settings, the per-language
   `langs.xml` `tabSettings` included. A negative amount, from `indentAmountPrevLine - tabWidth`,
   is clamped (verify in `scintilla/src/Document.cxx` `SetLineIndentation`). Notepad++'s indent size
   is its tab size. Port `ScintillaEditView::setLineIndent`'s caret and selection adjustment too.
3. `prevChar` is the byte just before the EOL that was typed, and `nextChar` the byte at the caret.
   Out of range reads as 0, as `SCI_GETCHARAT` does. Zed's buffer holds every EOL as one `\n`
   whatever the document's EOL format, so compute in buffer coordinates.
4. `{` then Enter with `}` next inserts one more EOL, sets the line after to the previous indent,
   and sets the caret's line to one tab more.
5. The C-like set is `L_C, L_CPP, L_JAVA, L_CS, L_OBJC, L_PHP, L_JS_EMBEDDED, L_JAVASCRIPT, L_JSP,
   L_CSS, L_PERL, L_RUST, L_POWERSHELL, L_JSON, L_JSON5, L_TYPESCRIPT, L_GOLANG, L_SWIFT`.
   `L_PERL, L_RUST, L_POWERSHELL, L_JSON, L_JSON5` skip the condition-line rule. Python has its own
   branch. Every other language, including UDLs, gets the basic behavior in advanced mode.
   External lexers (`L_EXTERNAL`) do not exist in Tessera; say so in the spec chapter.
6. `SCI_SEARCHINTARGET` returns the leftmost match only, and the rule needs that match to end at
   the line end. Run both regexes through `crates/npp_regex`, Notepad++'s own Boost engine and
   already a dependency of `npp_core`, with the flags Notepad++ passes (`SCFIND_REGEXP |
   SCFIND_POSIX`), so the semantics are Notepad++'s by construction. Test e.g. `} else`,
   `if (a) foo();`, `x; if (a)`, `awhile (x)`, and a Python `d = {'a': 1}`.
7. Typed `{`: if any byte from the caret-2 down to the line start is not blank, nothing happens.
   Keep the loop's `i > 0` bound as written. A previous line matching `[ \t]*\{.*` (it contains a
   `{`) adds one tab.
8. Typed `}`: align to the line of the matching `{`, found backward from the byte before the `}`.
   Do nothing when there is none or it is on the same line.
9. Notepad++ computes the indent at the main caret. With several selections, `setLineIndent`
   applies that amount to each selection's line in one undo action (`ScintillaEditView.cpp:3528-3560`).
10. Undo: find out how Notepad++ groups the typed character and the indentation, and match it.

Basic mode (`MaintainIndent="1"`, the default) keeps Zed's `PreserveIndent` mapping. This ticket
does not change it.

## Design

- `crates/npp_core/src/indent.rs`: a pure function from:
  - the mode;
  - the `LangType`;
  - the typed character;
  - the caret byte offset after it;
  - a document view, the `auto_insert::Doc` trait or a sibling;
  - the tab width;
  - a style lookup for Python.

  It returns the edits: a line's new indentation in columns, and the optional extra EOL.
  `npp_core` stays free of Zed and GPUI.
- `crates/tessera`: run it where Tessera already answers `SCN_CHARADDED`, the
  `EditorEvent::InputHandled` subscriptions in `autocomplete.rs`, before auto-insert as Notepad++
  orders them. For Enter, Zed's `editor::actions::Newline` does not emit `InputHandled`. Find the
  path Enter takes, typing and macro playback included (`docs/spec/09-macros-run-tools.md:24`,
  `:286`), and run the function after the newline is in the buffer. Python's style comes from the
  Lexilla styling `highlight.rs` already keeps. Style the line first if it is not styled yet.
- `crates/tessera/src/preferences.rs` `zed_settings`: map `"2"` to `AutoIndentMode::None`, so
  Zed's own indentation never runs on top of Notepad++'s. The port then does all of advanced
  mode itself, including the basic copy-indent for languages outside the C-like set and Python,
  and for UDLs. Keep `"0"` → `None` and `"1"` →
  `PreserveIndent`. Update `docs/spec/02-formats/config.md:184` and `:263`.
- Root `Cargo.toml`: drop `features = ["load-grammars"]` from `languages`. The languages stay
  registered under the same names, so per-language settings keyed by Zed's name (`preferences.rs`
  `zed_settings`) still apply. Zed then strips their configs to name and matcher
  (`grammars::load_config_for_feature`), which also drops Zed's comment continuation on Enter and
  its per-language word characters. Notepad++ has neither; record that in the spec as closer
  parity. Update ADR 0017's "brackets, indentation and outline" wording and the `zed_language` doc
  comment.

## Done when

- The behavior is a normative section in `docs/spec/03-editing.md` (new ID `EDIT-INDENT-1`). Each
  rule cites `Notepad_plus.cpp` lines.
- `npp_core` tests cover every branch above, the regex cases in point 6, CRLF and CR documents,
  tabs against spaces, a negative indent, and `{|}` Enter. Measure with
  `cccc --no-cache --min 0` first, per AGENTS.md; the regexes require tests regardless.
- A `tessera` GPUI test types Enter, `{` and `}` in a C document and Enter after `:` in a Python
  document, with `MaintainIndent="2"`. It checks the text, the caret, and that one undo restores
  what Notepad++'s grouping restores.
- With `MaintainIndent="2"`, Zed's own auto-indent never changes a line (Zed's setting is `None`).
- `./init.sh` passes. `cargo tree -p tessera -e normal` lists no `tree-sitter-c` and no other
  language grammar.
- `python3 -I tools/perf/bench.py --binary <release> --scenario large` matches the grammars-off figures
  above, and the binary-size change is recorded in `docs/specs/perf-hillclimb/spec.md`.

## Comments

## Answer

Done on `perf/hillclimb`. `crates/npp_core/src/indent.rs` ports `maintainIndentation`, and
`crates/tessera/src/autocomplete/indentation.rs` hooks Enter (`editor::actions::Newline`) and typed
braces. Enter runs one pass per inserted line end, as Scintilla's `NewLine` notifies
(`Editor.cxx:3326-3362`). With several selections, `setLineIndent` applies to each selection's line
(`ScintillaEditView.cpp:3528-3580`). A document without a language copies the previous indent. The
normative text is EDIT-INDENT-1 in `docs/spec/03-editing.md`. An independent review found that the
first version planned once per Enter; this is fixed and covered by tests. Benchmarks are in `spec.md`
(P2).
