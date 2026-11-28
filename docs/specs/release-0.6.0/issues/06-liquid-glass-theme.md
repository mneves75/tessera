# 06 — macOS Classic theme fork with Liquid Glass variants

Status: open
Type: design
Owner: frontend executor; review: main session
Repository: fork of `huacnlee/zed-theme-macos-classic` under `mneves75`. No upstream pull request.

A Zed theme can set colors, alpha, and the window background appearance (`opaque`, `transparent`,
`blurred`). It cannot set shapes, corner radii, lensing, refraction, motion or controls. The fork's
README states this limit.

Within that limit, the fork adds `macOS Liquid Glass Light` and `macOS Liquid Glass Dark` beside
the existing variants:

- `background.appearance: "blurred"`;
- translucent chrome surfaces (title bar, tab bar, panels and status bar) over the blur;
- an opaque editor body for legibility;
- macOS 26 system colors for accents, selection and semantic states.

Each value comes from Apple's HIG data and documentation on Materials, Color and Liquid Glass,
and the README cites it.

## Done when

- The theme JSON validates against Zed's schema v0.2.0.
- A Zed build loads both variants in an isolated profile with no theme errors in its log.
- Light and dark screenshots are in the fork.
- The fork is pushed.
- Tessera itself is unchanged: its look stays Notepad++'s.
