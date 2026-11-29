# Agents Notes map

The plan is [plan.md](plan.md). Each implementation unit (U1–U20) becomes a ticket under `issues/`
when its PR starts; a ticket points at its unit in the plan, so the plan stays the one description.

## PR1: foundation and spikes

- [01 U1 worktree, builds, scoped docs](issues/01-worktree-builds-docs.md)
- [02 U2 S1 skeleton on Hyprland and macOS](issues/02-s1-skeleton.md) (blocked by 01)
- [03 U3 S2 agent_panel seed, sandbox and canary](issues/03-s2-sandboxed-acp.md) (blocked by 01)
- [04 U4 S3 math and export renderer](issues/04-s3-math-export.md) (blocked by 02)
- [05 U5 engine crates on Linux](issues/05-engine-on-linux.md) (blocked by 01)
- [06 U6 extraction probe: Document Map and Function List](issues/06-extraction-probe.md) (blocked by 02)

## Decisions so far

- Mac builds go to `/Volumes/MARCUS_S7/ARCHIVE/dev-scratch/tessera/cargo-target` with
  `KACHE_DISABLED=1`: kache's launchd daemon keeps its own cache dir on the internal disk whatever
  `KACHE_CACHE_DIR` says.
- The Linux GPUI backends add 38 crates to `Cargo.lock`. Each is pinned to the version in Zed
  v1.28.1's own lock, and no existing entry moved.
