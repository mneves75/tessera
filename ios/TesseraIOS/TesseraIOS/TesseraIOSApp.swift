import SwiftUI

@main
struct TesseraIOSApp: App {
    var body: some Scene {
        DocumentGroup(newDocument: TesseraTextDocument()) { configuration in
            EditorScreen(
                document: configuration.$document,
                fileURL: configuration.fileURL
            )
        }

        DocumentGroupLaunchScene("Tessera") {
            NewDocumentButton("New Document")
        } background: {
            LinearGradient(
                colors: [Color(.systemBackground), Color.accentColor.opacity(0.08)],
                startPoint: .top,
                endPoint: .bottom
            )
        }
    }
}
