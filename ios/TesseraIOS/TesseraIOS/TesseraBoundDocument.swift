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

private struct VersionedSavePayload: Sendable {
    let snapshot: DocumentSnapshot
    let loadGeneration: UInt64
}

enum ReplaceApplyStatus: Sendable, Equatable {
    case applied
    case unchanged
    case staleRevision
}

struct CanvasEditResult: Sendable, Equatable {
    let accepted: Bool
    let changed: Bool
    let widenedLocation: Int
    let widenedLength: Int
    let normalizedReplacement: String
    let priorExceptions: [EolException]
    let updatedText: String
    let updatedExceptions: [EolException]
    let updatedRevision: UInt64
    let requiresExplicitTextStorageSync: Bool

    static let rejected = CanvasEditResult(
        accepted: false,
        changed: false,
        widenedLocation: 0,
        widenedLength: 0,
        normalizedReplacement: "",
        priorExceptions: [],
        updatedText: "",
        updatedExceptions: [],
        updatedRevision: 0,
        requiresExplicitTextStorageSync: false
    )
}

private final class WeakDocumentRef: @unchecked Sendable {
    weak var document: TesseraBoundDocument?

    init(_ document: TesseraBoundDocument) {
        self.document = document
    }
}

private final class LockedDocumentState: @unchecked Sendable {
    private let lock = NSLock()
    private var boundFile: SafeSaveBinding?
    private var snapshot = DocumentSnapshot()
    private var loadGeneration: UInt64 = 0
    private var allowLossyOnce = false
    private var lastError: String?
    private var lastErrorWasLossy = false

    func readSnapshot() -> DocumentSnapshot {
        lock.withLock { snapshot }
    }

    func readLoadedState() -> (snapshot: DocumentSnapshot, generation: UInt64) {
        lock.withLock { (snapshot, loadGeneration) }
    }

    func currentLoadGeneration() -> UInt64 {
        lock.withLock { loadGeneration }
    }

    func setSnapshot(_ next: DocumentSnapshot) {
        lock.withLock {
            snapshot = next
            allowLossyOnce = false
        }
    }

    func setSnapshot(_ next: DocumentSnapshot, expectedLoadGeneration: UInt64) -> Bool {
        lock.withLock {
            guard loadGeneration == expectedLoadGeneration else {
                return false
            }
            snapshot = next
            allowLossyOnce = false
            return true
        }
    }

    func recordLoaded(_ result: BoundReadResult) {
        let loaded = DocumentSnapshot(decoded: result.decoded)
        lock.withLock {
            boundFile = result.binding
            snapshot = loaded
            loadGeneration &+= 1
            allowLossyOnce = false
            lastError = nil
            lastErrorWasLossy = false
        }
    }

    func currentBinding() -> SafeSaveBinding? {
        lock.withLock { boundFile }
    }

    func bindingForSave(expectedLoadGeneration: UInt64) -> (binding: SafeSaveBinding?, allowLossy: Bool)? {
        lock.withLock {
            guard loadGeneration == expectedLoadGeneration else {
                return nil
            }
            let allowLossy = allowLossyOnce
            allowLossyOnce = false
            return (boundFile, allowLossy)
        }
    }

    func setBinding(_ next: SafeSaveBinding) {
        lock.withLock {
            boundFile = next
        }
    }

    func setBinding(_ next: SafeSaveBinding, expectedLoadGeneration: UInt64) {
        lock.withLock {
            guard loadGeneration == expectedLoadGeneration else {
                return
            }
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
    private(set) var syncedLoadGeneration: UInt64
    private(set) var revision: UInt64 = 0
    var isClosing = false
    var lastError: String?
    var lastErrorWasLossy = false

    init(snapshot: DocumentSnapshot = DocumentSnapshot(), loadGeneration: UInt64 = 0) {
        self.text = snapshot.text
        self.encoding = snapshot.encoding
        self.eol = snapshot.eol
        self.exceptions = snapshot.exceptions
        self.lossless = snapshot.lossless
        self.openedLossy = !snapshot.lossless
        self.syncedLoadGeneration = loadGeneration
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
        guard lossless else {
            return false
        }
        if newText.containsCarriageReturnCodeUnit {
            let oldUtf8 = Array(text.utf8)
            let newUtf8 = Array(newText.utf8)
            var prefix = 0
            while prefix < oldUtf8.count && prefix < newUtf8.count && oldUtf8[prefix] == newUtf8[prefix] {
                prefix += 1
            }
            while prefix > 0 && (!isUtf8Boundary(oldUtf8, at: prefix) || !isUtf8Boundary(newUtf8, at: prefix)) {
                prefix -= 1
            }
            let maxSuffix = min(oldUtf8.count - prefix, newUtf8.count - prefix)
            var suffix = 0
            while suffix < maxSuffix && oldUtf8[oldUtf8.count - 1 - suffix] == newUtf8[newUtf8.count - 1 - suffix] {
                suffix += 1
            }
            while suffix > 0 && (
                !isUtf8Boundary(oldUtf8, at: oldUtf8.count - suffix)
                || !isUtf8Boundary(newUtf8, at: newUtf8.count - suffix)
            ) {
                suffix -= 1
            }
            let endIdx = oldUtf8.count - suffix
            let newEndIdx = newUtf8.count - suffix
            let insertedStr = String(decoding: newUtf8[prefix..<newEndIdx], as: UTF8.self)
            let hasBreakBefore = prefix > 0 && oldUtf8[prefix - 1] == 0x0A
            let hasBreakAfter = endIdx < oldUtf8.count && oldUtf8[endIdx] == 0x0A
            if let transformed = try? TesseraCoreBridge.reconcileRangeEdit(
                byteStart: prefix,
                byteEnd: endIdx,
                replacement: insertedStr,
                eol: eol,
                exceptions: exceptions,
                preserveBreaks: true,
                hasBreakBefore: hasBreakBefore,
                hasBreakAfter: hasBreakAfter
            ) {
                let prefixStr = String(decoding: oldUtf8[..<(prefix - transformed.widenBefore)], as: UTF8.self)
                let suffixStr = String(decoding: oldUtf8[(endIdx + transformed.widenAfter)...], as: UTF8.self)
                return applyTextAndExceptions(
                    text: prefixStr + transformed.text + suffixStr,
                    exceptions: transformed.exceptions
                )
            }
            return applyTextEdit(newText.normalizedToLF)
        }
        guard !newText.utf8.elementsEqual(text.utf8) else {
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

    func applyUtf16RangeEdit(
        location: Int,
        length: Int,
        replacement: String,
        preserveBreaks: Bool = false
    ) -> CanvasEditResult {
        guard lossless, location >= 0, length >= 0 else {
            return .rejected
        }
        // Validate against Unicode scalars rather than extended grapheme clusters so decomposed
        // combining marks remain editable while UTF-16 surrogate pairs are never split.
        guard let u16Start = text.utf16.index(text.utf16.startIndex, offsetBy: location, limitedBy: text.utf16.endIndex),
              let u16End = text.utf16.index(u16Start, offsetBy: length, limitedBy: text.utf16.endIndex),
              let start = u16Start.samePosition(in: text.unicodeScalars),
              let end = u16End.samePosition(in: text.unicodeScalars) else {
            return .rejected
        }
        if exceptions.isEmpty && !preserveBreaks && !replacement.containsCarriageReturnCodeUnit {
            guard !text[start..<end].utf8.elementsEqual(replacement.utf8) else {
                return CanvasEditResult(
                    accepted: true,
                    changed: false,
                    widenedLocation: location,
                    widenedLength: length,
                    normalizedReplacement: replacement,
                    priorExceptions: exceptions,
                    updatedText: text,
                    updatedExceptions: exceptions,
                    updatedRevision: revision,
                    requiresExplicitTextStorageSync: false
                )
            }
            text.replaceSubrange(start..<end, with: replacement)
            revision &+= 1
            return CanvasEditResult(
                accepted: true,
                changed: true,
                widenedLocation: location,
                widenedLength: length,
                normalizedReplacement: replacement,
                priorExceptions: exceptions,
                updatedText: text,
                updatedExceptions: exceptions,
                updatedRevision: revision,
                requiresExplicitTextStorageSync: false
            )
        }
        do {
            let priorExceptionsSnapshot = exceptions
            let byteStart = text.utf8.distance(from: text.startIndex, to: start)
            let byteEnd = text.utf8.distance(from: text.startIndex, to: end)
            let hasBreakBefore = start > text.startIndex && text.utf8[text.utf8.index(before: start)] == 0x0A
            let hasBreakAfter = end < text.endIndex && text.utf8[end] == 0x0A
            let outcome = try TesseraCoreBridge.reconcileRangeEdit(
                byteStart: byteStart,
                byteEnd: byteEnd,
                replacement: replacement,
                eol: eol,
                exceptions: priorExceptionsSnapshot,
                preserveBreaks: preserveBreaks,
                hasBreakBefore: hasBreakBefore,
                hasBreakAfter: hasBreakAfter
            )
            let widenedStart = text.utf8.index(start, offsetBy: -outcome.widenBefore)
            let widenedEnd = text.utf8.index(end, offsetBy: outcome.widenAfter)
            let widenedLocation = location - outcome.widenBefore
            let widenedLength = length + outcome.widenBefore + outcome.widenAfter
            let sliceChanged = !text[widenedStart..<widenedEnd].utf8.elementsEqual(outcome.text.utf8)
            let exceptionsChanged = outcome.exceptions != priorExceptionsSnapshot
            let needsExplicitSync = !priorExceptionsSnapshot.isEmpty
                || !outcome.exceptions.isEmpty
                || exceptionsChanged
                || outcome.widenBefore > 0
                || outcome.widenAfter > 0
                || replacement.containsCarriageReturnCodeUnit
            if sliceChanged || exceptionsChanged {
                if sliceChanged {
                    text.replaceSubrange(widenedStart..<widenedEnd, with: outcome.text)
                }
                exceptions = outcome.exceptions
                revision &+= 1
                return CanvasEditResult(
                    accepted: true,
                    changed: true,
                    widenedLocation: widenedLocation,
                    widenedLength: widenedLength,
                    normalizedReplacement: outcome.text,
                    priorExceptions: priorExceptionsSnapshot,
                    updatedText: text,
                    updatedExceptions: exceptions,
                    updatedRevision: revision,
                    requiresExplicitTextStorageSync: needsExplicitSync
                )
            }
            return CanvasEditResult(
                accepted: true,
                changed: false,
                widenedLocation: widenedLocation,
                widenedLength: widenedLength,
                normalizedReplacement: outcome.text,
                priorExceptions: priorExceptionsSnapshot,
                updatedText: text,
                updatedExceptions: exceptions,
                updatedRevision: revision,
                requiresExplicitTextStorageSync: false
            )
        } catch {
            return .rejected
        }
    }

    private func isUtf8Boundary(_ bytes: [UInt8], at index: Int) -> Bool {
        index == 0 || index == bytes.count || (bytes[index] & 0b1100_0000) != 0b1000_0000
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

    func applyLoaded(_ decoded: DecodedDocument, loadGeneration: UInt64 = 0) {
        text = decoded.text
        encoding = decoded.encoding
        eol = decoded.eol
        exceptions = decoded.exceptions
        lossless = decoded.lossless
        openedLossy = !decoded.lossless
        syncedLoadGeneration = loadGeneration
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
        let loaded = state.readLoadedState()
        let created = TesseraDocumentModel(snapshot: loaded.snapshot, loadGeneration: loaded.generation)
        cachedModel = created
        return created
    }

    @MainActor
    func syncFromState() {
        let loaded = state.readLoadedState()
        model.applyLoaded(loaded.snapshot.asDecoded, loadGeneration: loaded.generation)
        if let (error, wasLossy) = state.drainError() {
            model.lastError = error
            model.lastErrorWasLossy = wasLossy
        }
    }

    @MainActor
    private func syncIfReloaded() -> Bool {
        let currentGen = state.currentLoadGeneration()
        guard model.syncedLoadGeneration == currentGen else {
            syncFromState()
            return true
        }
        return false
    }

    @MainActor
    private func commitSnapshotIfCurrent(_ expectedGeneration: UInt64) -> Bool {
        guard state.setSnapshot(model.snapshot, expectedLoadGeneration: expectedGeneration) else {
            syncFromState()
            return false
        }
        return true
    }

    @MainActor
    func applyDecoded(_ decoded: DecodedDocument) {
        let generation = state.currentLoadGeneration()
        model.applyLoaded(decoded, loadGeneration: generation)
        state.setSnapshot(model.snapshot)
    }

    @MainActor
    @discardableResult
    func updateText(_ newText: String, expectedLoadGeneration: UInt64? = nil) -> Bool {
        if let expectedLoadGeneration, expectedLoadGeneration != state.currentLoadGeneration() {
            syncFromState()
            return false
        }
        guard !model.isClosing, !syncIfReloaded() else {
            return false
        }
        let expectedGen = model.syncedLoadGeneration
        guard model.applyTextEdit(newText), commitSnapshotIfCurrent(expectedGen) else {
            return false
        }
        updateChangeCount(.done)
        return true
    }

    @MainActor
    func applyCanvasEdit(
        location: Int,
        length: Int,
        replacement: String,
        preserveBreaks: Bool = false,
        expectedLoadGeneration: UInt64? = nil
    ) -> CanvasEditResult {
        if let expectedLoadGeneration, expectedLoadGeneration != state.currentLoadGeneration() {
            syncFromState()
            return .rejected
        }
        guard !model.isClosing, !syncIfReloaded() else {
            return .rejected
        }
        let expectedGen = model.syncedLoadGeneration
        let outcome = model.applyUtf16RangeEdit(
            location: location,
            length: length,
            replacement: replacement,
            preserveBreaks: preserveBreaks
        )
        guard outcome.accepted else {
            return .rejected
        }
        if outcome.changed {
            guard commitSnapshotIfCurrent(expectedGen) else {
                return .rejected
            }
            updateChangeCount(.done)
        }
        return outcome
    }

    @MainActor
    func applyUtf16Edit(
        location: Int,
        length: Int,
        replacement: String,
        preserveBreaks: Bool = false,
        expectedLoadGeneration: UInt64? = nil
    ) -> Bool {
        applyCanvasEdit(
            location: location,
            length: length,
            replacement: replacement,
            preserveBreaks: preserveBreaks,
            expectedLoadGeneration: expectedLoadGeneration
        ).accepted
    }

    @MainActor
    @discardableResult
    func restoreSnapshot(
        text: String,
        exceptions: [EolException],
        expectedLoadGeneration: UInt64
    ) -> Bool {
        guard !model.isClosing,
              expectedLoadGeneration == state.currentLoadGeneration(),
              !syncIfReloaded() else {
            return false
        }
        guard !text.utf8.elementsEqual(model.text.utf8) || exceptions != model.exceptions else {
            return true
        }
        guard model.applyTextAndExceptions(text: text, exceptions: exceptions),
              commitSnapshotIfCurrent(expectedLoadGeneration) else {
            return false
        }
        updateChangeCount(.done)
        return true
    }

    @MainActor
    @discardableResult
    func applyReplaceAll(
        text: String,
        exceptions: [EolException],
        expectedRevision: UInt64
    ) -> ReplaceApplyStatus {
        guard !model.isClosing, !syncIfReloaded(),
              model.revision == expectedRevision,
              model.lossless else {
            return .staleRevision
        }
        guard !text.utf8.elementsEqual(model.text.utf8) || exceptions != model.exceptions else {
            return .unchanged
        }
        let expectedGen = model.syncedLoadGeneration
        guard model.applyTextAndExceptions(text: text, exceptions: exceptions),
              commitSnapshotIfCurrent(expectedGen) else {
            return .staleRevision
        }
        updateChangeCount(.done)
        return .applied
    }

    @MainActor
    @discardableResult
    func applyLineTransform(
        text: String,
        exceptions: [EolException],
        expectedRevision: UInt64
    ) -> ReplaceApplyStatus {
        applyReplaceAll(text: text, exceptions: exceptions, expectedRevision: expectedRevision)
    }

    @MainActor
    @discardableResult
    func updateEncoding(_ newEncoding: String) -> Bool {
        guard !model.isClosing, !syncIfReloaded() else {
            return false
        }
        let expectedGen = model.syncedLoadGeneration
        guard model.setEncoding(newEncoding), commitSnapshotIfCurrent(expectedGen) else {
            return false
        }
        updateChangeCount(.done)
        return true
    }

    @MainActor
    @discardableResult
    func updateEol(_ newEol: String) -> Bool {
        guard !model.isClosing, !syncIfReloaded() else {
            return false
        }
        let expectedGen = model.syncedLoadGeneration
        guard model.setEol(newEol), commitSnapshotIfCurrent(expectedGen) else {
            return false
        }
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
        guard !model.isClosing, !syncIfReloaded() else {
            return false
        }
        let expectedGen = model.syncedLoadGeneration
        guard model.convertToUtf8PreservingEols(), commitSnapshotIfCurrent(expectedGen) else {
            return false
        }
        updateChangeCount(.done)
        return true
    }

    @MainActor
    func confirmLossyDecodeOverwriteToUtf8() {
        guard !model.isClosing, !syncIfReloaded() else {
            return
        }
        let expectedGen = model.syncedLoadGeneration
        model.confirmLossyDecodeOverwriteToUtf8()
        if commitSnapshotIfCurrent(expectedGen) {
            updateChangeCount(.done)
        }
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
        let ref = WeakDocumentRef(self)
        Task { @MainActor in
            ref.document?.syncFromState()
        }
    }

    nonisolated override func contents(forType typeName: String) throws -> Any {
        let loaded = state.readLoadedState()
        guard loaded.snapshot.lossless else {
            throw TesseraCoreError.coreFailure(
                "Lossy-decoded document (\(loaded.snapshot.encoding)) cannot overwrite original bytes; save a UTF-8 copy or confirm overwrite first."
            )
        }
        return VersionedSavePayload(snapshot: loaded.snapshot, loadGeneration: loaded.generation)
    }

    nonisolated override func writeContents(
        _ contents: Any,
        andAttributes additionalFileAttributes: [AnyHashable: Any]?,
        safelyTo url: URL,
        for saveOperation: UIDocument.SaveOperation
    ) throws {
        guard let payload = contents as? VersionedSavePayload else {
            throw TesseraCoreError.coreFailure("Missing versioned document snapshot for save.")
        }
        guard payload.snapshot.lossless else {
            throw TesseraCoreError.coreFailure(
                "Lossy-decoded document (\(payload.snapshot.encoding)) cannot overwrite original bytes; save a UTF-8 copy or confirm overwrite first."
            )
        }

        let scoped = url.startAccessingSecurityScopedResource()
        defer {
            if scoped {
                url.stopAccessingSecurityScopedResource()
            }
        }

        guard let saveCtx = state.bindingForSave(expectedLoadGeneration: payload.loadGeneration) else {
            throw TesseraCoreError.coreFailure(
                "Document reloaded from disk while save was pending; save aborted to preserve external changes."
            )
        }
        let updated = try TesseraCoreBridge.writeBound(
            url: url,
            binding: saveCtx.binding,
            text: payload.snapshot.text,
            encoding: payload.snapshot.encoding,
            eol: payload.snapshot.eol,
            exceptions: payload.snapshot.exceptions,
            allowLossy: saveCtx.allowLossy
        )
        state.setBinding(updated, expectedLoadGeneration: payload.loadGeneration)
    }

    nonisolated override func handleError(_ error: Error, userInteractionPermitted: Bool) {
        state.recordError(error)
        super.handleError(error, userInteractionPermitted: userInteractionPermitted)
    }
}
