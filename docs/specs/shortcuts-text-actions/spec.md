# Shortcuts text actions

MAC-INT-1 adds **Sort Lines** and **Replace All in Text** to the existing sandboxed App Intents
extension. They take text and return text to Shortcuts without opening or changing a document.
This slice covers the two actions whose input is supplied to the shortcut. Front-document
actions require separate proof of Apple-mediated execution in Tessera's main process.

- Sort Lines defaults to case-sensitive ascending order. Descending and case-insensitive
  ordering use the same UTF-16 comparison as Edit › Line Operations. The complete text is
  sorted, including the empty logical line after a final separator. Line endings follow the
  editor's behavior: where sorting changes the text, the replaced range uses its initial EOL
  mode. A no-op leaves the original text intact. Unicode text, including a leading U+FEFF
  and embedded NUL, is ordinary input. See `NppCommands.cpp:936–1065`,
  `ScintillaComponent/ScintillaEditView.cpp:4491–4529`, and `MISC/Common/Sorters.h:74–154`.
- Replace All in Text searches the entire supplied text with the menu's Normal, Extended, or
  Regular expression mode. It exposes Match case, Whole word, and `. matches newline`, with
  the same effects as the Find dialog. Empty Find text or no match returns the input. Malformed
  regex or replacement fails the action. Successful replacements use the same line ending
  bytes and replacement expansion as the editor. See `ScintillaComponent/FindReplaceDlg.cpp`
  `:2542–2604,3341–3462,3704–3714`.
- The bridge is an in-process Rust static library built from the same workspace as Tessera.
  The Swift extension owns each call's input; the Rust library owns the returned bytes until
  Swift copies and releases them. It calls `npp_core::sort::sort_order` and
  `npp_core::search::Searcher::replace_all` directly. This keeps comparisons and Boost
  replacement behavior in the existing Rust extracts and avoids a second implementation of
  the editor's search semantics in Swift. The extension reads no settings, opens no file or
  network connection, and starts no other process to execute these actions.

## Acceptance

- Verify the signed extension exports the two new actions in `Metadata.appintents` alongside
  Open in Tessera and New Tessera document with text, while keeping the sandbox entitlement.
- Run both actions using synthetic Shortcuts input. Compare case-sensitive and case-insensitive
  orders, non-ASCII and final-empty-line behavior, a case-insensitive literal replacement,
  Extended escapes, and a Boost capture replacement with equivalent menu operations. Verify
  an empty input, an invalid regex and a long text complete with the expected results or error.
- Keep the actions' display metadata in English like the existing intents. Preserve the
  existing invocation and signing mechanism and add no registration step to the build.

## Front document actions

Define Get Front Document Text and Set Front Document Text in the main app. The existing
extension always runs in the background and has no editor state. Apple dispatches these
two intents inside the app with `openAppWhenRun` at the macOS 13 deployment floor and
`supportedModes` set to `.foreground(.immediate)` where that API is available. Both require
local-device authentication. On the main actor, call a narrow Rust bridge through GPUI's
application context. Resolve the active Tessera editor when the request executes and fail if
there is no eligible document. Get returns the current buffer via the intent result. Set uses
the editor's normal undoable edit transaction and refuses a read-only document. It does not
save the file. The shortcut selects these actions explicitly, and the app provides no additional
socket, pasteboard channel, or file containing the document's text.

An isolated probe used Xcode's `swiftc -emit-object` and App Intents constant values on a Swift
intent with a synthetic string. The pinned Rust compiler linked its own main with that object,
the Swift toolchain library directory, `swiftCore`, and `objc`. The binary ran and contained
Swift type and conformance records. `appintentsmetadataprocessor` wrote the action to the main
bundle's `Contents/Resources/Metadata.appintents` with foreground execution and local-device
authentication in the extracted metadata. Production should build and link that same Swift
object with Tessera, then package its matching metadata alongside the app's resources.
An installed candidate must still prove Shortcuts discovers the main app's actions and invokes
the live Rust workspace on the main thread. Check two windows, unsaved text, one-step Undo, a
read-only document, no active editor, and a locked-device request before enabling the actions.

[Apple App Intents runtime behavior](https://developer.apple.com/documentation/appintents/configuring-the-runtime-behavior-of-your-app-intents)
[Apple's local-device authentication policy](https://developer.apple.com/documentation/appintents/intentauthenticationpolicy/requireslocaldeviceauthentication)
