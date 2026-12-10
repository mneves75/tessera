# 28-Point Defensive Security Audit Checklist (`1.0.0-beta.5`)

Scope: **Tessera** (`crates/tessera`), **Agents Notes** (`crates/agentnotes`), and shared core crates (`npp_core`, `safe_save`, `run_workspace`, `agent_panel`, `notes_core`, `pi_rpc`, `plugin_rpc`, `tessera_cli`). Tessera and Agents Notes are local-first native macOS/iOS/Linux applications with no web server, public API, OAuth flow, billing system, or video decoder; every web-only item carries explicit architectural proof (`N/A`), and every applicable boundary cites source lines and automated tests.

## Reconnaissance (1–4)

| # | Vector | Status | Evidence / Proof |
|---|---|---|---|
| 1 | API route probing / admin panels / metrics | **N/A (Architectural)** | Pure native GUI apps + CLI (`tessera_cli`); zero HTTP/TCP servers listening publicly (`BlockedHttpClient` blocks ambient network; `bench.py` verifies `inet_sockets == 0`). |
| 2 | Path/suffix route tricks (`;.json`, case folding) | **Mitigated** | File routing/resolution canonicalizes and checks folder descriptors: `run_workspace/src/link.rs:31` (`resolve_link`), `agentnotes/src/preview/parse.rs:1070`, `tessera_cli/src/lib.rs`. Test: `resolve_link_rejects_sneaky_traversal_and_protocol_urls`. |
| 3 | OAuth test clients & authorization study | **N/A (Architectural)** | Zero OAuth servers or API keys issued by Tessera/Agents Notes; ACP install uses an ephemeral 128-bit loopback proxy token per run (`agent_panel/src/install.rs:183,433`). |
| 4 | Mass download of public samples | **N/A (Architectural)** | Zero multi-tenant/public data store (`safe_save` enforces `0700` private directories and owner checks in `docs/SECURITY.md`). |

## Accounts, Sessions & Local IPC (5–12)

| # | Vector | Status | Evidence / Proof |
|---|---|---|---|
| 5 | Forged tokens flooding sockets / disk logs | **Mitigated** | `EgressProxy` caps unauthenticated connections (`MAX_CONNECTIONS = 32`), enforces a single `15 s` header deadline (`PROXY_TIMEOUT`), caps headers at `HEAD_LIMIT = 8 KiB`, and writes **0 bytes to disk logs** on `407 Proxy Authentication Required` (`agent_panel/src/install.rs:141-150,287,317-320`). `tessera_cli` binds user-only Unix socket with `MAX_STDIN = 8 MiB` (`tessera_cli/src/lib.rs:87`). `pi_rpc` caps stderr logging (`STDERR_LINE_MAX = 64 KiB`, `pi_rpc/src/lib.rs:73`). |
| 6 | Brute-force forged tokens | **Mitigated** | `128-bit` (`/dev/urandom`) token verified via constant-time `constant_time_eq` (`agent_panel/src/install.rs:413-438`). |
| 7 | NoSQL injection in device login | **N/A (Architectural)** | No database query language or device login endpoint (`sqlez`/SQLite is not exposed to network/IPC). |
| 8 | Forged Sign in with Apple identity tokens | **N/A (Architectural)** | No Sign in with Apple or remote auth backend exists in the workspace. |
| 9 | Email verification code guessing | **N/A (Architectural)** | No account signup or email OTP mechanism exists. |
| 10 | Webhook token guessing | **N/A (Architectural)** | No inbound HTTP webhook endpoints exist. |
| 11 | Injection in URL identifiers (`' or '1'='1`, `$ne`) | **Mitigated** | Deep links (`agentnotes://`, `notes_core::resolve`, `run_workspace::resolve_link`) treat inputs strictly as normalized relative file paths inside the confined vault descriptor (`agentnotes/src/routes.rs`, `run_workspace/src/link.rs:31`), never SQL/NoSQL queries. |
| 12 | IP rotation bypassing rate limits | **N/A (Architectural)** | Localhost-only ephemeral socket bound to `127.0.0.1` (`agent_panel/src/install.rs:179`); no remote multi-IP clients exist. |

## Payments & Credits (13–17)

| # | Vector | Status | Evidence / Proof |
|---|---|---|---|
| 13–17 | Fake billing webhooks, checkout price tampering, welcome credit abuse, refund/pricing abuse, disposable account chains | **N/A (Architectural)** | GPL-3.0 open-source local software with zero payments, subscriptions, credits, or billing backend. |

## Server-Side Request Forgery & Agent URLs (18–22)

| # | Vector | Status | Evidence / Proof |
|---|---|---|---|
| 18 | Internal network SSRF via fetch helpers | **Hardened** | `agent_panel/src/install.rs:67-72,156-190`: `connect_443` now filters resolved addresses with `is_global_ip` rejecting loopback, RFC1918 private, link-local (`169.254.0.0/16`, `fe80::/10`), CGNAT (`100.64.0.0/10`), ULA (`fc00::/7`), unspecified/multicast/reserved, and IPv4-mapped IPv6 (`::ffff:127.0.0.1`). `InstallWindow::check` rejects userinfo and non-443 ports across all redirect hops (`MAX_REDIRECTS = 5`). Tests: `is_global_ip_rejects_loopback_private_link_local_cgnat_and_v4_mapped`, `install_window_rejects_userinfo_and_non_443_ports`. |
| 19 | Video manifest SSRF (`.mp4` -> internal port probe) | **N/A / Mitigated** | No video/HLS/DASH fetcher exists; disguised image extensions fail header verification (`disguised_format_magic_mismatch_is_rejected`). |
| 20 | Prompt injection causing agent file/URL exfiltration | **Mitigated** | Untrusted agent processes run under `sandbox-exec` / `bwrap` confined strictly to `runs/<id>/snapshot/` with clean `env -i` allowlist and explicit per-call user approval (`docs/SECURITY.md`). `pi` tools stay off (`ADR 0012`). |
| 21 | Sneaky URLs (`../`, `@`, `#`, `//`, control chars) | **Mitigated** | `run_workspace/src/link.rs:31` strips `#`/`?`, rejects `//`, RFC 3986 schemes, leading `/`/`\`, and `..` escapes; `notes_core/src/import/html.rs:1418` (`unsafe_uri_strips_control_chars_and_blocks_file_and_svg_data_links`) neutralizes entity/backslash/control obfuscation; `tessera/src/links.rs:341` prompts with explicit scheme/host breakdown for non-web schemes. Tests: `resolve_link_rejects_sneaky_traversal_and_protocol_urls`. |
| 22 | External media connections revealing server probes | **Mitigated** | `agentnotes/src/export/html.rs:1-8` injects `CSP: default-src 'none'; style-src 'unsafe-inline'; img-src data:;` and strips remote URLs. `agentnotes/src/preview/parse.rs:1171` only loads local files inside the vault (`resolve_data`/`resolve_string` return `None` in `rasterize_vault_svg` & `rasterize_math_png`). |

## Service Crash, Memory Corruption & Decompression DoS (23–26)

| # | Vector | Status | Evidence / Proof |
|---|---|---|---|
| 23 | Malformed HEIF/AVIF crashing image decoder | **N/A / Mitigated** | Neither HEIF/AVIF (`libheif`/`dav1d`) nor native C image codecs are enabled; only Rust-safe `image` crate formats + `resvg` with header budget checks (`agentnotes/src/preview/parse.rs:1192-1208`) and backported `gpui#291` frame limits (`vendor/zed/gpui.patch`). |
| 24 | SVG XML entity expansion / `<image>` external file read | **Mitigated** | `resvg::usvg` runs with `resources_dir: None` and custom no-op `ImageHrefResolver` (`parse.rs:1111-1117,1239-1244`); compressed SVGs (`0x1f 0x8b`) are rejected before parsing (`a_compressed_svg_is_not_previewed`, `rasterize_math_png_never_reads_local_files_via_image_href`). |
| 25 | Disguised image formats & decompression bombs | **Mitigated** | `npp_core/src/inspect.rs:255` (`decompress_bounded`) caps `.gz`/`.bz2` reads at `max_bytes + 1` via `Read::take`; `agentnotes/src/preview/parse.rs:1192-1208` inspects header magic & pixel dimensions against `MAX_DECODED_BYTES` (`128 MiB`) and `gpui#291` caps still/animation buffers (`512 MiB` / `128 MiB`). Tests: `a_bmp_tiff_ico_or_pnm_whose_header_decodes_too_large_is_not_previewed`, `disguised_format_magic_mismatch_is_rejected`, `a_compressed_svg_is_not_previewed`. |
| 26 | Legacy AVI/video codec vulnerabilities | **N/A (Architectural)** | No video container/codec decoders (no FFmpeg, GStreamer, or AVFoundation video decode) exist in the workspace. |

## Spoofing, Abuse & Spam (27–28)

| # | Vector | Status | Evidence / Proof |
|---|---|---|---|
| 27 | Spoofed deploy webhooks to team channels | **N/A (Architectural)** | No CI webhook bots or deploy announcement listeners exist in the codebase. |
| 28 | Free hosting / publishing garbage plugins or workflows | **N/A (Architectural)** | Local desktop/iOS apps with no multi-tenant file hosting or public plugin publishing registry (`plugin_rpc` loads user-local dylibs inside `sandbox-exec`). |
