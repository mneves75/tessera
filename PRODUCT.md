# Product

<!-- impeccable:product-schema 1 -->

## Platform

ios

## Users

Developers, systems engineers, and technical power users working on iPhone and iPad who need exact byte/encoding control when editing source files, configurations, and logs (Tessera), alongside personal Markdown vaults synced locally or via Files (Agents Notes).

## Product Purpose

Deliver two native iOS/iPadOS companion apps with desktop-grade fidelity:
- **Tessera** (`ios/TesseraIOS`, English UI): Notepad++ v8.9.9-compatible editor preserving encodings, mixed line endings, Boost regex search/replace, line transforms, and `safe_save` atomic writes.
- **Agents Notes** (`ios/AgentNotesIOS`, pt-BR UI): MiaoYan V4.12.0-compatible Markdown vault and knowledge workspace built on `notes_core`, featuring diacritic-insensitive trigram search, `[[wikilinks]]`, backlinks, local version history, and secret-leak detection.

## Positioning

Unlike generic mobile text editors that silently normalize line endings, coerce UTF-8, or phone home, Tessera guarantees exact Notepad++ v8.9.9 byte-for-byte preservation through `safe_save` bound writes and Rust FFI (`tessera_ios_core`), while Agents Notes brings full local vault intelligence (`notes_core`) with secret-guard protection and zero Zed/GPUI overhead on mobile.

## Operating Context

- Native SwiftUI / Swift 6 apps targeting iOS/iPadOS 26+ (iPhone and iPad, Light & Dark modes, Dynamic Type, VoiceOver, hardware keyboard shortcuts).
- Works offline from local Files app folders, document picker locations, or on-device storage without network requests.

## Capabilities and Constraints

- 100% offline / local-only by default (zero telemetry or unsolicited network calls).
- Every document and note write goes strictly through `safe_save` (`ENC-SAVE-1`).
- Product naming never includes the trademarked string `"Notepad++"`.
- `TesseraIOS` uses **English** UI copy; `AgentNotesIOS` uses **pt-BR** UI copy.
- Existing `TesseraIOS` `safe_save`, mixed-EOL, and Boost regex invariants remain untouched; all 72 `TesseraIOSTests` and 12 `AgentNotesIOSTests` must remain green.

## Brand Commitments

- **Tessera**: Anchored in the existing macOS emerald-teal mosaic visual emblem (`apple/AppIcon.icon`).
- **Agents Notes**: Distinct warm editorial archival-ink companion identity (`Agents Notes`, `com.agentnotes.ios`) so both apps are clearly distinguishable on Home Screen and in iPadOS Split View.

## Evidence on Hand

- `apple/AppIcon.icon/` (SVG mosaic vector layers & icon spec for Tessera).
- `crates/tessera_ios_core/` & `ios/TesseraIOS/` (working Swift + Rust bridge, 72 passing XCTests).
- `crates/agentnotes_ios_core/` & `ios/AgentNotesIOS/` (working Swift + Rust bridge, 12 passing XCTests).
- `crates/notes_core/` & `crates/safe_save/` (pure Rust vault, search, wikilinks, versions, secret scanner).

## Product Principles

1. **Byte & Vault Fidelity First**: Never silently alter encodings, mixed EOLs, or user notes without explicit consent.
2. **Native Platform Ergonomics**: Standard iOS/iPadOS navigation, Liquid Glass bars, adaptive `NavigationSplitView`/`.inspector`, hardware keyboard shortcuts, and 44pt+ controls.
3. **Calm Information Density**: Telemetry and knowledge links stay visible and scannable without cluttering the writing surface.
4. **Offline Privacy by Default**: Zero network calls, secret findings never expose raw credentials, version snapshots stay separated from the synced vault.

## Accessibility & Inclusion

- Full Dynamic Type scaling across editor chrome, lists, previews, and inspector (`isAccessibilitySize` fallback layouts).
- Respect `accessibilityReduceMotion` and `accessibilityDifferentiateWithoutColor` (never rely on color alone for mixed EOL or secret warnings).
- Complete VoiceOver labels, hints, and `.monospacedDigit()` stability.
