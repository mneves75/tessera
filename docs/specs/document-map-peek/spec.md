# Peek in Document Map

The existing Notepad++ v8.9.9 preference `MISC docPeekOnMap` defaults to off.
Its checkbox belongs beside Peek on tab on the MISC page. The two settings work
independently and can be used together.
(`PowerEditor/src/Parameters.cpp:7020–7021,8153–8154`,
`PowerEditor/src/WinControls/Preference/preferenceDlg.cpp:3431–3432,3560–3565`.)

When the Document Map is visible, hovering an inactive file tab shows that document
temporarily. The map uses the document's current edits, syntax colors, folds, wrapping,
and saved scroll position. Hovering a file already shown in either pane or leaving the
tabs restores the active document's map. Hovering never activates a tab or changes an
editor's text, selection, or focus. A hidden map stays hidden and disabling the setting
restores the normal map.
(`PowerEditor/src/NppNotification.cpp:684–763`,
`PowerEditor/src/WinControls/DocumentMap/documentMap.cpp:61–91`.)

## Layout

Keep the map in the active editor's existing minimap slot. Render the hovered editor's
minimap there while the preview is active, leaving document editing and regular map
navigation bound to the active editor. Reusing the hosted minimap preserves its display
map and avoids reopening, copying, or relexing a document. A separate floating preview
would duplicate Peek on tab and leave the map showing the wrong document.

## Acceptance

- Enable Peek on Document Map alone. With A active and B containing an unsaved edit,
  move the pointer over B's tab. The map shows B's distinctive content and styles, and A
  remains active. Move off the tabs and verify that A's map and navigation return.
- Rapidly cross B and C, hover the active tab, close the hovered tab, and repeat with B visible
  in another pane. The map must follow the current eligible tab and restore the normal view
  whenever there is none.
- With the map hidden or the preference off, hover B. Confirm there is no map preview.
  Enable Peek on tab as well and confirm its popup and the Document Map preview can coexist.
- Save the preference and relaunch. With the map shown again, repeat the preview.
