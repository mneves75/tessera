import SwiftUI
import UIKit
import UniformTypeIdentifiers

struct DocumentBrowserView: UIViewControllerRepresentable {
    func makeUIViewController(context: Context) -> TesseraDocumentBrowserController {
        TesseraDocumentBrowserController(forOpening: nil)
    }

    func updateUIViewController(_ uiViewController: TesseraDocumentBrowserController, context: Context) {}
}

final class TesseraDocumentBrowserController: UIDocumentBrowserViewController, UIDocumentBrowserViewControllerDelegate {
    override func viewDidLoad() {
        super.viewDidLoad()
        delegate = self
        allowsDocumentCreation = true
        allowsPickingMultipleItems = false
    }

    nonisolated func documentBrowser(
        _ controller: UIDocumentBrowserViewController,
        didRequestDocumentCreationWithHandler importHandler: @escaping (URL?, UIDocumentBrowserViewController.ImportMode) -> Void
    ) {
        let tempURL = FileManager.default.temporaryDirectory
            .appendingPathComponent("Untitled-\(UUID().uuidString)")
            .appendingPathExtension("txt")
        do {
            _ = try TesseraCoreBridge.writeBound(
                url: tempURL,
                binding: nil,
                text: "",
                encoding: "UTF-8",
                eol: "LF"
            )
            importHandler(tempURL, .move)
        } catch {
            importHandler(nil, .none)
        }
    }

    nonisolated func documentBrowser(
        _ controller: UIDocumentBrowserViewController,
        didPickDocumentsAt documentURLs: [URL]
    ) {
        guard let sourceURL = documentURLs.first else { return }
        Task { @MainActor [weak self] in
            await self?.presentDocument(at: sourceURL)
        }
    }

    nonisolated func documentBrowser(
        _ controller: UIDocumentBrowserViewController,
        didImportDocumentAt sourceURL: URL,
        toDestinationURL destinationURL: URL
    ) {
        Task { @MainActor [weak self] in
            await self?.presentDocument(at: destinationURL)
        }
    }

    nonisolated func documentBrowser(
        _ controller: UIDocumentBrowserViewController,
        failedToImportDocumentAt documentURL: URL,
        error: Error?
    ) {
        let message = error?.localizedDescription ?? "An unknown file error occurred."
        Task { @MainActor [weak self] in
            guard let self else { return }
            let alert = UIAlertController(
                title: "Unable to Open Document",
                message: message,
                preferredStyle: .alert
            )
            alert.addAction(UIAlertAction(title: "OK", style: .default))
            self.present(alert, animated: true)
        }
    }

    @MainActor
    private func presentDocument(at url: URL) async {
        let document = TesseraBoundDocument(fileURL: url)
        let opened = await document.open()
        document.syncFromState()
        guard opened else {
            let alert = UIAlertController(
                title: "Open Failed",
                message: document.model.lastError ?? "Could not read \(url.lastPathComponent).",
                preferredStyle: .alert
            )
            alert.addAction(UIAlertAction(title: "OK", style: .default))
            present(alert, animated: true)
            return
        }

        let docBox = DocumentBox(value: document)
        let editor = EditorScreen(
            document: document,
            onSaveAndClose: { [weak self] in
                Task { @MainActor [weak self] in
                    await self?.closeDocument(docBox)
                }
            }
        )
        let hosting = UIHostingController(rootView: editor)
        let nav = UINavigationController(rootViewController: hosting)
        nav.modalPresentationStyle = .fullScreen
        present(nav, animated: true)
    }

    private struct DocumentBox: @unchecked Sendable {
        let value: TesseraBoundDocument
    }

    @MainActor
    private func closeDocument(_ box: DocumentBox) async {
        let document = box.value
        if document.hasUnsavedChanges && document.model.lossless {
            let saved = await box.value.save(to: document.fileURL, for: .forOverwriting)
            document.syncFromState()
            guard saved else {
                if document.model.lastError == nil {
                    document.model.lastError = "Save refused because the file changed on disk."
                }
                return
            }
        }

        let closed = await box.value.close()
        document.syncFromState()
        guard closed else {
            if document.model.lastError == nil {
                document.model.lastError = "Could not close document cleanly."
            }
            return
        }
        dismiss(animated: true)
    }
}
