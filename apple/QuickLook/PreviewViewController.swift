// MAC-QL-1: Tessera's Quick Look preview extension. The system hands it a saved session
// (com.mneves.tessera.npp-session, imported by Tessera.app's Info.plist) and shows
// `sessionPreviewText` as plain, read-only text.

import AppKit
import QuickLookUI

@objc(PreviewViewController)
final class PreviewViewController: NSViewController, QLPreviewingController {
    private let textView = NSTextView()

    override func loadView() {
        textView.isEditable = false
        textView.font = .monospacedSystemFont(ofSize: NSFont.systemFontSize, weight: .regular)
        textView.textContainerInset = NSSize(width: 12, height: 12)
        textView.autoresizingMask = [.width]
        let scroll = NSScrollView()
        scroll.hasVerticalScroller = true
        scroll.documentView = textView
        view = scroll
    }

    func preparePreviewOfFile(at url: URL) async throws {
        textView.string = try sessionPreviewText(try readSessionFile(at: url))
    }
}
