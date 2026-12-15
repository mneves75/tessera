# 01 — Lexing a far window must not block the main thread

Status: resolved
Type: performance
Owner: M4 executor
Blocked by: ticket 4 of the M4 plan (finish it first)

## Problem

`Lexed::runs` styles everything from the styled mark to the window's end on the main thread
(STYLE-PAINT-3). Measured optimised on a 1,000,000-line, 52 MB C++ file
(`million_lines_first_paint_at_the_end`, 2026-11-17, two runs):

- a first paint at the end of the file: 1.09 s and 1.21 s;
- an edit at the top, then a second pane at the end restyling: 1.04 s and 1.12 s;
- an edit at the top and its own screen: 2.7 ms and 2.9 ms.

Both far cases are ten times the ~100 ms the review set as the limit (Codex review of
5dba910..e227e4e).

## Done when

- A red test first: a far paint on the 52 MB file returns to the main thread within 100 ms
  (optimised), and the far window is coloured once the lexing finishes.
- The lexing runs off the main thread, or is bounded with the window painted from where styling
  reached, and the choice is recorded in STYLE-PAINT-3 with Scintilla's behaviour beside it.
- `colours_follow_edit_and_scroll` and `split_panes_both_coloured` still pass; no stale run is
  painted after an edit lands during a background lex.

## Comments

- 2026-11-17, M4 executor: resolved by bounding, after Scintilla's `SC_IDLESTYLING_ALL`, which
  Notepad++ sets (`ScintillaEditView.cpp:396`): 1 MiB per paint, continued on later turns.
  `far_scroll_styles_in_bounded_steps` was red (3.66 MB styled in one turn) and is green; one
  step measures 18.7 and 20.1 ms optimised. Off-thread lexing was rejected: `lexilla::Document`
  is not `Send`, and a background lex races edits. STYLE-PAINT-3 records it.
