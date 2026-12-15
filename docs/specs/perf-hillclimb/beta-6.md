# Beta 6 performance and stability

Measured December 13–14, 2026 on Apple silicon. The comparison starts at
`f69c61db` and isolates changes by workload. Times below are medians. Repeated
pairs alternate execution order. Ranges are observed extrema, not confidence
intervals. The application is native. Its browser surface is exported HTML.

## Opening and interacting with files

The first release probes compared the baseline with the document loading and
dependency changes. Later selection, diff and RPC changes have separate
measurements below. Build the probe only for testing. The shipping build omits it.

| Workload | Before | After | Interpretation |
| --- | ---: | ---: | --- |
| 50 MiB C file, time to idle | 2,161 ms (2,095–2,205) | 1,616 ms (1,503–1,821) | 25% less time |
| C file peak footprint | 614 MiB | 555 MiB | 59 MiB saved |
| 50 MiB log, time to idle | 2,196 ms | 1,653 ms | 25% less time |
| Log peak footprint | 613 MiB | 558 MiB | 55 MiB saved |
| Typing in large C file, p95 dispatch | 2,871 µs | 2,336 µs | 19% faster |
| Same typing, p95 input to frame | 34.33 ms | 33.99 ms | Ranges overlap |
| Line scroll, million instructions per event | 145.93 | 100.08 | 31% less work |
| Large C file, idle wakeups per second | 2.8 | 5.0 | Regression |

The startup run covered 60 warm launches. Small files and empty windows showed
no reliable overall win. Idle internet sockets stayed at zero. Three more pairs
with a 20 s idle interval confirmed higher wakeups (2.25 to 4.30 per second).
Idle CPU time stayed at 0.69 ms/s. [Beta 7](beta-7.md) traces the extra wakes to idle I/O workers.

The five-round lag run recorded 9,500 events without missing frames. The window
was inactive and the display delivered roughly 30 frames/s. A deliberate 3 ms
delay moved median dispatch by 2.97 ms. Line scroll p95 drawing went from
3.19 to 3.82 ms, then from 1.73 to 1.50 ms over eight pairs starting in the
opposite order. Only the instruction reduction repeated (147.22 to 100.00 M).
These measurements do not establish a consistent improvement in visible frame time.

## Isolated costs

- Loading now reuses LF text, compacts CRLF in place and borrows unchanged
  output for encoding. In five pairs of round-trip workloads, the 50 MiB C
  case fell from 79,976 µs (77,284–89,910) to 11,659 µs (9,898–13,151).
  Peak resident bytes fell from 231,358,464 to 160,055,296. The mixed case
  with 37,450 exceptional endings rose from 873 to 942 µs with overlap.
- Desktop and iOS share ordered updates of line-ending exceptions. A synthetic
  batch of 10,000 insertions across 10,000 exceptions took 139.1 ms versus
  0.111 ms in seven pairs. This measures metadata updates only. Shared UTF-8
  diffing compares 512-byte blocks, then refines the boundary. A middle edit
  in 8 MiB fell from 12.67 to 0.38 ms. The 54-byte case stayed near 43 ns.
- Save detection reads the initial language marker from the rope. Tools copy
  only the requested range. In seven optimized pairs with the pinned Zed rope,
  detecting a marker in 50 MiB avoided about 22 ms of materialization and
  reading a 256-byte selection avoided about 45 ms. Both new medians were
  under 1 µs, close to timer resolution. Scanning 1 MiB of leading spaces
  still costs about 0.8 ms. These timings exclude editor dispatch and disk I/O.
- Agents Notes retains live preview entries until a document or style change.
  The planner benchmark used 1,000 paragraphs, 700 formulas and 10 image
  keys over ten pairs. Repaint skips the 164 µs scan. Edit planning fell from
  164 to 77 µs. Theme changes fell from 139 to 84 µs. Rasterization, I/O and
  drawing are separate. See [asset ownership](../../formal/preview-assets/README.md).
- In five pairs of 80 synthetic Swift edits, single-pass encoding statistics
  reduced 5.15 MB UTF-8 work from 663 to 12 ms and 3.2 MB Windows-1252 work
  from 570 to 5.9 ms. ASCII and UTF-16 ranges overlapped. These are host
  measurements, separate from simulator UI tests.

## Transfer and layout

Seven paired requests to the opt-in [ACP registry](https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json)
produced identical decoded hashes and 47 entries. Gzip reduced the body from
79,039 to 12,135 bytes and request plus response including HTTP headers from
80,251 to 13,328 bytes (83%). Time went from 222 to 216 ms with overlap.
The 4 MiB limits apply to both compressed and decoded content. This comparison
excludes TLS, transport framing, external agent sessions and downloads. It cannot
establish a reduction across all application traffic.

Chrome 159 ran with cache disabled, 400 ms latency, 50,000 B/s down and
20,000 B/s up at 390 and 1,280 by 840 pixels in both color schemes.
The local export with eight embedded images had zero cumulative layout shift
(CLS) before and after. Tab through five stops, Enter and pointer input caused
no observed shift. A separate loopback fixture delayed three image responses
to isolate late sizing. Mobile dark CLS fell from 0.169 to zero and desktop
light from 0.107 to zero, eliminating two events in each case. This fixture
changes image delivery for measurement only.

- Known image dimensions reserve space before decoding. Ambiguous orientation
  stays with the browser. The image-heavy export gained 77 bytes on 4.21 MB.
  Direct base64 output reduced generation from 3,387 to 1,483 µs across 26
  pairs after five warmups. Text-only output stayed at 19 µs.
- iOS reserves progress space and uses tabular, width-reserved statistics.
  Toolbar labels adapt to the offered width. At 390 pt the status row formerly
  grew from 26.33 to 58.33 pt. Height stayed stable at 320, 390 and 1,024 pt
  with standard and accessibility text. These are hosting-controller checks.
  Native screens have no browser CLS metric. A complete manual pass through
  every native dialog and third-party file provider remains unverified.

## CI and reproduction

Targeted fetch reduced cold registry downloads from 1,027 archives (186 MB)
to 778 (92 MB). CI skips the multi-gigabyte cache upload for release tags.
The three save-order checks now launch one binary instead of 77 for discovery
(4.20 to 2.25 s, five pairs with overlapping ranges). The same 40 interleavings
run in four independent GPUI contexts, reducing 58.16 s (53.97–59.82) to
14.97 s (14.68–16.34). The pi RPC suite fell from 5.90 to 3.26 s in five
pairs. Completion notifications reduced median child shutdown from 124.82 to
109.35 ms over 31 pairs. No suite-wide or app-wide 100× gain was established.

Use the [pinned environment](../../../AGENTS.md) and distinct target folders
for the baseline and candidate. Keep the display awake, close competing builds,
and reverse the binary order for the second run.

```sh
cargo build --locked --release -p tessera --features perf-probe
python3 -I tools/perf/bench.py --binary base="$BASE" --binary cand="$CAND" --runs 5 --json startup.json
python3 -I tools/perf/lag.py --binary base="$BASE" --binary cand="$CAND" --runs 5 --json lag.json
cargo test --locked --release -p npp_core --test load measure_documents -- --ignored --nocapture
./ios/build_ios.sh --all
./init.sh --app --formal --advisories
```

The isolated timings above used temporary comparison harnesses. The repository
commands reproduce the app probes, document benchmark and correctness checks.
See [formal scope](../../formal/README.md), [historical gaps](../../formal/bug-ledger-post-squash.md)
and [dependency constraints](../../spec/16-upstream-tracking.md).
