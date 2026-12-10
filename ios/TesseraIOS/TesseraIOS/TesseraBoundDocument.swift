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
    private var lastError: String?

    func readSnapshot() -> DocumentSnapshot {
        lock.withLock { snapshot }
    }

    func setSnapshot(_ next: DocumentSnapshot) {
        lock.withLock {
            snapshot = next
        }
    }

    func recordLoaded(_ result: BoundReadResult) {
        let loaded = DocumentSnapshot(decoded: result.decoded)
        lock.withLock {
            boundFile = result.binding
            snapshot = loaded
            lastError = nil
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

    func recordError(_ message: String) {
        lock.withLock {
            lastError = message
        }
    }

    func drainError() -> String? {
        lock.withLock {
            let current = lastError
            lastError = nil
            return current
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
    var lastError: String?

    init(snapshot: DocumentSnapshot = DocumentSnapshot()) {
        self.text = snapshot.text
        self.encoding = snapshot.encoding
        self.eol = snapshot.eol
        self.exceptions = snapshot.exceptions
        self.lossless = snapshot.lossless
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
        guard lossless, newText != text else {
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
        return true
    }

    @discardableResult
    func setEncoding(_ newEncoding: String) -> Bool {
        guard lossless, newEncoding != encoding else {
            return false
        }
        encoding = newEncoding
        return true
    }

    @discardableResult
    func setEol(_ newEol: String) -> Bool {
        guard lossless, newEol != eol else {
            return false
        }
        exceptions = []
        eol = newEol
        return true
    }

    func convertToUtf8() {
        encoding = "UTF-8"
        exceptions = []
        lossless = true
    }

    func applyLoaded(_ decoded: DecodedDocument) {
        text = decoded.text
        encoding = decoded.encoding
        eol = decoded.eol
        exceptions = decoded.exceptions
        lossless = decoded.lossless
        lastError = nil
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
        if let error = state.drainError() {
            model.lastError = error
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
    func convertToUtf8() {
        model.convertToUtf8()
        state.setSnapshot(model.snapshot)
        updateChangeCount(.done)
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
                "Lossy-decoded document (\(current.encoding)) cannot overwrite original bytes; convert to UTF-8 first."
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
                "Lossy-decoded document (\(payload.encoding)) cannot overwrite original bytes; convert to UTF-8 first."
            )
        }

        let scoped = url.startAccessingSecurityScopedResource()
        defer {
            if scoped {
                url.stopAccessingSecurityScopedResource()
            }
        }

        let existing = state.currentBinding()
        let updated = try TesseraCoreBridge.writeBound(
            url: url,
            binding: existing,
            text: payload.text,
            encoding: payload.encoding,
            eol: payload.eol,
            exceptions: payload.exceptions
        )
        state.setBinding(updated)
    }

    nonisolated override func handleError(_ error: Error, userInteractionPermitted: Bool) {
        state.recordError(error.localizedDescription)
        super.handleError(error, userInteractionPermitted: userInteractionPermitted)
    }
}
