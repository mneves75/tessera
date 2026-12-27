# Beta 12 overhaul: Zed 1.33, current dependencies, verified state, faster checks

Baseline: `b8c13219` (`v1.0.0-beta.11`). Status and evidence: [progress.md](../../../progress.md)
and [the performance record](../perf-hillclimb/beta-12.md).

## Problem

- Zed v1.33.0 shipped hours after beta 11 with faster text layout, editor painting and
  multi-cursor editing. Tessera pinned v1.32.0 and ten patched crates.
- Three `wasmtime` advisories published on 2026-12-17 (one rated 7.7) have a fixed release.
- everystate 0.4.12 could miss reachable states and violations (fixed in 0.4.13), so every existing
  proof needed a second look.
- The `main` CI run for beta 11 hung for 47 minutes in a cache restore. No job had a time limit.
- Tests with wall-clock budgets fail when the machine is busy, which hides real failures.

## Solution

One layer at a time. Each leaves a working app and is verified before the next starts.

| Slice | Change | Done when |
| --- | --- | --- |
| 1. Baseline | `./init.sh --app --formal --advisories` on the untouched release; keep its binaries | Results recorded, every failure explained |
| 2. Zed 1.33 | Move every pin; port ten patches; vendor from two repositories; remap ledger citations | Workspace builds, `vendor_zed.py --check` and all tests pass |
| 3. Dependencies | Every compatible crate at its newest release; holds re-tested one by one | No unignored advisory; each hold has a reason |
| 4. State | Rerun all models on 0.4.13; model what the audit finds unmodeled | Each violation traced to source, failing test first, then fixed |
| 5. CI and tests | Time limits, smaller caches, load-independent budgets | Green run faster than beta 11's |
| 6. Hillclimb | One change, one measurement, keep or revert | Wins clear the noise with the tests green |
| 7. iOS polish | break-ui, layout shift, mobile-native, animation review, detail pass | Simulator tests pass; each fix names its cause |
| 8. Prune | Dead code, duplicate tests, complexity | Nothing removed that has a caller or guards behavior |
| 9. Release | Independent review, security gate, docs, version, merge, tag, install | Live app reports `1.0.0-beta.12` |

## Decisions

- **Zed stays the only source of GPUI's revision.** v1.33.0 moved GPUI to
  `zed-industries/gpui`. Tessera pins the revision in Zed's root manifest, never GPUI's `main`:
  two GPUI types in one build do not unify.
- **Rust stays at 1.100.0.** It is Zed's toolchain. 1.100.1 only fixes a type-inference regression
  for the unstable `const Iterator`.
- **No agent receives a project's MCP servers.** v1.33.0 moved that code into a method; the refusal
  moved with it, ahead of all three session paths.
- **Quick Look stays out of the folder panel's menu,** which is Notepad++'s (FAW-MENU-1).
- **Node and npm stay refused.** v1.33.0 replaced `NodeRuntime` with a store whose default refuses npm
  but may download Node. Both apps pass a store that refuses both (`agent_panel::no_node`), and tell
  Zed to ignore a system Node.

## Testing

Existing seams only: the workspace tests, the `safe_save` and lifecycle interleaving tests, the TLA+
models, `bench.py` and `lag.py`, and the iOS simulator suites. A bug fix starts with a failing test
or a model violation. Functions with cognitive complexity of 5 or less (`cccc`) get no unit test of
their own unless they hold a regular expression or guard data, paths or security.

## Out of scope

- **TLA-ts, UI SDK, Electron, Cloudflare.** The repository has no TypeScript, no web app and no
  hosted service, so there is no staging to turn off. TLA+ models cover the Rust and Swift code.
- **"Half the codebase" and "100x" as quotas.** The menus, formats and lexers are the product
  contract. Code goes when it is shown to have no caller, and speedups are reported as measured.
- **App stores and notarization.** No release has used either. Shipping means a merged PR, an
  annotated tag and the installed apps, as for beta 11.
