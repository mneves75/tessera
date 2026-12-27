# A4 correction: the status bar fits at 400 pt for any value (2026-11-11)

> Moved from `archive/swift/docs/specs/ui-chrome/` in 0.6.0, when the archived Swift build was removed.
> The Swift files it names (`Sources/…`, `Tests/…`) are no longer in the repository.

## Finding

Verification round 4 (`.scratch/verify-20261111-r4/verdict.md`, criterion A4): a 400 pt window on
a read-only UTF-16 LE BOM / CR LF file, caret at line 1,000,001, column 1,000,001, draws the
encoding as `UTF-16 LE B…`. MAC-CHROME-3 says nothing is clipped. The current code clips by
design once values pass the 12,000-line fixture, and
`valuesBeyondTheFixtureTruncateTheEncodingNotTheCaret` asserts the clipping.

## Decision

Add two give-way steps after `lockOnly`, in this order:

1. **Short end of line.** The end-of-line field shows `CR LF`, `LF` or `CR` instead of
   `Windows (CR LF)`, `Unix (LF)` or `Macintosh (CR)`. The menu's items keep the full names.
2. **Bare caret.** `Ln 1,000,001, Col 1,000,001` drops its words and shows
   `1,000,001 : 1,000,001`.

VoiceOver labels stay full in every step ("Line …, column …", "End of line: Windows (CR LF)").

Bound: a document's line and column are at most its length. A 10-digit value needs a file of at
least 1 GB per digit position, so the design target is **10-digit line and column** (9,999,999,999),
read-only, with the widest encoding name in `EncodingCatalog` and the widest end-of-line. At that
target the last step must fit whole at 400 pt. Past it (not reachable below a ~10 GB document), the
existing truncation stays as the fallback.

Bound by locale (review of the implementation, 2026-11-11): the caret's digits and grouping follow
the system locale, so the guarantee is **9-digit line and column in every locale** (widest measured:
my_MM, 393 pt). The 10-digit target holds for Western digits grouped in threes (en_US, pt_BR, de_CH:
397 pt; fr_FR: 387 pt). It does not hold for Indian grouping (`9,99,99,99,999`: en_IN, hi_IN, bn_BD,
mr_IN, 404 pt) or Burmese digits (my_MM, 416 pt); those fall back to truncation from 10 digits.

Rejected: (a) raising the window's minimum width (no fixed minimum holds for every value, and a
window growing as the caret moves is worse); (b) a dynamic minimum width (the same problem); (c)
shortening the encoding name (Notepad++'s names are the user's vocabulary and the menu's titles).

## Acceptance

- `StatusLayout` gains the two cases after `lockOnly`, in that order. `fields(for:)`,
  `requiredWidth` and `choose` honour them, and `StatusMeasure` measures the short and bare forms.
  `choose` still picks the first set that fits.
- New tests in `Tests/TesseraAppTests/StatusBarTests.swift`, each failing before the change:
  - the give-way order includes the two new cases last;
  - the round-4 values (line and column 1,000,001, UTF-16 LE BOM, CR LF, read-only) render whole
    at 400 pt, with both 12 pt insets and no compressed field (same ink method as
    `renderedBarAt400DrawsTheWidestValuesWhole`);
  - the 10-digit target with the widest catalog encoding name renders whole at 400 pt (en_US);
  - the 9-digit target fits the last set at 400 pt in en_US, pt_BR, en_IN, de_CH, fr_FR, ar_EG and
    my_MM, and the 10-digit target in pt_BR, de_CH and fr_FR (measurement only);
  - VoiceOver labels are unchanged in the two new steps.
- `valuesBeyondTheFixtureTruncateTheEncodingNotTheCaret` moves past the 10-digit target (for
  example, 13-digit values) and keeps asserting that the encoding truncates rather than running
  past the window.
- MAC-CHROME-3 in `docs/spec/12-macos-integration.md` states the two steps, the bound and the
  fallback.
- `swift test` passes in full; the `status-*` snapshots are regenerated only if they change, and
  inspected in both appearances.
