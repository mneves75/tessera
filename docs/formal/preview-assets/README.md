# Agents Notes preview assets

[PreviewAssets.tla](PreviewAssets.tla) follows one key in the
[asset planner](../../../crates/agentnotes/src/preview/assets.rs). Inline and
display formulas occupy separate maps. Formula identity includes ink and
pixel size. Image identity uses only the source path, so its style is constant
in this model.

| Event | Effect | Invariant |
| --- | --- | --- |
| `Scan` | A parsed note or style change advances the batch. Keep a live matching entry, schedule a missing entry, and retire entries absent from the note. | `LiveOnly`, `ExactWork` |
| `Deliver` | Only a pending entry with the issuing batch accepts a result. Success makes it ready and failure makes it unavailable. | `CurrentResult`, `ConsumeOnce` |
| Repaint | An unchanged revision and style return an empty job list. The model stutters. | No new ticket |

Run `docs/formal/check.sh docs/formal/preview-assets`. The positive configuration
allows four scans, two inks, two sizes, removal and reinsertion, and repeated
delivery of any issued ticket. The four negative controls each remove one rule.

* Without `MatchSize`, zoom can reuse the wrong raster.
* Without `RetireMissing`, a deleted key stays live.
* Without `CheckOwner`, a late response can replace a newer request.
* Without `CheckPending`, a second response can replace a completed result.

The model covers ownership and scheduling decisions for one key. It does not
model worker fairness, raster quality, batch counter wraparound, GPUI layout or
memory use. Generated Rust tests also exercise repeated formulas and notes
larger than the renderer's 256-entry cache.
