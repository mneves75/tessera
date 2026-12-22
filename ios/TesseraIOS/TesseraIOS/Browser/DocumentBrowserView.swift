import SwiftUI
import UIKit
import UniformTypeIdentifiers

@MainActor
final class SceneURLRelay {
    private(set) var pendingURLs: [URL] = []
    weak var browser: TesseraDocumentBrowserController?

    func attach(_ browser: TesseraDocumentBrowserController) {
        self.browser = browser
        guard !pendingURLs.isEmpty else { return }
        let batch = pendingURLs
        pendingURLs.removeAll()
        for url in batch {
            browser.openExternalURL(url)
        }
    }

    func handleIncomingURL(_ url: URL) {
        if let browser {
            browser.openExternalURL(url)
        } else {
            pendingURLs.append(url)
        }
    }
}

struct DocumentBrowserView: UIViewControllerRepresentable {
    let urlRelay: SceneURLRelay

    func makeUIViewController(context: Context) -> TesseraDocumentBrowserController {
        let controller = TesseraDocumentBrowserController(forOpening: nil)
        urlRelay.attach(controller)
        return controller
    }

    func updateUIViewController(_ uiViewController: TesseraDocumentBrowserController, context: Context) {
        if urlRelay.browser !== uiViewController {
            urlRelay.attach(uiViewController)
        }
    }
}

final class TesseraDocumentBrowserController: UIDocumentBrowserViewController,
    UIDocumentBrowserViewControllerDelegate,
    UIDocumentPickerDelegate
{
    private struct PendingExport {
        let picker: UIDocumentPickerViewController
        let directory: URL
        let onSuccess: (@MainActor () -> Void)?
    }

    private var pendingExport: PendingExport?
    private var isPreparingExportPresentation = false
    private(set) var queuedExternalURLs: [URL] = []
    private var isQueueRetryScheduled = false
    private var isOpeningDocument = false
    private var inFlightRevealSourceURL: URL?
    private var revealImportSuppressed = false
    private var pendingPostRevealImportSuppression: (source: URL, destination: URL)?
    private var openingIndicator: UIView?
    private var openingIndicatorTask: Task<Void, Never>?
    var revealDocumentOverride: ((URL, @escaping (URL?, Error?) -> Void) -> Void)?
    var presentDocumentOverride: (@MainActor (URL) async -> Void)?

    private static func canonicalFileURL(_ url: URL) -> URL {
        url.resolvingSymlinksInPath().standardizedFileURL
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        delegate = self
        allowsDocumentCreation = true
        allowsPickingMultipleItems = false
        localizedCreateDocumentActionTitle = "New Text File"
        view.tintColor = .tesseraAccent
    }

    @MainActor
    func openExternalURL(_ url: URL) {
        if isOpeningDocument || presentedViewController != nil {
            enqueueExternalURL(url)
            return
        }
        let canonicalSource = Self.canonicalFileURL(url)
        isOpeningDocument = true
        inFlightRevealSourceURL = canonicalSource
        revealImportSuppressed = false
        pendingPostRevealImportSuppression = nil

        let completion: (URL?, Error?) -> Void = { [weak self] revealedURL, error in
            let target = revealedURL ?? url
            let didReveal = revealedURL != nil
            let errorMessage = error?.localizedDescription
            Task { @MainActor [weak self] in
                guard let self else { return }
                let wasSuppressed = self.revealImportSuppressed
                self.inFlightRevealSourceURL = nil
                self.revealImportSuppressed = false
                if let errorMessage, !didReveal {
                    self.pendingPostRevealImportSuppression = nil
                    self.isOpeningDocument = false
                    self.presentAlert(title: "Unable to Open Document", message: errorMessage) { [weak self] in
                        self?.drainQueuedExternalURLs()
                    }
                    return
                }
                let canonicalTarget = Self.canonicalFileURL(target)
                if !wasSuppressed && didReveal {
                    self.pendingPostRevealImportSuppression = (source: canonicalSource, destination: canonicalTarget)
                } else {
                    self.pendingPostRevealImportSuppression = nil
                }
                self.isOpeningDocument = false
                await self.presentDocument(at: target)
            }
        }
        if let revealDocumentOverride {
            revealDocumentOverride(url, completion)
        } else {
            revealDocument(at: url, importIfNeeded: true, completion: completion)
        }
    }

    @MainActor
    private func enqueueExternalURL(_ url: URL) {
        let canonical = Self.canonicalFileURL(url)
        if !queuedExternalURLs.contains(where: { Self.canonicalFileURL($0) == canonical }) {
            queuedExternalURLs.append(url)
        }
        if presentedViewController?.isBeingDismissed == true {
            drainQueuedExternalURLs()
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
            await self?.handleImportedDocument(sourceURL: sourceURL, destinationURL: destinationURL)
        }
    }

    @MainActor
    func handleImportedDocument(sourceURL: URL, destinationURL: URL) async {
        let canonicalSource = Self.canonicalFileURL(sourceURL)
        let canonicalDest = Self.canonicalFileURL(destinationURL)
        if inFlightRevealSourceURL == canonicalSource {
            revealImportSuppressed = true
            return
        }
        if let pending = pendingPostRevealImportSuppression,
           pending.source == canonicalSource || pending.destination == canonicalDest {
            pendingPostRevealImportSuppression = nil
            return
        }
        await presentDocument(at: destinationURL)
    }

    nonisolated func documentBrowser(
        _ controller: UIDocumentBrowserViewController,
        failedToImportDocumentAt documentURL: URL,
        error: Error?
    ) {
        let message = error?.localizedDescription ?? "An unknown file error occurred."
        Task { @MainActor [weak self] in
            self?.presentAlert(title: "Unable to Open Document", message: message) { [weak self] in
                self?.drainQueuedExternalURLs()
            }
        }
    }

    nonisolated func documentPicker(
        _ controller: UIDocumentPickerViewController,
        didPickDocumentsAt urls: [URL]
    ) {
        let id = ObjectIdentifier(controller)
        Task { @MainActor [weak self] in
            self?.finishExport(id, succeeded: !urls.isEmpty)
        }
    }

    nonisolated func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
        let id = ObjectIdentifier(controller)
        Task { @MainActor [weak self] in
            self?.finishExport(id, succeeded: false)
        }
    }

    @MainActor
    private func finishExport(_ id: ObjectIdentifier, succeeded: Bool) {
        guard let pendingExport, ObjectIdentifier(pendingExport.picker) == id else { return }
        self.pendingExport = nil
        try? FileManager.default.removeItem(at: pendingExport.directory)
        if succeeded { pendingExport.onSuccess?() }
    }

    @MainActor
    private func presentDocument(at url: URL) async {
        if isOpeningDocument || presentedViewController != nil {
            enqueueExternalURL(url)
            return
        }
        if let presentDocumentOverride {
            await presentDocumentOverride(url)
            return
        }

        isOpeningDocument = true
        showOpeningIndicator(named: url.lastPathComponent)
        let document = TesseraBoundDocument(fileURL: url)
        let opened = await document.open()
        document.syncFromState()
        hideOpeningIndicator()
        isOpeningDocument = false
        guard opened else {
            presentAlert(
                title: "Open Failed",
                message: document.model.issue?.message ?? "Could not read \(url.lastPathComponent)."
            ) { [weak self] in
                self?.drainQueuedExternalURLs()
            }
            return
        }

        let editor = EditorScreen(
            document: document,
            onExportUtf8Copy: { [weak self] in
                Task { @MainActor [weak self] in
                    self?.exportCopy(
                        document: document,
                        version: document.model.version,
                        convertToUtf8: true,
                        allowLossy: false,
                        discardAndCloseOnSuccess: false
                    )
                }
            },
            onSaveAndClose: { [weak self] in
                Task { @MainActor [weak self] in
                    await self?.closeDocument(document)
                }
            }
        )
        let hosting = UIHostingController(rootView: editor)
        let nav = UINavigationController(rootViewController: hosting)
        nav.modalPresentationStyle = .fullScreen
        nav.view.tintColor = .tesseraAccent
        present(nav, animated: true)
    }

    /// Floats a spinner over the browser while a document loads. It is an overlay, so nothing in
    /// the browser moves, and it waits a moment so a fast open does not flash it.
    @MainActor
    private func showOpeningIndicator(named name: String) {
        hideOpeningIndicator()
        openingIndicatorTask = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .milliseconds(250))
            guard !Task.isCancelled, let self else { return }

            let spinner = UIActivityIndicatorView(style: .medium)
            spinner.startAnimating()
            let label = UILabel()
            label.text = "Opening…"
            label.font = .preferredFont(forTextStyle: .subheadline)
            label.adjustsFontForContentSizeCategory = true
            label.textColor = .label
            let stack = UIStackView(arrangedSubviews: [spinner, label])
            stack.axis = .horizontal
            stack.alignment = .center
            stack.spacing = 10
            stack.translatesAutoresizingMaskIntoConstraints = false

            let card = UIVisualEffectView(effect: UIBlurEffect(style: .systemMaterial))
            card.layer.cornerRadius = 12
            card.layer.cornerCurve = .continuous
            card.clipsToBounds = true
            card.isUserInteractionEnabled = false
            card.isAccessibilityElement = true
            card.accessibilityLabel = "Opening \(name)"
            card.translatesAutoresizingMaskIntoConstraints = false
            card.contentView.addSubview(stack)
            self.view.addSubview(card)
            NSLayoutConstraint.activate([
                stack.topAnchor.constraint(equalTo: card.contentView.topAnchor, constant: 14),
                stack.bottomAnchor.constraint(equalTo: card.contentView.bottomAnchor, constant: -14),
                stack.leadingAnchor.constraint(equalTo: card.contentView.leadingAnchor, constant: 18),
                stack.trailingAnchor.constraint(equalTo: card.contentView.trailingAnchor, constant: -18),
                card.centerXAnchor.constraint(equalTo: self.view.centerXAnchor),
                card.centerYAnchor.constraint(equalTo: self.view.centerYAnchor),
                card.leadingAnchor.constraint(greaterThanOrEqualTo: self.view.leadingAnchor, constant: 20),
            ])
            self.openingIndicator = card
            UIAccessibility.post(notification: .announcement, argument: "Opening \(name)")
        }
    }

    @MainActor
    private func hideOpeningIndicator() {
        openingIndicatorTask?.cancel()
        openingIndicatorTask = nil
        openingIndicator?.removeFromSuperview()
        openingIndicator = nil
    }

    @MainActor
    private func closeDocument(
        _ document: TesseraBoundDocument,
        discarding version: TesseraDocumentModel.Version? = nil
    ) async {
        switch await document.closeForEditor(discarding: version) {
        case .closed:
            dismissEditorAndDrainQueue()
        case .saveFailed:
            if document.model.issue?.kind == .lossy {
                presentLossySaveRecovery(for: document)
            } else {
                presentConflictRecovery(for: document)
            }
        case .keptOpen:
            break
        }
    }

    @MainActor
    private func presentLossySaveRecovery(for document: TesseraBoundDocument) {
        let version = document.model.version
        let presenter = presentedViewController ?? self
        let bomTarget: String? = switch document.model.encoding {
        case "UTF-8": "UTF-8 BOM"
        case "UTF-16 LE No BOM": "UTF-16 LE"
        case "UTF-16 BE No BOM": "UTF-16 BE"
        default: nil
        }
        let isBomlessUtf16 = document.model.encoding == "UTF-16 LE No BOM"
            || document.model.encoding == "UTF-16 BE No BOM"
        let title = isBomlessUtf16
            ? "Encoding Cannot Be Reopened Without BOM"
            : "Encoding May Not Reopen Losslessly (\(document.model.encoding))"
        let alert = UIAlertController(
            title: title,
            message: document.model.issue?.message ?? "Some characters cannot be saved losslessly in \(document.model.encoding).",
            preferredStyle: .alert
        )
        if let bomTarget {
            alert.addAction(UIAlertAction(title: "Add BOM (\(bomTarget)) & Save", style: .default) { [weak self] _ in
                Task { @MainActor [weak self] in
                    if document.acceptsRecovery(for: version), document.updateEncoding(bomTarget) {
                        await self?.closeDocument(document)
                    }
                }
            })
        }
        if document.model.encoding != "UTF-8" {
            alert.addAction(UIAlertAction(title: "Convert to UTF-8 & Save", style: .default) { [weak self] _ in
                Task { @MainActor [weak self] in
                    if document.acceptsRecovery(for: version), document.convertToUtf8() {
                        await self?.closeDocument(document)
                    }
                }
            })
        }
        alert.addAction(UIAlertAction(title: isBomlessUtf16 ? "Save Anyway (No BOM)" : "Save Anyway (Lossy)", style: .destructive) { [weak self] _ in
            Task { @MainActor [weak self] in
                guard document.allowLossySaveOnce(for: version) else { return }
                await self?.closeDocument(document)
            }
        })
        alert.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        presenter.present(alert, animated: true)
    }

    @MainActor
    private func presentConflictRecovery(for document: TesseraBoundDocument) {
        let version = document.model.version
        let presenter = presentedViewController ?? self
        let isDirNotWritable = document.model.issue?.kind == .directoryNotWritable
        let title = isDirNotWritable
            ? "Folder Does Not Allow Safe Save"
            : "Unable to Overwrite Original File"
        let defaultMessage = isDirNotWritable
            ? "This location does not allow creating a safe staging file. Save a copy elsewhere to keep your edits."
            : "The file changed on disk since it was opened."
        let alert = UIAlertController(
            title: title,
            message: document.model.issue?.message ?? defaultMessage,
            preferredStyle: .alert
        )
        alert.addAction(UIAlertAction(title: "Save a Copy…", style: .default) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.exportCopy(
                    document: document,
                    version: version,
                    convertToUtf8: false,
                    allowLossy: false,
                    discardAndCloseOnSuccess: true
                )
            }
        })
        alert.addAction(UIAlertAction(title: "Discard Changes & Close", style: .destructive) { [weak self] _ in
            Task { @MainActor [weak self] in
                await self?.closeDocument(document, discarding: version)
            }
        })
        alert.addAction(UIAlertAction(title: "Keep Editing", style: .cancel))
        presenter.present(alert, animated: true)
    }

    nonisolated static func boundedExportFileName(for sourceURL: URL, maxUtf8Bytes: Int = 200) -> String {
        let rawExt = sourceURL.pathExtension
        let boundedExt = truncateUtf8Prefix(rawExt.isEmpty ? "txt" : rawExt, maxBytes: 32)
        let suffix = boundedExt.isEmpty ? "" : ".\(boundedExt)"
        let rawStem = sourceURL.deletingPathExtension().lastPathComponent
        let stemBudget = max(1, maxUtf8Bytes - suffix.utf8.count)
        let boundedStem = truncateUtf8Prefix(rawStem, maxBytes: stemBudget)
        let safeStem = boundedStem.isEmpty ? "document" : boundedStem
        return "\(safeStem)\(suffix)"
    }

    private nonisolated static func truncateUtf8Prefix(_ string: String, maxBytes: Int) -> String {
        guard maxBytes > 0 else { return "" }
        var byteCount = 0
        var end = string.unicodeScalars.startIndex
        for idx in string.unicodeScalars.indices {
            let scalarLen = string.unicodeScalars[idx].utf8.count
            if byteCount + scalarLen > maxBytes {
                break
            }
            byteCount += scalarLen
            end = string.unicodeScalars.index(after: idx)
        }
        return String(string.unicodeScalars[..<end])
    }

    @MainActor
    private func exportCopy(
        document: TesseraBoundDocument,
        version: TesseraDocumentModel.Version,
        convertToUtf8: Bool,
        allowLossy: Bool,
        discardAndCloseOnSuccess: Bool,
        encodingOverride: String? = nil
    ) {
        guard pendingExport == nil,
              !isPreparingExportPresentation,
              document.acceptsRecovery(for: version) else {
            return
        }
        let exportDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("tessera-export-\(UUID().uuidString)", isDirectory: true)
        let copyURL = exportDir.appendingPathComponent(Self.boundedExportFileName(for: document.fileURL))
        do {
            try FileManager.default.createDirectory(at: exportDir, withIntermediateDirectories: true)
            try document.exportCopy(
                to: copyURL,
                convertToUtf8: convertToUtf8,
                allowLossy: allowLossy,
                encodingOverride: encodingOverride
            )
        } catch TesseraCoreError.lossyEncoding(let message) {
            try? FileManager.default.removeItem(at: exportDir)
            let failedEncoding = encodingOverride ?? (convertToUtf8 ? "UTF-8" : document.model.encoding)
            presentLossyExportPrompt(
                document: document,
                version: version,
                message: message,
                failedEncoding: failedEncoding,
                discardAndCloseOnSuccess: discardAndCloseOnSuccess
            )
            return
        } catch {
            try? FileManager.default.removeItem(at: exportDir)
            presentAlert(title: "Export Failed", message: error.localizedDescription)
            return
        }

        let picker = UIDocumentPickerViewController(forExporting: [copyURL], asCopy: true)
        picker.delegate = self
        let onSuccess: @MainActor () -> Void = { [weak self] in
            Task { @MainActor [weak self] in
                await self?.closeDocument(document, discarding: version)
            }
        }
        isPreparingExportPresentation = true
        presentExportPicker(
            picker,
            exportDir: exportDir,
            onSuccess: discardAndCloseOnSuccess ? onSuccess : nil
        )
    }

    var hasPendingExport: Bool {
        pendingExport != nil || isPreparingExportPresentation
    }

    @MainActor
    func cleanupFailedExportPresentation(directory: URL) {
        isPreparingExportPresentation = false
        if pendingExport?.directory == directory {
            pendingExport = nil
        }
        try? FileManager.default.removeItem(at: directory)
    }

    @MainActor
    func tryPresentExportPickerForTesting(
        _ picker: UIDocumentPickerViewController,
        exportDir: URL
    ) {
        isPreparingExportPresentation = true
        presentExportPicker(picker, exportDir: exportDir, onSuccess: nil, attemptsRemaining: 0)
    }

    @MainActor
    private func activePresenterForExport() -> (presenter: UIViewController, pendingDismissal: UIViewController?) {
        var current: UIViewController = self
        while let next = current.presentedViewController {
            if next.isBeingDismissed {
                return (current, next)
            }
            current = next
        }
        return (current, current.isBeingDismissed ? current : nil)
    }

    @MainActor
    private func presentExportPicker(
        _ picker: UIDocumentPickerViewController,
        exportDir: URL,
        onSuccess: (@MainActor () -> Void)?,
        attemptsRemaining: Int = 6
    ) {
        let (presenter, pendingDismissal) = activePresenterForExport()
        if let pendingDismissal {
            if attemptsRemaining <= 0 {
                cleanupFailedExportPresentation(directory: exportDir)
                presentAlert(
                    title: "Export Failed",
                    message: "Unable to present the export picker while another view is dismissing."
                )
                return
            }
            if let coordinator = pendingDismissal.transitionCoordinator {
                coordinator.animate(alongsideTransition: nil) { [weak self] _ in
                    Task { @MainActor [weak self] in
                        self?.presentExportPicker(
                            picker,
                            exportDir: exportDir,
                            onSuccess: onSuccess,
                            attemptsRemaining: attemptsRemaining - 1
                        )
                    }
                }
            } else {
                Task { @MainActor [weak self] in
                    try? await Task.sleep(for: .milliseconds(120))
                    self?.presentExportPicker(
                        picker,
                        exportDir: exportDir,
                        onSuccess: onSuccess,
                        attemptsRemaining: attemptsRemaining - 1
                    )
                }
            }
            return
        }

        isPreparingExportPresentation = false
        pendingExport = PendingExport(
            picker: picker,
            directory: exportDir,
            onSuccess: onSuccess
        )
        presenter.present(picker, animated: true)
        if picker.presentingViewController == nil {
            cleanupFailedExportPresentation(directory: exportDir)
            presentAlert(
                title: "Export Failed",
                message: "Unable to present the export picker in the current window state."
            )
        }
    }

    @MainActor
    private func presentLossyExportPrompt(
        document: TesseraBoundDocument,
        version: TesseraDocumentModel.Version,
        message: String,
        failedEncoding: String,
        discardAndCloseOnSuccess: Bool
    ) {
        let presenter = presentedViewController ?? self
        let useUtf8Bom = failedEncoding == "UTF-8"
        let alert = UIAlertController(
            title: useUtf8Bom ? "Save Copy as UTF-8 BOM?" : "Save Copy as UTF-8?",
            message: useUtf8Bom
                ? "\(message) Exporting with a UTF-8 BOM preserves exact text on reopen."
                : "\(message) Exporting in UTF-8 preserves all characters and line endings.",
            preferredStyle: .alert
        )
        alert.addAction(UIAlertAction(
            title: useUtf8Bom ? "Save Copy as UTF-8 BOM" : "Save Copy as UTF-8",
            style: .default
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.exportCopy(
                    document: document,
                    version: version,
                    convertToUtf8: !useUtf8Bom,
                    allowLossy: false,
                    discardAndCloseOnSuccess: discardAndCloseOnSuccess,
                    encodingOverride: useUtf8Bom ? "UTF-8 BOM" : nil
                )
            }
        })
        alert.addAction(UIAlertAction(title: "Save Copy Anyway (Lossy)", style: .destructive) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.exportCopy(
                    document: document,
                    version: version,
                    convertToUtf8: false,
                    allowLossy: true,
                    discardAndCloseOnSuccess: discardAndCloseOnSuccess
                )
            }
        })
        alert.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        presenter.present(alert, animated: true)
    }

    @MainActor
    private func dismissEditorAndDrainQueue() {
        pendingPostRevealImportSuppression = nil
        dismiss(animated: true) { [weak self] in
            Task { @MainActor [weak self] in
                self?.drainQueuedExternalURLs()
            }
        }
    }

    @MainActor
    private func drainQueuedExternalURLs() {
        guard !isOpeningDocument, !queuedExternalURLs.isEmpty else {
            return
        }
        if let presented = presentedViewController {
            if presented.isBeingDismissed && !isQueueRetryScheduled {
                isQueueRetryScheduled = true
                Task { @MainActor [weak self] in
                    try? await Task.sleep(for: .milliseconds(350))
                    guard let self else { return }
                    self.isQueueRetryScheduled = false
                    self.drainQueuedExternalURLs()
                }
            }
            return
        }
        let nextURL = queuedExternalURLs.removeFirst()
        openExternalURL(nextURL)
    }

    @MainActor
    private func presentAlert(title: String, message: String, onDismiss: (@MainActor () -> Void)? = nil) {
        let presenter = presentedViewController ?? self
        let alert = UIAlertController(title: title, message: message, preferredStyle: .alert)
        alert.addAction(UIAlertAction(title: "OK", style: .default) { _ in
            if let onDismiss {
                Task { @MainActor in
                    onDismiss()
                }
            }
        })
        presenter.present(alert, animated: true)
    }
}
