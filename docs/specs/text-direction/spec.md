# Document text direction

The View menu's Text Direction RTL and Text Direction LTR commands set the active document's
direction. All views of a cloned document share the setting. Text and its encoding, undo
history, caret byte position, selections, folds and wrap preference belong to the same
document before and after switching. An explicit direction survives a session round trip.
For an ordinary open or a new document, nativeLang's RTL default applies unless its
`editZoneRTL` field overrides it.
(`PowerEditor/src/NppCommands.cpp:4096–4116`,
`PowerEditor/src/ScintillaComponent/ScintillaEditView.cpp:4544–4596`,
`PowerEditor/src/ScintillaComponent/Buffer.cpp:128–129`,
`PowerEditor/src/localization.cpp:149–162`, `PowerEditor/src/Parameters.cpp:3635,4909`.)

## Layout

Provide the base direction to macOS Core Text. Publish the resulting glyphs, visual caret
edges and logical UTF-8 offsets together for drawing, selections, click targets, composing
text, vertical movement, wrapping, and the Document Map. Core Text can expose two valid
visual edges for a logical index where direction changes. Continue using the same measured
geometry for mixed font sizes and tabs. Align RTL text and its gutter to the right and adapt
horizontal character, word and extended-selection movement to the visual direction using
Notepad++'s bindings as the oracle. Repeating the active direction beeps unless Mute all
sounds is on. The commands are ordinary menu items.

Use the document's shared model and enrich the existing macOS text layout. A second editing
widget would duplicate selections, wrapping, IME, and undo handling for the same buffer.

## Delivery order

1. Preserve the existing session field through the application's document model, capture
   and restore. Read the locale default when creating ordinary documents.
2. Extend the native line layout, cache key, and byte-to-visual-position mapping for RTL.
   Use the geometry across styles, wrapping and selection. Keep LTR as a positive control.
3. Connect View actions, cloned views, gestures, keyboard bindings, and the Document Map.
   Enable the commands once the actual editor uses the requested direction.

## Acceptance

- In two panes, clone a file and switch direction in one pane. Both show the same direction.
  Switch again, leave the file untouched, and compare content hashes. Save a session and
  relaunch it. Open a new document and test a nativeLang RTL default and its override.
- Use pure Hebrew and a mixed line such as `abc אבג 42`, with punctuation, a combining mark,
  an emoji, and a tab. Click and use character and word movement on each side of a direction
  boundary. Type at a known caret, then verify the exact saved bytes. Select and copy across
  the boundary. Repeat with wrapping and with two font sizes on one line.
- Verify right-hand gutter and horizontal scrolling, minimap alignment, no activation of
  a different document, and no extra undo step from switching direction. Retest ordinary
  left-to-right editing, selection, and wrapping.
