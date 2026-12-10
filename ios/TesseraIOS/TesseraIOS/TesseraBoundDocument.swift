import Foundation
import Observation
import UIKit

struct DocumentSnapshot: Sendable, Equatable {
    var text: String
    var encoding: String
    var eol: String
    var exceptions: [EolException]
    var lossless: Bool

    init(
        text: String = "",
        encoding: String = "UTF-8",
        eol: String = "LF",
        exceptions: [EolException] = [],
        lossless: Bool = true
    ) {
        self.text = text
        self.encoding = encoding
        self.eol = eol
        self.exceptions = exceptions
        self.lossless = lossless
    }

    init(decoded: DecodedDocument) {
        self.text = decoded.text
        self.encoding = decoded.encoding
        self.eol = decoded.eol
        self.exceptions = decoded.exceptions
        self.lossless = decoded.lossless
    }

    var asDecoded: DecodedDocument {
        DecodedDocument(
            text: text,
            encoding: encoding,
            eol: eol,
            exceptions: exceptions,
            lossless: lossless
        )
    }
}

private final class LockedDocumentState: @unchecked Sendable {
    private let lock = NSLock()
    private var boundFile: SafeSaveBinding?
    private var snapshot = DocumentSnapshot()
    private var allowLossyOnce = false
    private var lastError: String?
    private var lastErrorWasLossy = false

    func readSnapshot() -> DocumentSnapshot {
        lock.withLock { snapshot }
    }

    func setSnapshot(_ next: DocumentSnapshot) {
        lock.withLock {
            snapshot = next
            allowLossyOnce = false
        }
    }

    func recordLoaded(_ result: BoundReadResult) {
        let loaded = DocumentSnapshot(decoded: result.decoded)
        lock.withLock {
            boundFile = result.binding
            snapshot = loaded
            allowLossyOnce = false
            lastError = nil
            lastErrorWasLossy = false
        }
    }

    func currentBinding() -> SafeSaveBinding? {
        lock.withLock { boundFile }
    }

    func setBinding(_ next: SafeSaveBinding) {
        lock.withLock {
            boundFile = next
        }
    }

    func requestLossySaveOnce() {
        lock.withLock {
            allowLossyOnce = true
        }
    }

    func consumeAllowLossyOnce() -> Bool {
        lock.withLock {
            let value = allowLossyOnce
            allowLossyOnce = false
            return value
        }
    }

    func recordError(_ error: Error) {
        let message = error.localizedDescription
        let isLossy: Bool
        if case .lossyEncoding = (error as? TesseraCoreError) {
            isLossy = true
        } else {
            isLossy = false
        }
        lock.withLock {
            lastError = message
            lastErrorWasLossy = isLossy
        }
    }

    func drainError() -> (String, Bool)? {
        lock.withLock {
            guard let current = lastError else { return nil }
            let wasLossy = lastErrorWasLossy
            lastError = nil
            lastErrorWasLossy = false
            return (current, wasLossy)
        }
    }
}

@MainActor
@Observable
final class TesseraDocumentModel {
    private(set) var text: String
    private(set) var encoding: String
    private(set) var eol: String
    private(set) var exceptions: [EolException]
    private(set) var lossless: Bool
    private(set) var openedLossy: Bool
    private(set) var revision: UInt64 = 0
    var lastError: String?
    var lastErrorWasLossy = false

    init(snapshot: DocumentSnapshot = DocumentSnapshot()) {
        self.text = snapshot.text
        self.encoding = snapshot.encoding
        self.eol = snapshot.eol
        self.exceptions = snapshot.exceptions
        self.lossless = snapshot.lossless
        self.openedLossy = !snapshot.lossless
    }

    var snapshot: DocumentSnapshot {
        DocumentSnapshot(
            text: text,
            encoding: encoding,
            eol: eol,
            exceptions: exceptions,
            lossless: lossless
        )
    }

    @discardableResult
    func applyTextEdit(_ newText: String) -> Bool {
        guard lossless, !newText.utf8.elementsEqual(text.utf8) else {
            return false
        }
        if !exceptions.isEmpty {
            exceptions = (try? TesseraCoreBridge.reconcileExceptions(
                from: text,
                to: newText,
                exceptions: exceptions
            )) ?? []
        }
        text = newText
        revision &+= 1
        return true
    }

    @discardableResult
    func applyTextAndExceptions(
        text updatedText: String,
        exceptions updatedExceptions: [EolException]
    ) -> Bool {
        guard lossless,
              (!updatedText.utf8.elementsEqual(text.utf8) || updatedExceptions != exceptions) else {
            return false
        }
        text = updatedText
        exceptions = updatedExceptions
        revision &+= 1
        return true
    }

    @discardableResult
    func setEncoding(_ newEncoding: String) -> Bool {
        guard lossless, newEncoding != encoding else {
            return false
        }
        encoding = newEncoding
        revision &+= 1
        return true
    }

    @discardableResult
    func setEol(_ newEol: String) -> Bool {
        guard lossless, (newEol != eol || !exceptions.isEmpty) else {
            return false
        }
        exceptions = []
        eol = newEol
        revision &+= 1
        return true
    }

    /// Converts character encoding to UTF-8 while keeping existing line breaks and initial lossy-decode lock.
    func convertToUtf8PreservingEols() -> Bool {
        guard !openedLossy else {
            return false
        }
        encoding = "UTF-8"
        lossless = true
        lastError = nil
        lastErrorWasLossy = false
        revision &+= 1
        return true
    }

    /// Unlocks overwriting a document that decoded lossily after explicit user confirmation.
    func confirmLossyDecodeOverwriteToUtf8() {
        encoding = "UTF-8"
        lossless = true
        openedLossy = false
        lastError = nil
        lastErrorWasLossy = false
        revision &+= 1
    }

    func applyLoaded(_ decoded: DecodedDocument) {
        text = decoded.text
        encoding = decoded.encoding
        eol = decoded.eol
        exceptions = decoded.exceptions
        lossless = decoded.lossless
        openedLossy = !decoded.lossless
        lastError = nil
        lastErrorWasLossy = false
        revision &+= 1
    }
}

/// `UIDocument` subclass routing reads and writes exclusively through `safe_save` bound identity checks.
final class TesseraBoundDocument: UIDocument, @unchecked Sendable {
    private let state = LockedDocumentState()
    @MainActor private var cachedModel: TesseraDocumentModel?

    @MainActor
    var model: TesseraDocumentModel {
        if let cachedModel {
            return cachedModel
        }
        let created = TesseraDocumentModel(snapshot: state.readSnapshot())
        cachedModel = created
        return created
    }

    @MainActor
    func syncFromState() {
        model.applyLoaded(state.readSnapshot().asDecoded)
        if let (error, wasLossy) = state.drainError() {
            model.lastError = error
            model.lastErrorWasLossy = wasLossy
        }
    }

    @MainActor
    func applyDecoded(_ decoded: DecodedDocument) {
        model.applyLoaded(decoded)
        state.setSnapshot(model.snapshot)
    }

    @MainActor
    @discardableResult
    func updateText(_ newText: String) -> Bool {
        guard model.applyTextEdit(newText) else {
            return false
        }
        state.setSnapshot(model.snapshot)
        updateChangeCount(.done)
        return true
    }

    @MainActor
    @discardableResult
    func applyReplaceAll(
        text: String,
        exceptions: [EolException],
        expectedRevision: UInt64
    ) -> Bool {
        guard model.revision == expectedRevision,
              model.applyTextAndExceptions(text: text, exceptions: exceptions) else {
            return false
        }
        state.setSnapshot(model.snapshot)
        updateChangeCount(.done)
        return true
    }

    @MainActor
    @discardableResult
    func applyLineTransform(
        text: String,
        exceptions: [EolException],
        expectedRevision: UInt64
    ) -> Bool {
        guard model.revision == expectedRevision,
              model.applyTextAndExceptions(text: text, exceptions: exceptions) else {
            return false
        }
        state.setSnapshot(model.snapshot)
        updateChangeCount(.done)
        return true
    }

    @MainActor
    @discardableResult
    func updateEncoding(_ newEncoding: String) -> Bool {
        guard model.setEncoding(newEncoding) else {
            return false
        }
        state.setSnapshot(model.snapshot)
        updateChangeCount(.done)
        return true
    }

    @MainActor
    @discardableResult
    func updateEol(_ newEol: String) -> Bool {
        guard model.setEol(newEol) else {
            return false
        }
        state.setSnapshot(model.snapshot)
        updateChangeCount(.done)
        return true
    }

    @MainActor
    @discardableResult
    func normalizeLineEndings() -> Bool {
        updateEol(model.eol)
    }

    @MainActor
    @discardableResult
    func convertToUtf8() -> Bool {
        guard model.convertToUtf8PreservingEols() else {
            return false
        }
        state.setSnapshot(model.snapshot)
        updateChangeCount(.done)
        return true
    }

    @MainActor
    func confirmLossyDecodeOverwriteToUtf8() {
        model.confirmLossyDecodeOverwriteToUtf8()
        state.setSnapshot(model.snapshot)
        updateChangeCount(.done)
    }

    @MainActor
    func allowLossySaveOnce() {
        state.requestLossySaveOnce()
        model.lastError = nil
        model.lastErrorWasLossy = false
    }

    @MainActor
    func discardChangesForClose() {
        updateChangeCount(.cleared)
        model.lastError = nil
        model.lastErrorWasLossy = false
    }

    @MainActor
    func exportCopy(to url: URL, convertToUtf8: Bool, allowLossy: Bool) throws {
        let current = model.snapshot
        let targetEncoding = convertToUtf8 ? "UTF-8" : current.encoding
        _ = try TesseraCoreBridge.writeBound(
            url: url,
            binding: nil,
            text: current.text,
            encoding: targetEncoding,
            eol: current.eol,
            exceptions: current.exceptions,
            allowLossy: convertToUtf8 ? false : allowLossy
        )
    }

    nonisolated override func read(from url: URL) throws {
        let scoped = url.startAccessingSecurityScopedResource()
        defer {
            if scoped {
                url.stopAccessingSecurityScopedResource()
            }
        }
        let result = try TesseraCoreBridge.readBound(url: url)
        state.recordLoaded(result)
    }

    nonisolated override func contents(forType typeName: String) throws -> Any {
        let current = state.readSnapshot()
        guard current.lossless else {
            throw TesseraCoreError.coreFailure(
                "Lossy-decoded document (\(current.encoding)) cannot overwrite original bytes; save a UTF-8 copy or confirm overwrite first."
            )
        }
        return current
    }

    nonisolated override func writeContents(
        _ contents: Any,
        andAttributes additionalFileAttributes: [AnyHashable: Any]?,
        safelyTo url: URL,
        for saveOperation: UIDocument.SaveOperation
    ) throws {
        let payload = (contents as? DocumentSnapshot) ?? state.readSnapshot()
        guard payload.lossless else {
            throw TesseraCoreError.coreFailure(
                "Lossy-decoded document (\(payload.encoding)) cannot overwrite original bytes; save a UTF-8 copy or confirm overwrite first."
            )
        }

        let scoped = url.startAccessingSecurityScopedResource()
        defer {
            if scoped {
                url.stopAccessingSecurityScopedResource()
            }
        }

        let existing = state.currentBinding()
        let allowLossy = state.consumeAllowLossyOnce()
        let updated = try TesseraCoreBridge.writeBound(
            url: url,
            binding: existing,
            text: payload.text,
            encoding: payload.encoding,
            eol: payload.eol,
            exceptions: payload.exceptions,
            allowLossy: allowLossy
        )
        state.setBinding(updated)
    }

    nonisolated override func handleError(_ error: Error, userInteractionPermitted: Bool) {
        state.recordError(error)
        super.handleError(error, userInteractionPermitted: userInteractionPermitted)
    }
}
