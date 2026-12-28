# Shortcuts front-document actions

Implement the document-facing half of MAC-INT-1 in Tessera's main app. Get Front Document Text
returns the front editor's current text with its line endings and any unsaved edits. Set Front
Document Text replaces the same editor's text in one undo step. It keeps the document's existing
encoding and leaves the edit unsaved. An untitled document may be saved at quit without a question
(MAC-QUIT-1). An identical value leaves the document alone.
The underlying operation follows Notepad++'s `SCI_SETTEXT` transaction
(`scintilla/src/Editor.cxx:6302–6313` at v8.9.9).

- Apple runs both intents in the foreground and requires local-device authentication. Swift
  is linked into the main binary as a private object. Both intents have metadata in the main
  bundle. The main binary keeps macOS 12 deployment by weak-linking AppIntents and exposing
  both actions from macOS 13. Their definitions are separate from the sandboxed background
  extension.
- Swift owns the input and its waiting continuation. The Rust bridge copies submitted input
  before returning. It gives each request an immutable command and an ID and queues it to
  Tessera's foreground event loop. A bounded queue refuses new work when full. Swift receives
  the final result once by ID, copying any return bytes before Rust releases them.
- Resolve the active workspace, its selected editor and its singleton document while handling
  the request on the app thread. Refuse missing and undecodable documents. Do not choose a
  different window or use a suggested path. Set refuses read-only buffers and uses the normal
  document transaction and line-ending tracking. The current bytes on disk are never touched.
- This interface is available to the two OS-dispatched intents. It adds no network endpoint,
  clipboard use, file export, or command-line text mutation. The text is returned only as the
  result of Get Front Document Text to the running shortcut.

## Acceptance

- Inspect the exact signed main bundle's metadata and verify both main-app actions are
  registered with foreground and local-device authentication. In Shortcuts, run Get against
  two synthetic windows, including unsaved edits and CRLF, and confirm it follows focus.
- Run Set with valid Unicode text and a mixed-ending payload. Verify the selected buffer shows
  the text, the saved file remains unchanged, and the prior value is restored by one Undo.
- Repeat with an empty replacement, identical text, a read-only document, and no eligible
  editor. Check a locked-device request requires local authentication. Compare the received
  text and file bytes independently of the builder's notes.

[Apple's runtime modes](https://developer.apple.com/documentation/appintents/configuring-the-runtime-behavior-of-your-app-intents)
[Apple's local-device authentication policy](https://developer.apple.com/documentation/appintents/intentauthenticationpolicy/requireslocaldeviceauthentication)
