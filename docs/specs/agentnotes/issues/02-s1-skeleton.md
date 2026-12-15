# 02 S1: Agents Notes skeleton on Hyprland and macOS

Status: claimed
Type: task
Owner: Claude main session
Blocked by: 01

The work, its pass conditions and its verification are U2 in
[plan.md](../plan.md) ("### U2. S1: Agents Notes skeleton on Hyprland and macOS").

## Comments

### 2026-11-27: blocked on Linux (Arch/Hyprland)'s GPU (Claude main session)

The skeleton runs on the Mac. On Linux (Arch/Hyprland), GPUI cannot draw on the HD 3000: it has no Vulkan driver,
and a GL fallback picks the adapter but puts no frame on screen. Evidence and options are in
[spikes/S1.md](../spikes/S1.md). The window-failure hang the run found is fixed in 9234243e. The
GPU path is the maintainer's decision.
