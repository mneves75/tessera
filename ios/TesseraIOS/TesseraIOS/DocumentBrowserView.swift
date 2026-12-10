import SwiftUI
import UIKit
import UniformTypeIdentifiers

struct DocumentBrowserView: UIViewControllerRepresentable {
    @Binding var incomingURL: URL?

    func makeUIViewController(context: Context) -> TesseraDocumentBrowserController {
        TesseraDocumentBrowserController(forOpening: nil)
    }

    func updateUIViewController(_ uiViewController: TesseraDocumentBrowserController, context: Context) {
        guard let url = incomingURL else { return }
        Task { @MainActor in
            incomingURL = nil
            uiViewController.openExternalURL(url)
        }
    }
}

final class TesseraDocumentBrowserController: UIDocumentBrowserViewController,
    UIDocumentBrowserViewControllerDelegate,
    UIDocumentPickerDelegate
{
    private var pendingConflictClose: (@MainActor () -> Void)?
    private var pendingExportTempURL: URL?

    override func viewDidLoad() {
        super.viewDidLoad()
        delegate = self
        allowsDocumentCreation = true
        allowsPickingMultipleItems = false
    }

    @MainActor
    func openExternalURL(_ url: URL) {
        revealDocument(at: url, importIfNeeded: true) { [weak self] revealedURL, error in
            let target = revealedURL ?? url
            let errorMessage = error?.localizedDescription
            Task { @MainActor [weak self] in
                guard let self else { return }
                if let errorMessage, revealedURL == nil {
                    self.presentAlert(title: "Unable to Open Document", message: errorMessage)
                    return
                }
                await self.presentDocument(at: target)
            }
        }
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
            self?.presentAlert(title: "Unable to Open Document", message: message)
        }
    }

    nonisolated func documentPicker(
        _ controller: UIDocumentPickerViewController,
        didPickDocumentsAt urls: [URL]
    ) {
        Task { @MainActor [weak self] in
            self?.cleanupExportTempFile()
            let onDone = self?.pendingConflictClose
            self?.pendingConflictClose = nil
            onDone?()
        }
    }

    nonisolated func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
        Task { @MainActor [weak self] in
            self?.cleanupExportTempFile()
            self?.pendingConflictClose = nil
        }
    }

    private struct DocumentBox: @unchecked Sendable {
        let value: TesseraBoundDocument
    }

    @MainActor
    private func presentDocument(at url: URL) async {
        let document = TesseraBoundDocument(fileURL: url)
        let opened = await document.open()
        document.syncFromState()
        guard opened else {
            presentAlert(
                title: "Open Failed",
                message: document.model.lastError ?? "Could not read \(url.lastPathComponent)."
            )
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

    @MainActor
    private func closeDocument(_ box: DocumentBox) async {
        let document = box.value
        if document.hasUnsavedChanges && document.model.lossless {
            let saved = await box.value.save(to: document.fileURL, for: .forOverwriting)
            document.syncFromState()
            if !saved {
                if document.model.lastErrorWasLossy {
                    presentLossySaveRecovery(for: box)
                } else {
                    presentConflictRecovery(for: box)
                }
                return
            }
        }

        let closed = await box.value.close()
        document.syncFromState()
        guard closed else {
            presentConflictRecovery(for: box)
            return
        }
        dismiss(animated: true)
    }

    @MainActor
    private func presentLossySaveRecovery(for box: DocumentBox) {
        let document = box.value
        let presenter = presentedViewController ?? self
        let alert = UIAlertController(
            title: "Characters Not Supported in \(document.model.encoding)",
            message: document.model.lastError ?? "Some characters cannot be saved losslessly in \(document.model.encoding).",
            preferredStyle: .alert
        )
        alert.addAction(UIAlertAction(title: "Convert to UTF-8 & Save", style: .default) { [weak self] _ in
            Task { @MainActor [weak self] in
                document.convertToUtf8()
                await self?.closeDocument(box)
            }
        })
        alert.addAction(UIAlertAction(title: "Save Anyway (Lossy)", style: .destructive) { [weak self] _ in
            Task { @MainActor [weak self] in
                document.allowLossySaveOnce()
                await self?.closeDocument(box)
            }
        })
        alert.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        presenter.present(alert, animated: true)
    }

    @MainActor
    private func presentConflictRecovery(for box: DocumentBox) {
        let document = box.value
        let presenter = presentedViewController ?? self
        let alert = UIAlertController(
            title: "Unable to Overwrite Original File",
            message: document.model.lastError ?? "The file changed on disk since it was opened.",
            preferredStyle: .alert
        )
        alert.addAction(UIAlertAction(title: "Save a Copy…", style: .default) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.exportCopyAndClose(box: box)
            }
        })
        alert.addAction(UIAlertAction(title: "Discard Changes & Close", style: .destructive) { [weak self] _ in
            Task { @MainActor [weak self] in
                document.discardChangesForClose()
                _ = await box.value.close()
                self?.dismiss(animated: true)
            }
        })
        alert.addAction(UIAlertAction(title: "Keep Editing", style: .cancel))
        presenter.present(alert, animated: true)
    }

    @MainActor
    private func exportCopyAndClose(box: DocumentBox) {
        let document = box.value
        let baseName = document.fileURL.deletingPathExtension().lastPathComponent
        let ext = document.fileURL.pathExtension.isEmpty ? "txt" : document.fileURL.pathExtension
        let copyURL = FileManager.default.temporaryDirectory
            .appendingPathComponent("\(baseName)-copy-\(UUID().uuidString)")
            .appendingPathExtension(ext)
        do {
            try document.exportUnsavedCopy(to: copyURL, allowLossy: true)
        } catch {
            presentAlert(title: "Export Failed", message: error.localizedDescription)
            return
        }

        pendingExportTempURL = copyURL
        pendingConflictClose = { [weak self] in
            Task { @MainActor [weak self] in
                document.discardChangesForClose()
                _ = await box.value.close()
                self?.dismiss(animated: true)
            }
        }
        let picker = UIDocumentPickerViewController(forExporting: [copyURL], asCopy: true)
        picker.delegate = self
        (presentedViewController ?? self).present(picker, animated: true)
    }

    @MainActor
    private func cleanupExportTempFile() {
        if let pendingExportTempURL {
            try? FileManager.default.removeItem(at: pendingExportTempURL)
            self.pendingExportTempURL = nil
        }
    }

    @MainActor
    private func presentAlert(title: String, message: String) {
        let presenter = presentedViewController ?? self
        let alert = UIAlertController(title: title, message: message, preferredStyle: .alert)
        alert.addAction(UIAlertAction(title: "OK", style: .default))
        presenter.present(alert, animated: true)
    }
}
