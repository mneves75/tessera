# UI chrome redesign

> Moved from `archive/swift/docs/specs/ui-chrome/` in 0.6.0, when the archived Swift build was removed.
> The Swift files it names (`Sources/…`, `Tests/…`) are no longer in the repository.

Status: approved by the owner on 2026-11-10; in progress. Normative rules that outlive this work
are copied into [12-macos-integration.md](../../spec/12-macos-integration.md) as `MAC-CHROME-*`
when each slice lands.

## Problem

The window works but reads as a prototype. Measured on the installed build (0.1.0, dark):

- Tab titles are 11 pt in a 25 pt tab with an 8 pt close glyph: small to read and to hit.
- The active tab is marked twice (fill and underline); there is no hover state, no separator, no
  drop indicator, and tab widths follow the title so the bar jitters.
- The two views sit in a fixed 50/50 `HStack`; the divider cannot be dragged.
- The status bar is one run of grey text with runs of spaces; nothing in it can be clicked.
- The line-number margin is a fixed 48 px dark band; selection, current line and fold margin use
  Scintilla's defaults, which do not follow the system appearance.
- The title repeats the app name and marks unsaved work with an asterisk; macOS has its own marks.
- Every value is a literal at its use site, in three files.

## Direction

Quiet, Mac-native chrome that gets out of the way of the text. The editor is the product; chrome
uses system colours and materials, one accent, no decoration. Notepad++ compatibility is about
files and behaviour, so chrome may take the macOS form wherever the effect is the same.

Not in scope: a toolbar, panels, preferences, localisation, a theme picker. No hand-applied
Liquid Glass on content: the system applies it to standard window chrome.

## Shared metrics

One namespace, `Chrome`, in `Sources/Tessera/Chrome.swift`, holding only values two or more views
use. Everything else stays a literal where it is used.

| Name | Value |
|---|---|
| `barHeight` | 30 (tab bar) |
| `statusHeight` | 24 |
| `titleFont` | system 12 pt |
| `statusFont` | system 11 pt, monospaced digits |
| `hairline` | 1 px (`1 / displayScale`), `Color(nsColor: .separatorColor)` |
| `barFill` | `Color.primary.opacity(0.05)` over `Color(nsColor: .windowBackgroundColor)` |
| `quietText` | `Color.primary.opacity(0.68)` (inactive titles and glyphs; `.secondary` measures 3.9:1 on the light bar, below WCAG 1.4.3) |
| `hoverFill` | `Color.primary.opacity(0.06)` |
| `edgeInset` | 12 |

## Slice 2a — Tab bar

File: `Sources/Tessera/WorkspaceWindow.swift` (`TabBar`, `TabItem`, `BufferDropTarget`).

Layout
- Bar height 30, fill `barFill`, with a hairline along its bottom edge.
- Tabs are the full bar height. Width: minimum 96, maximum 220, otherwise the title's width plus
  padding. Title truncates in the middle.
- Tab content, leading to trailing: 10 pt horizontal padding; lock glyph when read-only
  (`lock.fill`, 10 pt, `quietText`), 4 pt gap; title; 6 pt gap; the trailing slot.
- The trailing slot is 16×16 visible inside a 24×24 hit area. It shows:
  - a close glyph (`xmark`, 9 pt, semibold, `quietText`) when the pointer is over the tab or the
    tab is active;
  - otherwise a filled 7 pt circle (`quietText`) when the buffer is dirty;
  - otherwise nothing (the slot keeps its width).
  The close glyph gets a 4 pt-radius `hoverFill` background while the pointer is over the slot.
- A hairline separates neighbouring tabs, except on either side of the active tab.
- A `plus` button (12 pt, 24×24 hit area, `quietText`, `hoverFill` at 4 pt radius under the
  pointer) creates a new document in that view; its tooltip is "New". It follows the last tab
  while the tabs fit and stays pinned at the bar's trailing edge when they overflow, so it is
  always visible.

States
- Active tab, either view: filled with the editor's own background colour (the current
  appearance's Default Style background, STYLE-TAB-1), with no bottom hairline
  under it, so it joins the editor. `windowBackgroundColor` and `textBackgroundColor` are the same
  colour on macOS 26, which is why the bar is tinted and the tab takes the editor's colour.
- Active tab in the focused view: title `.primary`, medium weight, and a 2 pt accent-coloured line
  along its top edge. The line is the only mark of which view has keyboard focus.
- Active tab in the unfocused view: title `quietText`, regular weight, no accent line.
- Inactive tab: no fill, title `quietText`; `hoverFill` under the pointer.
- The lock glyph, the dirty dot and the close glyph use `quietText`.
- No underline. The dirty asterisk is removed from the tab title.

Behaviour
- Selecting a tab scrolls it fully into view (`ScrollViewReader`).
- Double-click on the empty part of the bar creates a new document in that view, as Notepad++'s
  tab bar sends `IDM_FILE_NEW` (`WinControls/TabBar/TabBar.cpp:1215-1243`).
- While a tab is dragged over the bar, a 2 pt accent-coloured vertical line marks the insertion
  point. While it is dragged over the other view's editor, that editor gets an accent overlay at
  8% opacity. The `isTargeted: nil` arguments are replaced by real state.
- A dragged tab travels as its own pasteboard type, `com.mneves.tessera.tab`, declared as an
  exported type in `Info.plist.in`. The drop targets accept only that type. Plain text dragged
  from the editor or from another app is therefore never taken by a tab drop target and reaches
  Scintilla, which handles text drops itself.
- ⌥ while dropping clones instead of moving. This is the macOS form of Notepad++'s Ctrl
  (`NppNotification.cpp:797`): record it in `03-editing.md` as an adaptation.

Accessibility
- Each tab is one element: label is the name, plus "edited" when dirty and "read-only" when
  read-only; trait `isSelected` when active; default action activates; a named action "Close"
  closes.
- The bar's label stays "Main view tabs" / "Sub view tabs".

Acceptance (snapshots, light and dark): one tab; six tabs with one dirty and one read-only;
enough tabs to overflow with the last one active; a 60-character name; two views with focus in
the sub view.

## Slice 2b — Window

Carried over from the independent review of slice 2a (Codex, on `78f96f9`): when a tab from the
other view is dragged over a bar whose tabs overflow, the insertion line is attached to the last
tab, which can be scrolled out of sight, so the bar shows no feedback. Rule: for a drag from the
other view the line is drawn at the trailing edge of the visible tab area (just before the pinned
"+") whenever the last tab's trailing edge is not visible, and after the last tab otherwise. A
regression test covers the overflow case. `TabBar.newDocument(in:of:)` presents its error through
`AppModel.present(_:)` like every other command.

Files: `Sources/Tessera/WorkspaceWindow.swift`, `Sources/EditorKit/Buffer.swift:311-312`.

- The workspace window always exists after launch. Today it does not when the app is launched
  without being activated: `open -g -n ~/Applications/Tessera.app` leaves a running app with no
  window (CoreGraphics lists none after 15 s), `tell application "Tessera" to activate` does not
  create it, and only a reopen event (`open -a`, a Dock click) does. macOS decides whether a
  launch activates, so an ordinary launch can hit this too; it did on 2026-11-10 at 22:55, when
  `open -n` left the app not frontmost with zero windows. This is a bug fix: reproduce with
  `open -g -n` first, find the cause, then fix. First candidate:
  `.defaultLaunchBehavior(.presented)` on the `Window` scene; it is a candidate, not a finding.
  The window appears without taking focus from the frontmost app on a background launch.
- The two views sit in a resizable split with a draggable divider; each side has a 240 minimum.
  A hidden view takes no space and shows no divider.
- Window title is the buffer name alone. `Buffer.windowTitle` is deleted; the title is set in one
  place (`WindowConfigurator`), not also through `.navigationTitle`.
- For a file on disk, the window's represented URL is the file, which gives the proxy icon and
  the path menu on the title. An untitled buffer has no represented URL.
- Unsaved state uses `NSWindow.isDocumentEdited` (the dot in the close button). No asterisk.
- Tests that pin `"<name> - Tessera"` (`Tests/EditorKitTests/EncodingTests.swift:1192`, `:1232`)
  move to the new rule in the same change.

Acceptance: snapshots with one and two views; a test that the window's title, represented URL
and edited flag follow the active buffer through open, edit, save and tab switch; and on the
installed build, `open -g -n` yields one workspace window within 10 s, with and without a file.

## Slice 2c — Status bar

File: `Sources/Tessera/WorkspaceWindow.swift` (`StatusBar`), `Sources/Tessera/TesseraApp.swift`
(`refreshStatus`, `StatusLine`).

- Height 24, material `.bar`, hairline along the top, `edgeInset` horizontal padding, font
  `statusFont`, colour `quietText`. No bottom-padding workaround.
- `StatusLine` carries values, not formatted sentences. Fields, leading to trailing:
  1. Language name (`Normal Text`, `C++`, …). Leading-aligned.
  2. Flexible space.
  3. `Ln 12, Col 8` and, with a selection, `Sel 120 | 3` (characters | lines).
  4. `Pos 1,204`.
  5. `Length 5,310` and `Lines 87`.
  6. End-of-line format: a borderless menu button showing the current format; its items are the
     three formats and run the existing `convertActiveEOL(to:)`. The current one is checked.
  7. Encoding: a borderless menu button showing the current encoding; its items are the four
     "Encode in" modes and the four "Convert to" entries from the Encoding menu, reusing the
     same actions.
  8. `Read-Only`, with `lock.fill`, only when the buffer is read-only.
- Fields are separated by 14 pt of space and a centred hairline 12 pt tall.
- Numbers keep Notepad++'s thousands separators (`commafyInt`, `Notepad_plus.cpp:4592`).
- Fields give way by measured fit, not at fixed widths (independent review of `aad1e1f`: with
  fixed thresholds the widest read-only selection needs over 608 pt and was clipped at 560 pt).
  The bar shows the first of these sets whose measured width fits the window: all fields; without
  field 5 (`Length`, `Lines`); also without field 4 (`Pos`); also without the language; also
  without the `Sel` part of field 3; then with `Read-Only` shown as its lock glyph alone
  (independent verification of `bda4546`: without this step the encoding was truncated at the
  400 pt minimum with the widest fixture values); then with the end of line short (`CR LF`); and
  last with the caret bare (`1,000,001 : 1,000,001`) (A4, `a4-extreme-values.md`: 9-digit line and
  column fit whole at 400 pt in every locale, 10-digit ones with Western digits grouped in threes).
  `Ln, Col`, the end-of-line format, the encoding
  and the read-only mark always show. Nothing is clipped and nothing overlaps at any width down to the
  window's minimum; tests cover widths just above and below each step with the widest and the
  shortest values.
- The window's content is at least 400 pt wide. With the lock glyph alone the always-shown
  fields fit there whole for the widest fixture values (a read-only UTF-16 LE BOM file with CR LF,
  12,000 lines); wider values take the two A4 short forms, and only values past the A4 bound
  truncate the encoding with an ellipsis, then the end-of-line format, never `Ln, Col`. Two visible views still need 240 pt each.
- Thousands separators follow the system locale, as Notepad++'s do: a pt-BR Mac shows `1.204`.
- VoiceOver: each field is its own element with a full label ("Line 12, column 8"); the two
  menus are announced as pop-up buttons.

Acceptance: snapshots at 1100, 700 and 540 pt wide, with and without a selection, read-only on
and off; a test that choosing an EOL item converts the active buffer.

## Slice 2d — Editor surround

Runs after Phase 3 (M4a). The theme files then own every colour around the text — selection,
current line, caret, fold margin, line-number margin ([stylers.md](../../spec/02-formats/stylers.md),
"Global styles") — so this slice sets no colour. It covers the two things the theme does not.

Files: `Sources/Tessera/EditorPaneView.swift`, `Sources/EditorKit/Editor.swift`, the compat
`ScintillaEditView` from ADR 0009.

- Line-number margin width is Notepad++'s dynamic width
  (`ScintillaEditView::updateLineNumberWidth`, `ScintillaEditView.cpp:3581-3611`): 8 px plus the
  width of the digit "8" in `STYLE_LINENUMBER` times the digit count of the last visible document
  line, with a minimum of 3 digits. The function joins the extract as written. It is recomputed on
  scroll, resize and edits that change the digit count. The fixed 48 px width goes.
- Text starts 6 px from the margin (`SCI_SETMARGINLEFT`). This is a macOS adaptation: Notepad++'s
  default left padding is 0; record it in `12-macos-integration.md`.

Acceptance: snapshots of a 5-line and a 12,000-line C++ file, light and dark; a test that the
margin width follows the digit count of the last visible line.

## Slice 2e — Menus and prompts

Files: `Sources/Tessera/WorkspaceCommands.swift`, `Sources/Tessera/TesseraApp.swift:405-551`.

- One View menu. The installed 0.1.0 shows two menus titled "View": the system's (Enter Full
  Screen) and the app's `CommandMenu("View")` (read from the running app's menu bar on
  2026-11-10: `Apple, Tessera, File, Edit, View, View, Encoding, Window, Help`). The app's items
  move into the system View menu, above Enter Full Screen, with a divider between them.
- The File menu already has a single Close (checked in the running app); nothing to remove.
- Shortcuts, from Notepad++'s defaults (`Parameters.cpp:115-122`) with Ctrl→⌘ and Alt→⌥
  (`windows-mapping.md`): Reload from Disk ⌘R (Ctrl+R); Close All ⇧⌘W (Ctrl+Shift+W). Notepad++
  has Save As on Ctrl+Alt+S and Save All on Ctrl+Shift+S; macOS reserves ⇧⌘S for Save As, so the
  two swap: Save As keeps ⇧⌘S and Save All gets ⌥⌘S. Move to Other View and Clone to Other View
  have no default shortcut in Notepad++ and get none.
- The four Yes/No prompts that differ only in text share one local function. `askToSave` and
  `askToSaveMany` share their message text. The response codes 1003 and 1004 get names.
- Every prompt that has a window is a sheet on it; `runModal` remains only when no window exists.

Acceptance: a test per prompt that the answer maps to the right decision (the existing
`PromptGateTests` pattern); and, on the installed build, the menu bar titles and each menu's item
names and shortcuts read back through the accessibility API match this section.

## Verification for every slice

`swift build` and `swift test` with the documented scratch paths; the snapshot set for the slice
in light and dark, read by the main session; one real-window capture of the installed build.
A slice is accepted on the images, not on a green build.
