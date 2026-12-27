# 06 — macOS Classic theme fork with Liquid Glass variants

Status: done (2026-11-28)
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

## Decision (2026-11-28)

The fork already existed, with branch `liquid-glass` at 5fd43893. Its author is unknown: none of
the eight peer sessions asked made it. That commit updates the existing themes in place rather than
adding separate Liquid Glass themes. It does so through a generator (`scripts/build_themes.py`
over `src/classic.json`) with four themes: Light and Dark (blurred) and Light and Dark
(Increased Contrast), which are opaque. The generator also checks WCAG contrast over black and
white desktops. That covers this ticket and more: the opaque variants stand in for Reduce
Transparency and Increase Contrast, which Zed cannot read. We adopt it.

What is left is verification:

- Apple's color values, checked against Apple's own HIG data;
- schema v0.2.0;
- an isolated Zed load;
- new screenshots.

That work goes on a new branch, `liquid-glass-verified`, so nothing is force-pushed over
`liquid-glass`.

## Done when

- The theme JSON validates against Zed's schema v0.2.0.
- A Zed build loads both variants in an isolated profile with no theme errors in its log.
- Light and dark screenshots are in the fork.
- The fork is pushed.
- Tessera itself is unchanged: its look stays Notepad++'s.

## Result (2026-11-28)

Branch `liquid-glass-verified` at `257d6ff` in the fork, pushed. It carries `liquid-glass` up to
`cecfe23` and the Apple HIG citation commit `37d718f`.

- Schema: `themes/macos-classic.json` validates against `https://zed.dev/schema/themes/v0.2.0.json`
  with 0 errors (`jsonschema`, Draft 7). Three keys it uses are newer than that schema:
  `panel.overlay_background`, `panel.overlay_hover` and `search.active_match_background`. Zed reads them
  (`crates/settings_content/src/theme.rs:768,786,789` at v1.28.1).
- `python3 -I scripts/build_themes.py --check`: up to date.
- Colors: all 52 values in the `SYSTEM` table of `scripts/build_themes.py` were rechecked on
  2026-11-28 against the swatch alt text in Apple's HIG Color JSON
  (`https://developer.apple.com/tutorials/data/design/human-interface-guidelines/color.json`).
  That is 12 unified colors (`colors-unified-*` and `colors-unified-accessible-*`), each in
  light, dark, increased-contrast light and increased-contrast dark, plus systemGray
  (`ios-default-systemgray*`, `ios-accessible-systemgray*`). There were 0 mismatches.
- Zed 1.30.2 loaded `macOS Classic Light` and `macOS Classic Dark` in a throwaway
  `--user-data-dir` with only this theme installed. Each log had 0 ERROR or WARN lines.
- `screenshots/light.png` and `screenshots/dark.png` were captured from those runs, and the README
  now shows them in place of the 0.4 images.
- The README limits row now names what a theme sets: colors with alpha, syntax font style and
  weight, and `background.appearance` (`opaque`, `transparent` or `blurred`; the Mica values are
  Windows-only; `gpui/src/platform.rs:2899`).
- Tessera is unchanged.
