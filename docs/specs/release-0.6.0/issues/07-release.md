# 07 — Release 0.6.0

Status: open
Type: release
Owner: main session
Blocked by: 02, 04, 05, 06

1. **Version and docs.**
   - Bump the workspace version to 0.6.0.
   - Update `CHANGELOG.md`, `README.md`, `AGENTS.md`/`CLAUDE.md` (the SSD build path and the
     perf-probe feature), the affected `docs/spec/` chapters, `docs/specs/perf-hillclimb/spec.md`
     and the progress docs.
2. **Gates on one SHA.**
   - `KACHE_DISABLED=1 ./init.sh --app --archive --advisories` passes.
   - An independent review on the other model, plus the `reviewer` agent for the big change.
   - `mneves-security` passes.
   - A Feynman report via `htmlgate publish`, kept private and gated.
3. **Ship.**
   - Push the branch, merge to `main` with no `--delete-branch`, tag `v0.6.0`, push the tag.
   - `./build.sh --install`.
   - Run the installed app once and check it.
4. **Clean up only what this run created.**
   - The worktree and `feat/v0.6.0` (`git branch -d`).
   - The SSD folders `cargo-target-v060` and `buildroot-v060`.
   - Evidence is archived, not deleted.
   - Old `.scratch` proof folders in the main checkout are archived to the SSD with
     `move-verified`.
   - `.scratch/security-gate` and `.scratch/upstream` stay.
   - Then `cargo clean` of the main checkout's `target/`, then `devtrim` preview and apply.
5. Notify through MausBot. The final report lists everything excluded or unverified.
