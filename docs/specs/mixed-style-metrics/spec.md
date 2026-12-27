# Mixed lexer font sizes

Style Configurator previews the font size of each style in the editor. A language can have
larger keywords or smaller comments on the same line. All text on a row shares a baseline.
The same measured positions control drawing, caret motion, selections, and soft wrapping.

## Requirements

- A positive size on a lexer style applies to its text. A blank size inherits the resolved
  default. A global size override takes precedence, and editor zoom applies once to every
  style. The same size and font preview rules apply to imported themes and user-defined
  languages. Follow the existing macOS point conversion in STYLE-FONT-2.
  (`PowerEditor/src/ScintillaComponent/ScintillaEditView.cpp:863–894,896–969`,
  `scintilla/src/ViewStyle.cxx:65–76` at Notepad++ v8.9.9.)
- The editor uses one row height and baseline for the document. Measure the maximum ascent
  and descent of the configured styles, with Scintilla's exclusions for calltips and custom
  autocomplete. Preserve the editor's configured extra spacing.
  (`scintilla/src/ViewStyle.cxx:381–423,799–809`.)
- Soft wrapping sees the actual advances of the styled text and uses pixel tab stops.
  A tab moves to the first stop beyond the current physical-line x plus two pixels. Stops
  are spaced by the default font's space advance multiplied by the configured tab size.
  Each tab stays intact at a soft wrap and its two edges are the only caret positions.
  Text, font and wrap-width changes invalidate the affected measurements. Painting, pointer
  hit testing, and up/down movement use the same tab widths and wrap boundaries.
  (`scintilla/src/EditView.cxx:187,236–240,446–614,662–759`,
  `scintilla/src/PositionCache.cxx:347–435`, `scintilla/src/ViewStyle.cxx:432–434`.)
- When the user changes style settings, Save & Close writes the new value to the selected
  theme and Cancel restores the previous geometry. Reuse the existing appearance and save
  paths. A geometry snapshot must belong to the same text and style versions used to draw it.
- Keep Core Text's shaping and character boundaries. Preserve Lexilla's bounded styling,
  including the large-file path. The default editor must continue to use Zed's existing
  uniform-size layout when all sizes are equal.

## Layout choice

Keep the logical lengths of tabs in Zed's display map. Publish the measured tab widths in a
physical-row tree with the wrap snapshot. This lets edits replace only the affected rows and
gives wrapped and unwrapped layout the same widths. Store the measurement's font size so the
minimap and editor can scale the same proportions. String replacements keep their source byte
length and use the label's shaped width. Measuring from each visual row's left edge would
move every tab after a soft wrap.

Mixed-size wrap measurement shapes up to 16 KiB of expanded display bytes per physical line
with Core Text, excluding the line ending. Right-to-left runs keep their shaped width for tab
placement when glyph positions do not support logical per-character wrapping advances.
Longer lines use the selected font's character advances for wrapping and tab placement, with
a bounded width cache. Drawing still shapes the visible text. On those outlier lines,
contextual shaping can differ from the estimated wrap widths.

## Acceptance

1. Open C++ with keywords and identifiers on one line. Change only the keyword size.
   Confirm the keyword's advance and the caret immediately after it both change,
   and the other characters retain their size. Repeat with a non-ASCII identifier.
2. Place the caret using pointer and keyboard before, inside, and after a larger run.
   Verify selection, hit testing, baseline with ordinary text, and the caret's vertical move
   between lines. Standard, zoomed-in, and zoomed-out text must use the same geometry.
3. Narrow the window with Word Wrap enabled. A larger run moves the break when its width
   crosses the available width. Check tabs before and after the size change, and edit the text
   while wrapping is active.
4. Cancel a size change and verify the previous width, wrap, and style file. Repeat and save.
   Relaunch and verify the new size. Exercise a named theme and a user-defined language.
