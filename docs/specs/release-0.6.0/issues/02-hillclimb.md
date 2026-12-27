# 02 — Hill-climb round 2

Status: open
Type: perf
Owner: main session; one executor per hypothesis
Blocked by: 01

Playbook: cursor/plugins `pstack/skills/poteto-mode/playbooks/hillclimb.md`.
- one metric per climb;
- a frozen harness;
- median of N;
- one change per iteration;
- keep or revert;
- one commit per accepted fix;
- `decision.tsv` outside the tree, at `…/v060-evidence/decision.tsv`, with columns id,
  hypothesis, change, before, after, delta, tests, verdict and note.

## Climbs, targets and stop predicates (fixed before the baseline)

| Climb | Metric (primary) | Target | Guard metrics |
| --- | --- | --- | --- |
| C1 typing | `large-type` `dispatch_us` p50 and `instructions_m`/key | p95 input-to-present ≤ 16.7 ms; −30 % instructions/key | `source-type`, `log-type` |
| C2 scrolling | `large-scroll` `to_frame_us` p95 | ≤ 8.3 ms (one 120 Hz frame) | footprint |
| C3 launch | `empty` `window_ms` (min of N, wall) + `instructions_to_idle_m` | −15 % instructions to idle | `source` |
| C4 bytes | `Tessera.app` and archive bytes, binary `__TEXT` | −15 % app bytes | launch |
| C5 large-file memory | `large` `footprint_mb` | −25 % | `large-type` |

Stop when a climb meets its target and its guards hold. A climb also stops after at least 5
attempts with 3 consecutive rejections. In that case, record a plateau and the next idea.

A change is kept when its primary median clears both the baseline's range and the A/A noise band
from ticket 01, no guard regresses beyond the band, and the scoped tests pass.

## Hypotheses to test (ordered by the perf mantras: don't do it, do it once, do it less, do it later, do it cheaper)

- **C1. Highlight refresh per edit.** Per keystroke, `highlight.rs` restyles the painted range and
  re-anchors every style key: `clear_highlights_with` plus `highlight_text_key` per key. It could
  diff the runs or only touch changed rows. Also profile the other per-edit subscribers:
  - `matching.rs`
  - `smart_highlight.rs`
  - `edge.rs`
  - `links.rs`
  - `autocomplete.rs`
  - function list
  - highlight patterns and spell check in `tessera_tools.rs`
  - the status bar (`chars_in_range.rs`, `commands/hash.rs`)
  - `commands/sync.rs`
  - `commands/macros.rs`

  `sample` the main thread during `large-type` first, and take the largest frame.
- **C2. Scroll restyle.** The painted range is the visible rows plus one screen above and below.
  On each `ScrollPositionChanged`, test whether a restyle can be skipped while the range is still
  covered.
- **C3. Launch residuals** after P1–P4: `sample` launch to first window.
- **C4. Link graph.** Look for crates linked but unused at run time, such as wasmtime through
  tree-sitter or rustls/aws-lc. Use `cargo tree -e features -i <crate>` for the enabling edge and
  attribute `__TEXT` by crate from an unstripped build before cutting anything. Release
  `lto`/`codegen-units` is its own row and comes last, because it slows every later build.
- **C5. Duplicated text.** The Zed rope and the Lexilla document both hold the text. Measure first;
  this is likely a design change (style without a full mirror), which is in scope if it measures.

## Results

Raw rows: `v060-evidence/hillclimb/decision.tsv`. Every number below is a retired-instruction
count from the headless bench (`crates/lexilla` and `autocomplete` drivers), which the A/A band
shows holds within 0.0–2.2 % under load; wall time is quoted only as context.

| Climb | Attempt | Commit | Change | Before | After | Verdict |
| --- | --- | --- | --- | --- | --- | --- |
| C1 | A + A' | `2e057dd3`, `2644ebc2` | Lexilla's mirror uses Scintilla's `SplitVector` and `Partitioning`; brace match reads bytes without moving the gap | 11.17 M instr per mid-document edit and restyle, 50 MiB C file | 0.60 M | keep, −94.6 % |
| C1 | B, B2, B3 | `7454e38b`, `39cc36da` | Word completion: `memchr2` word jumps, a word already met is skipped before it is allocated, a 256-entry stop table | 2777 M instr per completion call | 271 M, same 60 results | keep, −90.2 % |
| C1 | C | `004736a0` | Completion copies the rope into one preallocated `String` | — | — | kept on review (Codex: correct, 0.9); not yet measured end to end |
| C2–C4 | — | — | — | — | — | not attempted in this round |
| C5 | — | — | — | — | — | deferred: styling without a full mirror is a design change |

C1's typing target (p95 input-to-present ≤ 16.7 ms, −30 % instructions per key) is judged by
`lag.py` on `large-type`, which needs an unlocked screen. Until that run, only the headless
instruction counts above are measured, and the target is not claimed as met.
