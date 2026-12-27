# Beta 12 measurements

Beta 12 (`1a9d99f3`, whose shared crates are the release's) against beta 11 (`b8c13219`), on an Apple silicon Mac.

## Matching and links

| Input | Beta 11 | Beta 12 | Change |
| --- | ---: | ---: | ---: |
| Match a brace 1 MiB ahead | 26.90 ms | 2.25 ms | 12.0× faster |
| Match a brace 1 MiB back | 26.71 ms | 2.15 ms | 12.4× faster |
| Match a brace 6 bytes away | 160 ns | 74 ns | 2.2× faster |
| Match a tag 1 MiB away | 2.93 ms | 1.71 ms | 1.7× faster |
| Match a tag close by | 294 ns | 432 ns | 1.5× slower |
| Links: 16,384 unclosed `[[`, then one `]]` (64 KiB) | 288.08 ms | 0.27 ms | 1,048× faster |
| Links: 16,384 unclosed `[[` and no `]]` (64 KiB) | 15 µs | 279 µs | 18× slower |
| Links: an ordinary note with 2,000 links | 348 µs | 319 µs | 1.1× faster |

Both versions were built from their own commit and gave the same answer on every input. Each time is
the least of up to 25 rounds that alternate between the two, so other load falls on both. Text and
styles were read from memory. The app reads them from the C++ lexer, one call for each byte in beta 11.

The two slower cases cost 138 ns and 0.26 ms. Beta 11 stopped early when a note held no `]]` at all,
but one `]]` at the end made the time grow with the square of the length.

## Typing and scrolling lag

From an input to the frame that shows it, on an Apple M4 Mac mini with 16 GB and a 60 Hz display, where one
frame is 16.7 ms.

| Input | Median | 95th percentile | 99th percentile | Slowest |
| --- | ---: | ---: | ---: | ---: |
| Typing in a 256 KiB C file | 16.5 ms | 19.9 ms | 22.3 ms | 34.5 ms |
| Typing in a 50 MiB C file | 16.6 ms | 17.3 ms | 56.6 ms | 99.4 ms |
| Typing at the end of a 50 MiB log | 16.6 ms | 17.2 ms | 23.6 ms | 28.5 ms |
| Scrolling a 50 MiB C file by lines | 16.6 ms | 17.4 ms | 18.6 ms | 28.0 ms |
| Scrolling a 50 MiB C file by pages | 16.5 ms | 17.3 ms | 17.8 ms | 17.8 ms |

Each number is the median of five launches of a `perf-probe` build of `b00e45a6`, whose app code is the
release's. A launch types 200 characters or scrolls 300 lines and 50 pages. Every step drew a frame. Only
beta 12 was measured, so this says how fast it is, not whether it is faster than beta 11.

## Layout shifts

Each row is a view that moved text or a list after it was drawn, why, and what holds it now.

| Where | Cause | Fix |
| --- | --- | --- |
| Tessera for iOS, editor | The status, error, lossy-file and Find banners were rows above the text | They float over it. The lossy-file and error banners reserve space at the top. While you edit, the text moves only if a banner would cover the cursor |
| Agents Notes for iOS, editor | The secrets banner was a row above the text and appeared while you typed | It floats, and reserves space the same way |
| Tessera for iOS, Find bar | The counter, the List button, the spinner and the error row came and went | Their widths are reserved, and the spinner covers a hidden label |
| Agents Notes for iOS, note list | An "indexing" row was inserted above the notes and then removed | Progress and a failed load are drawn over the empty list |
| Tessera for iOS, document inspector | A "Finishing previous operation…" row pushed the operations down | A spinner in the section header, which always has its place |
| Tessera for iOS, Done button | The label was replaced by a spinner of another width | The label stays, hidden, under the spinner |

The iOS apps have no browser to report a shift score, so these were checked on simulator screenshots in
light and dark, at the default and the largest accessibility text sizes. The lossy-file and error
banners, the "Opening…" card and the failed-load states were not seen on screen. Beta 11 measured the
notes app's exported pages at a layout shift of 0, and beta 12 does not change them.

## Menu sweep

`tools/sweep/sweep.py` went through all 480 menu commands of the release's `Tessera.app` (build 51), on an Apple M4
Mac mini in Portuguese. No command failed.

| Result | Commands |
| --- | ---: |
| Passed | 451 |
| Shown disabled, as required | 2 |
| Excluded: they open another program, print, trash a file, use the network or quit Tessera (a round trip covers that) | 23 |
| Ran, with no result the sweep can see | 4 |
| Failed | 0 |

The three round trips (saving on close, encoding and exit) passed too. The full run took 34 minutes and
reported six failures, all in the sweep itself. Five toggles were read before the app had built its
accessibility tree, and passed when run again after a fix. The sixth, Validate shortcuts.xml, was expected to
open a dialog, but it says nothing on success. It is now one of the four with no visible result.

The sweep also found a gap it does not test: when the Keychain refused the signing key, Validate shortcuts.xml
validated nothing and only the log said so. Beta 13 tells the user.

## Continuous integration

| Run | Result | Time |
| --- | --- | --- |
| Beta 11 on `main` ([49812737476](https://github.com/mneves75/tessera/actions/runs/49812737476)) | Failed: a cache restore hung | 47 min |
| Beta 10 on `main` ([49732836064](https://github.com/mneves75/tessera/actions/runs/49732836064)) | Passed, without the apps' tests | 9 min |
| Beta 12, whole run ([50986974548](https://github.com/mneves75/tessera/actions/runs/50986974548)) | Passed, with the apps' tests | 28 min |
| Its longest job, both apps' tests | Passed | 25 min |

CI is not faster than beta 10's. It compiles Zed 1.33 without a cache on a branch, and it now runs about
1,300 tests that it did not run before. What improved is the worst case: every job and every cache
restore has a time limit, so the 47-minute hang cannot repeat.

## Not measured

- Typing and scrolling lag against beta 11.
- `tools/perf/bench.py` asks for a quiet machine. This one had a load average above 400.
