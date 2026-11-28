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

(filled in per climb; the final numbers also go to `docs/specs/perf-hillclimb/spec.md`)
