// MAC-INT-2: Tessera's two App Intents, in an App Intents extension. They hand their input to
// Tessera.app through doors it already has: files through Launch Services, as Finder's Open With
// does (VIEW-OPEN-1), and text through Tessera's "New Tessera Document with Selection" service
// (MAC-SVC-1), which opens it as an untitled document.

import AppIntents
import AppKit
import ExtensionFoundation

@main
struct TesseraIntentsExtension: AppIntentsExtension {}

enum TesseraIntentError: Error, CustomLocalizedStringResourceConvertible {
    case noFile
    case notInTessera
    case serviceFailed

    var localizedStringResource: LocalizedStringResource {
        switch self {
        case .noFile: "No file was given."
        case .notInTessera: "This action is not inside Tessera.app."
        case .serviceFailed: "Tessera did not take the text."
        }
    }
}

struct OpenInTessera: AppIntent {
    static let title: LocalizedStringResource = "Open in Tessera"
    static let description = IntentDescription("Opens files in Tessera.")

    @Parameter(title: "Files")
    var files: [IntentFile]

    func perform() async throws -> some IntentResult {
        let urls = files.compactMap(\.fileURL)
        guard !urls.isEmpty else { throw TesseraIntentError.noFile }
        guard let app = containingApp(of: Bundle.main.bundleURL) else {
            throw TesseraIntentError.notInTessera
        }
        _ = try await NSWorkspace.shared.open(
            urls, withApplicationAt: app, configuration: NSWorkspace.OpenConfiguration())
        return .result()
    }
}

struct NewTesseraDocumentWithText: AppIntent {
    static let title: LocalizedStringResource = "New Tessera document with text"
    static let description = IntentDescription(
        "Opens the text as a new untitled document in Tessera.")

    @Parameter(title: "Text")
    var text: String

    func perform() async throws -> some IntentResult {
        let pasteboard = NSPasteboard.withUniqueName()
        defer { pasteboard.releaseGlobally() }
        pasteboard.clearContents()
        pasteboard.setString(text, forType: .string)
        guard NSPerformService(newDocumentService, pasteboard) else {
            throw TesseraIntentError.serviceFailed
        }
        return .result()
    }
}
