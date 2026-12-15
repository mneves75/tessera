# Encoding and line endings in macOS file panels

File › Open presents Automatic and the Encoding › Character sets choices in the native
open panel. A character set applies only to the load made for that panel. A file already
open keeps its text and encoding. Cancel does not open a file or remember a new folder.

File › Save As presents the document's current encoding and line endings in the native
save panel. The selections produce the same encoding and line endings as the matching
menu conversions. The unchanged line-ending choice preserves mixed endings. Cancel
leaves the buffer, undo history, and file alone. The approved destination and the save
warnings remain part of the existing save transaction.

Build the accessory with AppKit controls in both appearances. Keep pickers for sessions,
folders and other non-document inputs unchanged. Obtain labels and code pages from the
same table used by the editor (`PowerEditor/src/EncodingMapper.cpp:23–73`,
`PowerEditor/src/NppCommands.cpp:2974–2992,3103–3430` at v8.9.9).
[AppKit Open panel disclosure](https://developer.apple.com/documentation/appkit/nsopenpanel/isaccessoryviewdisclosed).
[AppKit Save panel accessory](https://developer.apple.com/documentation/appkit/nssavepanel/accessoryview).

## Acceptance

- Open the same fixture through the automatic and Windows-1251 choices and verify the
  latter produces the same text as the Encoding menu. Open multiple selected files and
  verify their selected order and encoding. With a dirty tab already open, choosing a
  different encoding for the same file keeps that tab's unsaved text.
- Convert an existing fixture through Save As to UTF-8 with BOM and Windows line endings.
  Verify the exact bytes against the menu conversions, along with the displayed buffer
  encoding and line endings. With the accessory unchanged, a mixed-EOL fixture retains
  its bytes.
- In both appearances, cancel each panel after making a choice and check that document
  state, last-used folder and disk bytes are unchanged. Repeat Save As with lossy text and
  decline the warning. File and folder choosers outside these two flows have no accessory.
