# Track R — security residuals 12, 28, 38

Branch `overhaul/track-r`, from `c6d46704` (v0.8.0).

## What changed and why

### Residual 12 — decoded-size budget for PNG, JPEG and WebP previews

`crates/agentnotes/src/preview/parse.rs`. `load_vault_image` already refused a GIF whose frames
would decode past 128 MiB. PNG, JPEG and WebP went straight to GPUI, whose
`decode_static_image` (`gpui/src/platform.rs:3363`, Zed v1.28.1) builds a `DynamicImage` from
the decoder and then an RGBA8 copy, with only `image`'s default 512 MiB allocation limit.

The budget is now one constant, `MAX_DECODED_BYTES` (128 MiB, renamed from
`MAX_GIF_DECODED_BYTES`), and three header readers run before anything decodes, each returning
`None` (refused) when its header cannot be read — fail closed, as `gif_decoded_bytes` does:

- `png_decoded_bytes`: the `IHDR` that must follow the signature; width × height × 4, or × 8 at
  16-bit depth (`image` decodes 16-bit PNG to `Rgba16`/`Rgb16` before GPUI's RGBA8 copy).
  Saturating multiplication: PNG dimensions reach 2³¹−1.
- `jpeg_decoded_bytes`: walks marker segments (fill bytes, standalone markers, length < 2
  refused) to the first SOFn (C0–CF except C4/C8/CC); width × height × 4. A scan or EOI before
  any frame header is refused.
- `webp_decoded_bytes`: a simple `VP8 `/`VP8L` file is its bitstream size × 4. A `VP8X` file is
  its canvas × 4 — three canvases when animated, because `image-webp` 0.2.4 `read_image` on an
  animated file decodes the first frame into the output buffer while `read_frame` allocates a
  compositing canvas (`decoder.rs:870`) and the frame buffer, which lies inside the canvas
  (`decoder.rs:780`) — plus the largest `VP8 `/`VP8L` bitstream found top level or inside any
  `ANMF`, because `Vp8Decoder::decode_frame` decodes at the bitstream's own declared size before
  `image-webp` compares that with the canvas. GPUI decodes WebP statically (first frame only),
  so later frames cost nothing at preview time; the brief's "plus frames" is covered by counting
  the per-frame buffers the first-frame decode actually allocates and the largest bitstream.

Refusal goes through the same path the GIF cap uses: `load_vault_image` returns `None`, the
preview shows no image (`preview/view.rs:488`, `:724`). No new dependency: the readers are
hand-written, like the GIF one.

Fixture change: the two confinement tests used `b"\x89PNG\r\n\x1a\nfake"`, which has no `IHDR`
and is now refused as unreadable. They now use a real 2×2 PNG from `tiny_skia` (already a dev
path in this module), so they still test confinement, not header parsing.

### Residual 28 — permission options that share an id

`crates/agent_panel/src/store.rs`. `perm_options` now returns `None` when any two options on the
wire share an `optionId`, checked before unknown kinds are filtered (an unknown-kind option that
shares the reject option's id is just as ambiguous). Then:

- `judge` answers such a request `Decision::Deny` without asking the user (the same arm that
  already refuses generic and action-choice requests), so the run reports it as
  `RunEvent::Decided(id, Deny)` and nothing waits in `asking`;
- `carry_out` gets no option (`perm_options(options)?`) and takes the existing
  "no option fits" branch, `cancel_permission_request`: the agent receives `cancelled`, never the
  shared id.

A request with no options at all keeps its previous behavior (the guard is
`!legacy_options().is_some_and(|o| perm_options(o).is_none())`).

### Residual 38 — `agent_reach` requires real package evidence

`crates/agent_panel/src/sandbox.rs`. After the path-shape match, the folder is granted only when
`is_npm_package(dir, name)`: `safe_save::read_bound_at_most(dir/package.json, 1 MiB)` succeeds —
`O_NOFOLLOW | O_NONBLOCK` open, regular file only, refused past the bound — and its JSON `name`
equals the folder's package name (`<name>` or `@scope/<name>`). The executable resolving inside
the folder holds by construction: the folder is a strict prefix of the canonicalized executable
(`end < names.len()`, now commented). Otherwise the executable alone is granted (the existing
fallback). The folder path itself comes from `fs::canonicalize`, so no ancestor is a link.

Files outside the brief's list, smallest edits:

- `crates/agent_panel/Cargo.toml`: `safe_save.workspace = true`. `safe_save` is a workspace pure
  crate already in agent_panel's graph through `run_workspace`; it is the repo's bounded,
  no-follow reader. `Cargo.lock`: the one added line `"safe_save"` under `agent_panel`'s
  dependencies; no version changes.
- `crates/agent_panel/src/tests.rs` (the existing `agent_reach` test, R9) and
  `crates/agent_panel/tests/run.rs` (the existing KTD6 case table).

## Strongest rejected alternatives

- **R12: let `image` decode with `image::Limits` set to 128 MiB.** That is the decoder the bytes
  meet, but the decode happens inside GPUI (`Image::to_image_data`), which is pinned and never
  edited, and building a second `image` decoder in agentnotes only to probe dimensions would add
  `image` as a direct dependency (it is in `Cargo.lock`, but a new edge) and still not bound
  `image-webp`'s inner-bitstream allocation. Header readers bound exactly what GPUI will allocate,
  before any decoder runs.
- **R12: pass through files whose header the reader cannot parse.** Rejected: a header the reader
  misreads but the decoder accepts would bypass the budget. Fail closed, as the GIF reader does.
- **R28: answer such a request by the position of the option instead of its id.** ACP replies by
  id only; there is no way to tell the agent which of two same-id options was meant.
- **R38: read `package.json` with `std::fs` after an `lstat`.** A link or FIFO swapped in between
  would be followed or hang; `read_bound_at_most` opens no-follow and non-blocking in one step.

## Tests

`cccc --no-cache --min 0` cognitive complexity of the guarded code:

| Code | Cognitive | Test |
|---|---|---|
| `jpeg_decoded_bytes` | 11 | new `a_png_jpeg_or_webp_whose_header_decodes_too_large_is_not_previewed` |
| `webp_decoded_bytes` | 11 | same |
| `png_decoded_bytes` | 4 | same (through `load_vault_image`, 13) |
| `load_vault_image` | 13 | same; plus the two confinement tests with a real PNG |
| `perm_options` / `judge` / `carry_out` | 2 (+1 closure) / 1 / 1 | two new cases in the existing `policy_answers_permission_requests_from_a_sandboxed_agent` table |
| `agent_reach` / `is_npm_package` | 1 (closure) / 0 | new cases in the existing `an_agent_found_on_path_reaches_its_package_or_itself_alone` |

R28 and R38 sit at or below the repo's complexity-5 threshold for *new* tests, but the brief
requires tests for both, so they extend existing test functions instead of adding new ones.

The R12 test covers: a real PNG (still decodes after loading), 4000×3000 PNG/JPEG/VP8L accepted,
100000² PNG, 5000×4000 16-bit PNG, PNG without `IHDR`, 65535² JPEG, JPEG with a scan before any
frame, 16384² VP8L, 16383² lossy VP8, 2²⁴ × 2²⁴ VP8X canvas, a 16×16 VP8X canvas wrapping a 16383²
VP8 bitstream, an animated 16×16 canvas whose `ANMF` frame holds a 16384² VP8L, an animated
3000² canvas (108 MB, accepted) and 3500² (147 MB, refused though one canvas would pass), and a
non-RIFF file. Every crafted file is under 100 bytes and nothing is decoded to refuse it.

The R28 cases: options `go`/allow_once and `go`/reject_once ("Rejeitar"); Perguntar + edit (a
refusal that used to pick the shared id) and Editar + execute (would ask the user). Both expect
`cancelled`, the tool not run, and nothing waiting.

The R38 cases: no `package.json` (the spoofed shape), a `name` naming another package, a scoped
folder whose manifest names the unscoped package, `package.json` as a symlink to a real manifest
(the link target is checked to name its package, so only the link is refused), a manifest past
the 1 MiB bound, non-JSON; each grants the executable alone. The two existing real packages
(scoped and unscoped) gained manifests and still reach their folder, and a real scoped package
is reached from a nested executable.

## Negative controls

Each guard was switched off in the working tree on top of `3433cba3`, the tests kept, and the
same focused tests run (`git diff` reverted afterwards; the commit never held the disabled code):

| Guard switched off | Test | Result with the guard off |
|---|---|---|
| the PNG/JPEG/WebP arms in `load_vault_image` (c6d46704's behavior) | `a_png_jpeg_or_webp_whose_header_decodes_too_large_is_not_previewed` | FAILED: `huge.png previews: false` (left: true) |
| `agent_reach` granting by shape alone (`is_npm_package(..) \|\| true`) | `an_agent_found_on_path_reaches_its_package_or_itself_alone` | FAILED at `spoof`: got `…/node_modules/spoof`, want `…/spoof/bin/tool` |
| the duplicate-id check in `perm_options` (`if false && …`) | `policy_answers_permission_requests_from_a_sandboxed_agent` | FAILED at "options sharing an id: a refusal cancels…": the agent got `{"outcome":"selected","optionId":"go"}` and the tool ran |

All three pass with the guards in place (below).

## Commands run

Environment per the brief (`KACHE_DISABLED=1`, `CARGO_TARGET_DIR=~/Library/Developer/Tessera/wt-r`,
pinned 1.98.1 `RUSTC`/`PATH`); machine load ~110 during the runs.

- `rustup run 1.98.1 cargo fmt --all --check` — exit 0
- `rustup run 1.98.1 cargo clippy --locked -p agentnotes -p agent_panel --all-targets -- -D warnings` — exit 0
- `rustup run 1.98.1 cargo test --locked -p agent_panel --lib` — 72 passed, 0 failed (includes every sandbox/`agent_reach` test)
- `rustup run 1.98.1 cargo test --locked -p agent_panel --test run` — 10 passed, 0 failed
- `rustup run 1.98.1 cargo test --locked -p agentnotes --bin agentnotes preview::` — 22 passed, 0 failed (`preview::parse` alone: 14 passed)
- `cccc --no-cache --min 0` on the three source files — scores in the table above
- Not run: the whole workspace, `./init.sh`, `tests/views.rs`, `tests/adversarial_review.rs`, `tests/enforced_linux.rs` (Linux only); the app was not launched to look at a refused preview.

## Proposed `docs/SECURITY.md` text (Known residuals)

Replace residual 12 with:

> 12. **Preview decoders (closed in 0.9.0):** every raster preview is held to one decoded-size
> budget, 128 MiB, read from the file's header before anything decodes: a GIF's frames and
> canvas buffer, a PNG's `IHDR` (8 bytes a pixel at 16-bit depth), a JPEG's first frame header,
> and a WebP's bitstream or canvas — three canvases when animated — plus the largest bitstream it
> holds, since `image-webp` decodes one at its declared size before checking it against the
> canvas. A header that cannot be read is refused, and a gzip-compressed SVG is refused before
> it is parsed. BMP, TIFF, ICO and PNM previews are still bounded only by `image`'s default
> 512 MiB allocation limit.

Replace residual 28 with:

> 28. **Option ids (closed in 0.9.0):** a permission request whose options share an id, of
> whatever kind, is malformed: the user is not asked, the run records a refusal, and the request
> is cancelled, so the agent never receives an id that could mean either choice.

Replace residual 38 with:

> 38. **`agent_reach` (closed in 0.9.0):** an agent found on `PATH` reaches its npm package folder
> only when that folder holds a regular `package.json` (opened without following a link and
> refused past 1 MiB) whose `name` is the folder's package name, and the executable resolves
> inside it; otherwise the run reaches the executable alone.

## Open questions

- BMP, TIFF, ICO and PNM previews have no header budget either (out of this track's scope);
  the proposed residual-12 text says so. Same pattern would close them.
- GPUI's `apply_orientation` can allocate a rotated copy for an EXIF-rotated JPEG, so peak memory
  for an accepted JPEG may reach about twice the counted budget. The count follows the brief's
  width × height × 4.
