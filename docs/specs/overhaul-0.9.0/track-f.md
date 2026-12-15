# Track F: launch and idle (ticket 05)

Harness: `tools/perf/bench.py` on a release binary built with the bench profile
(`CARGO_PROFILE_RELEASE_{LTO=false,CODEGEN_UNITS=16,STRIP=none}`), scenarios `empty` and
`source`, N = 5. Metric: `instructions_to_idle_m`, which the 0.6.0 and 0.8.0 rounds found steady
within 0–2.2 % on a machine at a load average in the hundreds; wall-clock figures from this round
are not used.

## Baseline (v0.8.0, `c6d46704`)

| Scenario | `instructions_to_idle_m` median [range] | `idle_cpu_ms_per_s` | `footprint_mb` |
|---|---|---|---|
| `empty` | 2198.79 [2195.3–2217.9] | 1.08 | 57.92 |
| `source` | 2426.68 [2406.1–2435.1] | 1.20 | 61.05 |

## Profile

`xcrun xctrace record --template 'Time Profiler' --launch` over an empty launch: 327 samples
on the main thread from process start to idle. The largest inclusive costs:

| Where | Samples | Owner |
|---|---|---|
| `gpui::Window::new` (first window) | 55 | Zed, pinned |
| `MacPlatform::set_menus` (Notepad++'s full menu bar) | 27 | GPUI; content is Notepad++'s |
| `themes::load` / `factory_styles` (stylers.model.xml) | 22 | Tessera; Notepad++ format |
| `assets::Assets::get` decompression (`include_flate`) | ≤ 18 | Zed `assets`, pinned |

## Attempts

1. **The menu bar is built twice at launch.** Refuted by measurement: the samples inside
   `set_menus` form one contiguous 27 ms block before the first window is created; `menus::refresh`
   already skips a rebuild when the gathered state is unchanged. No code change.
2. **Skip the embedded fonts and themes Zed decompresses at launch.** Rejected on its ceiling:
   all asset decompression together is at most 5.5 % of launch samples, it happens inside the
   pinned `assets` crate, and the UI font `.ZedSans` is the embedded IBM Plex Sans, so skipping it
   changes what the user sees.

## Verdict

Documented plateau. What remains at launch is GPUI and AppKit work or work Notepad++
compatibility requires.

## No regression (user story 10)

Interleaved `bench.py --runs 5 --scenario empty source`, base v0.8.0 against the integration tree
`7b0bea1b` (the later review fixes do not touch the launch path), both bench-profile builds;
raw numbers in the campaign's working state:

| Scenario | Metric | v0.8.0 | 0.9.0 | Verdict |
|---|---|---|---|---|
| `empty` | `instructions_to_idle_m` | 2197.79 [2187.4–2264.1] | 2189.00 [2182.2–2235.0] | −0.4 %, within noise |
| `empty` | `idle_cpu_ms_per_s` | 1.05 | 0.96 | within noise |
| `empty` | `footprint_mb` | 57.42 | 57.03 | within noise |
| `source` | `instructions_to_idle_m` | 2420.97 [2409.0–2521.7] | 2417.49 [2413.5–2530.3] | −0.1 %, within noise |
| `source` | `footprint_mb` | 60.44 | 60.47 | within noise |

No scenario opened an internet socket.
