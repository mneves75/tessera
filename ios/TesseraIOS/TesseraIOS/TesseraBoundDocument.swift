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

struct EolExceptionDelta: Sendable, Equatable {
    let byteStart: Int
    let oldByteEnd: Int
    let newByteEnd: Int
    let removed: [EolException]
    let added: [EolException]

    static let empty = EolExceptionDelta(
        byteStart: 0,
        oldByteEnd: 0,
        newByteEnd: 0,
        removed: [],
        added: []
    )

    var inverted: EolExceptionDelta {
        EolExceptionDelta(
            byteStart: byteStart,
            oldByteEnd: newByteEnd,
            newByteEnd: oldByteEnd,
            removed: added,
            added: removed
        )
    }

    func applying(to current: [EolException]) -> [EolException] {
        let shift = newByteEnd - oldByteEnd
        if shift == 0 && removed.isEmpty && added.isEmpty {
            return current
        }
        var next: [EolException] = []
        next.reserveCapacity(max(0, current.count - removed.count + added.count))
        for entry in current {
            if entry.offset < byteStart {
                next.append(entry)
            } else if entry.offset >= oldByteEnd {
                next.append(EolException(offset: entry.offset + shift, eol: entry.eol))
            }
        }
        next.append(contentsOf: added)
        next.sort { $0.offset < $1.offset }
        return next
    }
}

struct CanvasEditResult: Sendable, Equatable {
    let accepted: Bool
    let changed: Bool
    let widenedLocation: Int
    let widenedLength: Int
    let normalizedReplacement: String
    let selectionLocation: Int
    let exceptionDelta: EolExceptionDelta
    let updatedRevision: UInt64
    let requiresExplicitTextStorageSync: Bool

    static let rejected = CanvasEditResult(
        accepted: false,
        changed: false,
        widenedLocation: 0,
        widenedLength: 0,
        normalizedReplacement: "",
        selectionLocation: 0,
        exceptionDelta: .empty,
        updatedRevision: 0,
        requiresExplicitTextStorageSync: false
    )
}

struct BatchUndoSegment: Sendable, Equatable {
    let utf16Location: Int
    let utf16Length: Int
    let replacement: String
    let byteStart: Int
    let byteEnd: Int
    let removedLocalExceptions: [EolException]
    let addedLocalExceptions: [EolException]
}

struct MultiRangeEditResult: Sendable, Equatable {
    let accepted: Bool
    let changed: Bool
    let forwardSegments: [BatchUndoSegment]
    let selectionLocation: Int
    let updatedRevision: UInt64

    static let rejected = MultiRangeEditResult(
        accepted: false,
        changed: false,
        forwardSegments: [],
        selectionLocation: 0,
        updatedRevision: 0
    )
}

struct PendingBulkEdit: Sendable, Equatable {
    let id: UInt64
    let actionName: String
    let loadGeneration: UInt64
    let eolEpoch: UInt64
    let location: Int
    let oldFragment: String
    let newFragment: String
    let exceptionDelta: EolExceptionDelta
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
    private var lastErrorWasDirectoryNotWritable = false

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
            lastErrorWasDirectoryNotWritable = false
        }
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

    func setBinding(_ next: SafeSaveBinding, expectedLoadGeneration: UInt64) {
        lock.withLock {
            guard loadGeneration == expectedLoadGeneration else {
                return
            }
            boundFile = next
        }
    }

    func requestLossySaveOnce(for generation: UInt64) -> Bool {
        lock.withLock {
            guard loadGeneration == generation else { return false }
            allowLossyOnce = true
            return true
        }
    }

    func recordError(_ error: Error) {
        let message = error.localizedDescription
        let isLossy: Bool
        let isDirNotWritable: Bool
        switch error as? TesseraCoreError {
        case .lossyEncoding:
            isLossy = true
            isDirNotWritable = false
        case .directoryNotWritable:
            isLossy = false
            isDirNotWritable = true
        default:
            isLossy = false
            isDirNotWritable = false
        }
        lock.withLock {
            lastError = message
            lastErrorWasLossy = isLossy
            lastErrorWasDirectoryNotWritable = isDirNotWritable
        }
    }

    func drainError() -> (message: String, wasLossy: Bool, wasDirectoryNotWritable: Bool)? {
        lock.withLock {
            guard let current = lastError else { return nil }
            let wasLossy = lastErrorWasLossy
            let wasDir = lastErrorWasDirectoryNotWritable
            lastError = nil
            lastErrorWasLossy = false
            lastErrorWasDirectoryNotWritable = false
            return (current, wasLossy, wasDir)
        }
    }
}

@MainActor
@Observable
final class TesseraDocumentModel {
    static let maxDocumentBytes = 16 * 1024 * 1024
    static let maxLineBreaks = 500_000
    static let maxEolExceptions = 200_000

    private(set) var text: String
    private(set) var encoding: String
    private(set) var eol: String
    private(set) var exceptions: [EolException]
    private var cachedNewlineCount: Int
    private(set) var lossless: Bool
    private(set) var openedLossy: Bool
    private(set) var syncedLoadGeneration: UInt64
    private(set) var eolEpoch: UInt64 = 0
    private(set) var revision: UInt64 = 0
    private(set) var latestBulkEdit: PendingBulkEdit?
    struct Version: Equatable {
        let loadGeneration: UInt64
        let revision: UInt64
    }

    var version: Version { Version(loadGeneration: syncedLoadGeneration, revision: revision) }
    var isClosing = false
    var isDocumentEditingDisabled = false
    var isBackgroundOperationRunning = false
    var lastError: String?
    var lastErrorWasLossy = false
    var lastErrorWasDirectoryNotWritable = false

    init(snapshot: DocumentSnapshot = DocumentSnapshot(), loadGeneration: UInt64 = 0) {
        self.text = snapshot.text
        self.encoding = snapshot.encoding
        self.eol = snapshot.eol
        self.exceptions = snapshot.exceptions
        self.cachedNewlineCount = Self.countNewlines(in: snapshot.text.utf8)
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
        let oldScalars = text.unicodeScalars
        let newScalars = newText.unicodeScalars
        var pOld = oldScalars.startIndex
        var pNew = newScalars.startIndex
        while pOld < oldScalars.endIndex && pNew < newScalars.endIndex
                && oldScalars[pOld] == newScalars[pNew] {
            pOld = oldScalars.index(after: pOld)
            pNew = newScalars.index(after: pNew)
        }
        var sOld = oldScalars.endIndex
        var sNew = newScalars.endIndex
        while sOld > pOld && sNew > pNew {
            let prevOld = oldScalars.index(before: sOld)
            let prevNew = newScalars.index(before: sNew)
            if oldScalars[prevOld] != newScalars[prevNew] {
                break
            }
            sOld = prevOld
            sNew = prevNew
        }
        guard pOld != sOld || pNew != sNew else {
            return false
        }
        let location = text.utf16.distance(from: text.startIndex, to: pOld)
        let length = text.utf16.distance(from: pOld, to: sOld)
        let inserted = String(newText[pNew..<sNew])
        let result = applyUtf16RangeEdit(
            location: location,
            length: length,
            replacement: inserted,
            preserveBreaks: inserted.containsCarriageReturnCodeUnit
        )
        return result.accepted && result.changed
    }

    private func prepareSingleRangeEdit(
        in sourceText: String,
        exceptions sourceExceptions: [EolException],
        location: Int,
        length: Int,
        replacement: String,
        preserveBreaks: Bool
    ) -> (
        changed: Bool,
        widenedStart: String.Index,
        widenedEnd: String.Index,
        widenedLocation: Int,
        widenedLength: Int,
        normalizedReplacement: String,
        selectionLocation: Int,
        exceptionDelta: EolExceptionDelta,
        nextExceptions: [EolException],
        requiresExplicitTextStorageSync: Bool
    )? {
        guard location >= 0, length >= 0,
              let u16Start = sourceText.utf16.index(
                  sourceText.utf16.startIndex,
                  offsetBy: location,
                  limitedBy: sourceText.utf16.endIndex
              ),
              let u16End = sourceText.utf16.index(
                  u16Start,
                  offsetBy: length,
                  limitedBy: sourceText.utf16.endIndex
              ),
              let start = u16Start.samePosition(in: sourceText.unicodeScalars),
              let end = u16End.samePosition(in: sourceText.unicodeScalars) else {
            return nil
        }
        let byteStart = sourceText.utf8.distance(from: sourceText.startIndex, to: start)
        let byteEnd = sourceText.utf8.distance(from: sourceText.startIndex, to: end)
        let hasBreakBefore = start > sourceText.startIndex
            && sourceText.utf8[sourceText.utf8.index(before: start)] == 0x0A
        let hasBreakAfter = end < sourceText.endIndex && sourceText.utf8[end] == 0x0A

        // Fast path: non-break keystrokes/edits cannot create, remove, or coalesce breaks,
        // avoiding full-list JSON serialization across FFI on every keystroke.
        if !preserveBreaks
            && !replacement.containsCarriageReturnCodeUnit
            && !replacement.utf8.contains(0x0A)
            && !sourceText[start..<end].utf8.contains(0x0A)
            && !(replacement.isEmpty && hasBreakBefore && hasBreakAfter) {
            guard !sourceText[start..<end].utf8.elementsEqual(replacement.utf8) else {
                return (
                    false,
                    start,
                    end,
                    location,
                    length,
                    replacement,
                    location + (replacement as NSString).length,
                    .empty,
                    sourceExceptions,
                    false
                )
            }
            let newByteEnd = byteStart + replacement.utf8.count
            let shift = newByteEnd - byteEnd
            let delta: EolExceptionDelta
            let nextExceptions: [EolException]
            if sourceExceptions.isEmpty || shift == 0 || byteEnd > (sourceExceptions.last?.offset ?? -1) {
                delta = .empty
                nextExceptions = sourceExceptions
            } else {
                delta = EolExceptionDelta(
                    byteStart: byteStart,
                    oldByteEnd: byteEnd,
                    newByteEnd: newByteEnd,
                    removed: [],
                    added: []
                )
                nextExceptions = delta.applying(to: sourceExceptions)
            }
            return (
                true,
                start,
                end,
                location,
                length,
                replacement,
                location + (replacement as NSString).length,
                delta,
                nextExceptions,
                !sourceExceptions.isEmpty
            )
        }
        guard let outcome = try? TesseraCoreBridge.reconcileRangeEdit(
            byteStart: byteStart,
            byteEnd: byteEnd,
            replacement: replacement,
            eol: eol,
            exceptions: sourceExceptions,
            preserveBreaks: preserveBreaks,
            hasBreakBefore: hasBreakBefore,
            hasBreakAfter: hasBreakAfter
        ) else {
            return nil
        }
        let widenedStart = sourceText.utf8.index(start, offsetBy: -outcome.widenBefore)
        let widenedEnd = sourceText.utf8.index(end, offsetBy: outcome.widenAfter)
        let widenedLocation = location - outcome.widenBefore
        let widenedLength = length + outcome.widenBefore + outcome.widenAfter
        let sliceChanged = !sourceText[widenedStart..<widenedEnd].utf8.elementsEqual(outcome.text.utf8)
        let exceptionsChanged = outcome.exceptions != sourceExceptions
        let needsExplicitSync = !sourceExceptions.isEmpty
            || !outcome.exceptions.isEmpty
            || exceptionsChanged
            || outcome.widenBefore > 0
            || outcome.widenAfter > 0
            || replacement.containsCarriageReturnCodeUnit
        let trailingCoalescedWithCR: Bool
        if replacement.isEmpty {
            trailingCoalescedWithCR = outcome.widenBefore == 1
        } else if preserveBreaks {
            trailingCoalescedWithCR = replacement.utf8.last == 0x0D
        } else {
            trailingCoalescedWithCR = (eol == "CR")
                && (replacement.utf8.last == 0x0A || replacement.utf8.last == 0x0D)
        }
        let trailingBreakPreserved = (outcome.widenAfter == 1) && !trailingCoalescedWithCR
        let normalizedUtf16Len = (outcome.text as NSString).length
        let selectionLocation = max(
            widenedLocation,
            widenedLocation + normalizedUtf16Len - (trailingBreakPreserved ? 1 : 0)
        )
        guard sliceChanged || exceptionsChanged else {
            return (
                false,
                widenedStart,
                widenedEnd,
                widenedLocation,
                widenedLength,
                outcome.text,
                selectionLocation,
                .empty,
                sourceExceptions,
                false
            )
        }
        let widenedByteStart = byteStart - outcome.widenBefore
        let oldByteEnd = byteEnd + outcome.widenAfter
        let newByteEnd = widenedByteStart + outcome.text.utf8.count
        let removed = sourceExceptions.filter {
            $0.offset >= widenedByteStart && $0.offset < oldByteEnd
        }
        let added = outcome.exceptions.filter {
            $0.offset >= widenedByteStart && $0.offset < newByteEnd
        }
        let delta = EolExceptionDelta(
            byteStart: widenedByteStart,
            oldByteEnd: oldByteEnd,
            newByteEnd: newByteEnd,
            removed: removed,
            added: added
        )
        return (
            true,
            widenedStart,
            widenedEnd,
            widenedLocation,
            widenedLength,
            outcome.text,
            selectionLocation,
            delta,
            outcome.exceptions,
            needsExplicitSync
        )
    }

    func applyUtf16RangeEdit(
        location: Int,
        length: Int,
        replacement: String,
        preserveBreaks: Bool = false
    ) -> CanvasEditResult {
        guard lossless,
              let prepared = prepareSingleRangeEdit(
                  in: text,
                  exceptions: exceptions,
                  location: location,
                  length: length,
                  replacement: replacement,
                  preserveBreaks: preserveBreaks
              ) else {
            return .rejected
        }
        guard prepared.changed else {
            return CanvasEditResult(
                accepted: true,
                changed: false,
                widenedLocation: prepared.widenedLocation,
                widenedLength: prepared.widenedLength,
                normalizedReplacement: prepared.normalizedReplacement,
                selectionLocation: prepared.selectionLocation,
                exceptionDelta: .empty,
                updatedRevision: revision,
                requiresExplicitTextStorageSync: false
            )
        }
        guard !wouldExceedSaveLimit(
            replacing: prepared.widenedStart..<prepared.widenedEnd,
            with: prepared.normalizedReplacement,
            encoding: encoding,
            eol: eol,
            exceptions: prepared.nextExceptions
        ) else {
            return .rejected
        }
        let deltaNewlines = Self.countNewlines(in: prepared.normalizedReplacement.utf8)
            - Self.countNewlines(in: text[prepared.widenedStart..<prepared.widenedEnd].utf8)
        text.replaceSubrange(prepared.widenedStart..<prepared.widenedEnd, with: prepared.normalizedReplacement)
        cachedNewlineCount += deltaNewlines
        exceptions = prepared.nextExceptions
        latestBulkEdit = nil
        revision &+= 1
        return CanvasEditResult(
            accepted: true,
            changed: true,
            widenedLocation: prepared.widenedLocation,
            widenedLength: prepared.widenedLength,
            normalizedReplacement: prepared.normalizedReplacement,
            selectionLocation: prepared.selectionLocation,
            exceptionDelta: prepared.exceptionDelta,
            updatedRevision: revision,
            requiresExplicitTextStorageSync: prepared.requiresExplicitTextStorageSync
        )
    }

    func applyUtf16MultiRangeEdit(
        ranges: [(location: Int, length: Int)],
        replacement: String,
        preserveBreaks: Bool
    ) -> MultiRangeEditResult {
        guard lossless, !ranges.isEmpty else {
            return .rejected
        }
        let sorted = ranges.sorted { $0.location < $1.location }
        var previousEnd = 0
        var inputs: [MultiRangeEditInput] = []
        inputs.reserveCapacity(sorted.count)
        for (idx, item) in sorted.enumerated() {
            guard item.location >= previousEnd,
                  item.length >= 0,
                  let u16Start = text.utf16.index(
                      text.utf16.startIndex,
                      offsetBy: item.location,
                      limitedBy: text.utf16.endIndex
                  ),
                  let u16End = text.utf16.index(
                      u16Start,
                      offsetBy: item.length,
                      limitedBy: text.utf16.endIndex
                  ),
                  let scalarStart = u16Start.samePosition(in: text.unicodeScalars),
                  let scalarEnd = u16End.samePosition(in: text.unicodeScalars) else {
                return .rejected
            }
            previousEnd = item.location + item.length
            let subReplacement = idx == 0 ? replacement : ""
            if item.length == 0 && subReplacement.isEmpty {
                continue
            }
            let byteStart = text.utf8.distance(from: text.startIndex, to: scalarStart)
            let byteEnd = text.utf8.distance(from: text.startIndex, to: scalarEnd)
            let subPreserve = preserveBreaks || (idx == 0 && subReplacement.containsCarriageReturnCodeUnit)
            inputs.append(MultiRangeEditInput(
                byteStart: byteStart,
                byteEnd: byteEnd,
                replacement: subReplacement,
                preserveBreaks: subPreserve
            ))
        }

        if inputs.isEmpty {
            return MultiRangeEditResult(
                accepted: true,
                changed: false,
                forwardSegments: [],
                selectionLocation: sorted[0].location,
                updatedRevision: revision
            )
        }

        guard let reconciled = try? TesseraCoreBridge.reconcileMultiRangeEdit(
            text: text,
            eol: eol,
            exceptions: exceptions,
            edits: inputs
        ) else {
            return .rejected
        }

        if reconciled.segments.isEmpty {
            return MultiRangeEditResult(
                accepted: true,
                changed: false,
                forwardSegments: [],
                selectionLocation: sorted[0].location,
                updatedRevision: revision
            )
        }

        var byteCursor = 0
        var utf16Cursor = 0
        var scalarIdx = text.unicodeScalars.startIndex
        func advanceToByteOffset(_ target: Int) -> (index: String.Index, utf16: Int)? {
            while byteCursor < target && scalarIdx < text.unicodeScalars.endIndex {
                let scalar = text.unicodeScalars[scalarIdx]
                byteCursor += scalar.utf8.count
                utf16Cursor += scalar.utf16.count
                scalarIdx = text.unicodeScalars.index(after: scalarIdx)
            }
            guard byteCursor == target else {
                return nil
            }
            return (scalarIdx, utf16Cursor)
        }

        var resolvedSegments: [(segment: MultiRangeSegment, startIndex: String.Index, endIndex: String.Index, utf16Start: Int, utf16Length: Int)] = []
        resolvedSegments.reserveCapacity(reconciled.segments.count)
        for seg in reconciled.segments {
            guard let startPos = advanceToByteOffset(seg.byteStart),
                  let endPos = advanceToByteOffset(seg.byteEnd) else {
                return .rejected
            }
            resolvedSegments.append((
                segment: seg,
                startIndex: startPos.index,
                endIndex: endPos.index,
                utf16Start: startPos.utf16,
                utf16Length: endPos.utf16 - startPos.utf16
            ))
        }

        var workingText = String()
        workingText.reserveCapacity(text.utf8.count)
        var prevIndex = text.startIndex
        for item in resolvedSegments {
            workingText.append(contentsOf: text[prevIndex..<item.startIndex])
            workingText.append(contentsOf: item.segment.text)
            prevIndex = item.endIndex
        }
        workingText.append(contentsOf: text[prevIndex...])

        guard !exceedsSaveLimit(
            candidateText: workingText,
            encoding: encoding,
            eol: eol,
            exceptions: reconciled.exceptions
        ) else {
            return .rejected
        }

        var forwardSegments: [BatchUndoSegment] = []
        forwardSegments.reserveCapacity(resolvedSegments.count)
        var excCursor = 0
        for item in resolvedSegments {
            let seg = item.segment
            while excCursor < exceptions.count && exceptions[excCursor].offset < seg.byteStart {
                excCursor += 1
            }
            var removedLocal: [EolException] = []
            while excCursor < exceptions.count && exceptions[excCursor].offset < seg.byteEnd {
                let entry = exceptions[excCursor]
                removedLocal.append(
                    EolException(offset: entry.offset - seg.byteStart, eol: entry.eol)
                )
                excCursor += 1
            }
            forwardSegments.append(BatchUndoSegment(
                utf16Location: item.utf16Start,
                utf16Length: item.utf16Length,
                replacement: seg.text,
                byteStart: seg.byteStart,
                byteEnd: seg.byteEnd,
                removedLocalExceptions: removedLocal,
                addedLocalExceptions: seg.localExceptions.sorted { $0.offset < $1.offset }
            ))
        }

        let firstByte = inputs[0].byteStart
        let rawCaret: Int
        if let firstResolved = resolvedSegments.first,
           firstResolved.segment.byteStart <= firstByte && firstByte <= firstResolved.segment.byteEnd {
            rawCaret = firstResolved.utf16Start + (firstResolved.segment.text as NSString).length
        } else {
            rawCaret = sorted[0].location + (replacement.normalizedToLF as NSString).length
        }
        let finalSelectionLocation = max(0, min(rawCaret, workingText.utf16.count))

        text = workingText
        cachedNewlineCount = Self.countNewlines(in: workingText.utf8)
        exceptions = reconciled.exceptions
        latestBulkEdit = nil
        revision &+= 1
        return MultiRangeEditResult(
            accepted: true,
            changed: true,
            forwardSegments: forwardSegments,
            selectionLocation: finalSelectionLocation,
            updatedRevision: revision
        )
    }

    func applyBatchDeltaEdits(_ segments: [BatchUndoSegment]) -> Bool {
        guard lossless, !segments.isEmpty else {
            return false
        }

        var utf16Cursor = 0
        var byteCursor = 0
        var scalarIdx = text.unicodeScalars.startIndex

        func advanceToUtf16Offset(_ targetUtf16: Int) -> (index: String.Index, byteOffset: Int)? {
            while utf16Cursor < targetUtf16 && scalarIdx < text.unicodeScalars.endIndex {
                let scalar = text.unicodeScalars[scalarIdx]
                utf16Cursor += scalar.utf16.count
                byteCursor += scalar.utf8.count
                scalarIdx = text.unicodeScalars.index(after: scalarIdx)
            }
            guard utf16Cursor == targetUtf16 else {
                return nil
            }
            return (scalarIdx, byteCursor)
        }

        var resolved: [(
            segment: BatchUndoSegment,
            startIndex: String.Index,
            endIndex: String.Index
        )] = []
        resolved.reserveCapacity(segments.count)

        var previousUtf16End = 0
        var previousByteEnd = 0
        for seg in segments {
            guard seg.utf16Location >= previousUtf16End,
                  seg.utf16Length >= 0,
                  seg.byteStart >= previousByteEnd,
                  seg.byteEnd >= seg.byteStart,
                  let startPos = advanceToUtf16Offset(seg.utf16Location),
                  let endPos = advanceToUtf16Offset(seg.utf16Location + seg.utf16Length),
                  startPos.byteOffset == seg.byteStart,
                  endPos.byteOffset == seg.byteEnd else {
                return false
            }
            previousUtf16End = seg.utf16Location + seg.utf16Length
            previousByteEnd = seg.byteEnd
            resolved.append((segment: seg, startIndex: startPos.index, endIndex: endPos.index))
        }

        var workingText = String()
        workingText.reserveCapacity(text.utf8.count)
        var prevIndex = text.startIndex
        for item in resolved {
            workingText.append(contentsOf: text[prevIndex..<item.startIndex])
            workingText.append(contentsOf: item.segment.replacement)
            prevIndex = item.endIndex
        }
        workingText.append(contentsOf: text[prevIndex...])

        var workingExceptions: [EolException] = []
        workingExceptions.reserveCapacity(exceptions.count)
        var excIdx = 0
        var cumulativeByteDelta = 0
        for seg in segments {
            while excIdx < exceptions.count && exceptions[excIdx].offset < seg.byteStart {
                let entry = exceptions[excIdx]
                workingExceptions.append(EolException(
                    offset: entry.offset + cumulativeByteDelta,
                    eol: entry.eol
                ))
                excIdx += 1
            }
            var observedRemoved: [EolException] = []
            while excIdx < exceptions.count && exceptions[excIdx].offset < seg.byteEnd {
                let entry = exceptions[excIdx]
                observedRemoved.append(EolException(
                    offset: entry.offset - seg.byteStart,
                    eol: entry.eol
                ))
                excIdx += 1
            }
            guard observedRemoved == seg.removedLocalExceptions else {
                return false
            }
            let addedBase = seg.byteStart + cumulativeByteDelta
            for local in seg.addedLocalExceptions {
                workingExceptions.append(EolException(
                    offset: addedBase + local.offset,
                    eol: local.eol
                ))
            }
            cumulativeByteDelta += seg.replacement.utf8.count - (seg.byteEnd - seg.byteStart)
        }
        while excIdx < exceptions.count {
            let entry = exceptions[excIdx]
            workingExceptions.append(EolException(
                offset: entry.offset + cumulativeByteDelta,
                eol: entry.eol
            ))
            excIdx += 1
        }
        workingExceptions.sort { $0.offset < $1.offset }

        guard !exceedsSaveLimit(
            candidateText: workingText,
            encoding: encoding,
            eol: eol,
            exceptions: workingExceptions
        ) else {
            return false
        }

        text = workingText
        cachedNewlineCount = Self.countNewlines(in: workingText.utf8)
        exceptions = workingExceptions
        latestBulkEdit = nil
        revision &+= 1
        return true
    }

    func applyDeltaEdit(
        location: Int,
        replaceLength: Int,
        fragment: String,
        exceptionDelta: EolExceptionDelta
    ) -> Bool {
        guard lossless, location >= 0, replaceLength >= 0 else {
            return false
        }
        guard let u16Start = text.utf16.index(text.utf16.startIndex, offsetBy: location, limitedBy: text.utf16.endIndex),
              let u16End = text.utf16.index(u16Start, offsetBy: replaceLength, limitedBy: text.utf16.endIndex),
              let start = u16Start.samePosition(in: text.unicodeScalars),
              let end = u16End.samePosition(in: text.unicodeScalars) else {
            return false
        }
        let updatedExceptions = exceptionDelta.applying(to: exceptions)
        guard !wouldExceedSaveLimit(
            replacing: start..<end,
            with: fragment,
            encoding: encoding,
            eol: eol,
            exceptions: updatedExceptions
        ) else {
            return false
        }
        let deltaNewlines = Self.countNewlines(in: fragment.utf8)
            - Self.countNewlines(in: text[start..<end].utf8)
        text.replaceSubrange(start..<end, with: fragment)
        cachedNewlineCount += deltaNewlines
        exceptions = updatedExceptions
        latestBulkEdit = nil
        revision &+= 1
        return true
    }

    private func wouldExceedSaveLimit(
        replacing range: Range<String.Index>,
        with replacement: String,
        encoding targetEncoding: String,
        eol targetEol: String,
        exceptions targetExceptions: [EolException]
    ) -> Bool {
        if targetExceptions.count > Self.maxEolExceptions {
            recordEolExceptionLimitError()
            return true
        }
        let newlineCount = cachedNewlineCount
            - Self.countNewlines(in: text[range].utf8)
            + Self.countNewlines(in: replacement.utf8)
        if newlineCount > Self.maxLineBreaks {
            recordLineBreakLimitError()
            return true
        }
        let newUtf8Count = text.utf8.count - text[range].utf8.count + replacement.utf8.count
        let codeUnitCount: Int
        if targetEncoding == "UTF-8" || targetEncoding == "UTF-8 BOM" {
            codeUnitCount = newUtf8Count
            if codeUnitCount < 8_000_000 {
                return false
            }
        } else if targetEncoding.hasPrefix("UTF-16") {
            codeUnitCount = text.utf16.count - text[range].utf16.count + replacement.utf16.count
            if codeUnitCount < 4_000_000 {
                return false
            }
        } else {
            if newUtf8Count < 4_000_000 {
                return false
            }
            var candidate = String()
            candidate.reserveCapacity(newUtf8Count)
            candidate.append(contentsOf: text[..<range.lowerBound])
            candidate.append(contentsOf: replacement)
            candidate.append(contentsOf: text[range.upperBound...])
            return exceedsSaveLimit(
                candidateText: candidate,
                encoding: targetEncoding,
                eol: targetEol,
                exceptions: targetExceptions
            )
        }
        let encodedBytes = exactUtfEncodedBytes(
            codeUnitCount: codeUnitCount,
            newlineCount: newlineCount,
            encoding: targetEncoding,
            eol: targetEol,
            exceptions: targetExceptions
        )
        if encodedBytes > Self.maxDocumentBytes {
            recordSaveLimitError(for: targetEncoding)
            return true
        }
        return false
    }

    private func exceedsSaveLimit(
        candidateText: String,
        encoding targetEncoding: String,
        eol targetEol: String,
        exceptions targetExceptions: [EolException]
    ) -> Bool {
        if targetExceptions.count > Self.maxEolExceptions {
            recordEolExceptionLimitError()
            return true
        }
        let utf8Count = candidateText.utf8.count
        if utf8Count > Self.maxLineBreaks {
            let newlineCount = Self.countNewlines(in: candidateText.utf8)
            if newlineCount > Self.maxLineBreaks {
                recordLineBreakLimitError()
                return true
            }
        }
        let isUtf16 = targetEncoding.hasPrefix("UTF-16")
        if targetEncoding == "UTF-8" || targetEncoding == "UTF-8 BOM" || isUtf16 {
            let codeUnitCount = isUtf16 ? candidateText.utf16.count : utf8Count
            if codeUnitCount < (isUtf16 ? 4_000_000 : 8_000_000) {
                return false
            }
            let newlineCount = Self.countNewlines(in: candidateText.utf8)
            let encodedBytes = exactUtfEncodedBytes(
                codeUnitCount: codeUnitCount,
                newlineCount: newlineCount,
                encoding: targetEncoding,
                eol: targetEol,
                exceptions: targetExceptions
            )
            if encodedBytes > Self.maxDocumentBytes {
                recordSaveLimitError(for: targetEncoding)
                return true
            }
            return false
        }
        if utf8Count < 4_000_000 {
            return false
        }
        let encodedCount = (try? TesseraCoreBridge.encode(
            text: candidateText,
            encoding: targetEncoding,
            eol: targetEol,
            exceptions: targetExceptions
        ))?.count ?? (utf8Count + Self.countNewlines(in: candidateText.utf8))
        if encodedCount > Self.maxDocumentBytes {
            recordSaveLimitError(for: targetEncoding)
            return true
        }
        return false
    }

    private func exactUtfEncodedBytes(
        codeUnitCount: Int,
        newlineCount: Int,
        encoding targetEncoding: String,
        eol targetEol: String,
        exceptions targetExceptions: [EolException]
    ) -> Int {
        let crlfCount: Int
        if targetEol == "CRLF" {
            crlfCount = max(0, newlineCount - targetExceptions.count)
        } else {
            crlfCount = targetExceptions.reduce(0) { $0 + ($1.eol == "CRLF" ? 1 : 0) }
        }
        if targetEncoding == "UTF-8" || targetEncoding == "UTF-8 BOM" {
            let bom = targetEncoding == "UTF-8 BOM" ? 3 : 0
            return bom + codeUnitCount + crlfCount
        }
        let bom = targetEncoding.hasSuffix("No BOM") ? 0 : 2
        return bom + 2 * (codeUnitCount + crlfCount)
    }

    private static func countNewlines<S: Sequence>(in bytes: S) -> Int where S.Element == UInt8 {
        bytes.reduce(0) { $0 + ($1 == 0x0A ? 1 : 0) }
    }

    private func recordSaveLimitError(for targetEncoding: String) {
        lastError = "Edit exceeds the \(Self.maxDocumentBytes / (1024 * 1024)) MiB iOS save limit for \(targetEncoding)."
        lastErrorWasLossy = false
        lastErrorWasDirectoryNotWritable = false
    }

    private func recordLineBreakLimitError() {
        lastError = "Edit exceeds the \(Self.maxLineBreaks) line break iOS limit."
        lastErrorWasLossy = false
        lastErrorWasDirectoryNotWritable = false
    }

    private func recordEolExceptionLimitError() {
        lastError = "Edit exceeds the \(Self.maxEolExceptions) mixed line-ending iOS limit."
        lastErrorWasLossy = false
        lastErrorWasDirectoryNotWritable = false
    }

    func clearBulkEditIfMatching(_ id: UInt64) {
        if latestBulkEdit?.id == id {
            latestBulkEdit = nil
        }
    }

    @discardableResult
    func applyTextAndExceptions(
        text updatedText: String,
        exceptions updatedExceptions: [EolException],
        recordBulkActionName: String? = nil
    ) -> Bool {
        guard lossless,
              (!updatedText.utf8.elementsEqual(text.utf8) || updatedExceptions != exceptions) else {
            return false
        }
        guard !exceedsSaveLimit(
            candidateText: updatedText,
            encoding: encoding,
            eol: eol,
            exceptions: updatedExceptions
        ) else {
            return false
        }
        let bulkTransition = recordBulkActionName.map { actionName in
            buildBulkEditDescriptor(
                actionName: actionName,
                oldText: text,
                oldExceptions: exceptions,
                newText: updatedText,
                newExceptions: updatedExceptions
            )
        }
        text = updatedText
        cachedNewlineCount = Self.countNewlines(in: updatedText.utf8)
        exceptions = updatedExceptions
        revision &+= 1
        if let bulkTransition {
            latestBulkEdit = PendingBulkEdit(
                id: revision,
                actionName: bulkTransition.actionName,
                loadGeneration: syncedLoadGeneration,
                eolEpoch: eolEpoch,
                location: bulkTransition.location,
                oldFragment: bulkTransition.oldFragment,
                newFragment: bulkTransition.newFragment,
                exceptionDelta: bulkTransition.exceptionDelta
            )
        } else {
            latestBulkEdit = nil
        }
        return true
    }

    private func buildBulkEditDescriptor(
        actionName: String,
        oldText: String,
        oldExceptions: [EolException],
        newText: String,
        newExceptions: [EolException]
    ) -> (
        actionName: String,
        location: Int,
        oldFragment: String,
        newFragment: String,
        exceptionDelta: EolExceptionDelta
    ) {
        let oldScalars = oldText.unicodeScalars
        let newScalars = newText.unicodeScalars
        var pOld = oldScalars.startIndex
        var pNew = newScalars.startIndex
        while pOld < oldScalars.endIndex && pNew < newScalars.endIndex
                && oldScalars[pOld] == newScalars[pNew] {
            pOld = oldScalars.index(after: pOld)
            pNew = newScalars.index(after: pNew)
        }
        var sOld = oldScalars.endIndex
        var sNew = newScalars.endIndex
        while sOld > pOld && sNew > pNew {
            let prevOld = oldScalars.index(before: sOld)
            let prevNew = newScalars.index(before: sNew)
            if oldScalars[prevOld] != newScalars[prevNew] {
                break
            }
            sOld = prevOld
            sNew = prevNew
        }

        let prefixByteLimit = oldText.utf8.distance(from: oldText.startIndex, to: pOld)
        if let minChangedPrefixByte = earliestPrefixExceptionDifference(
            oldExceptions: oldExceptions,
            newExceptions: newExceptions,
            belowByte: prefixByteLimit
        ) {
            while oldText.utf8.distance(from: oldText.startIndex, to: pOld) > minChangedPrefixByte,
                  pOld > oldScalars.startIndex {
                pOld = oldScalars.index(before: pOld)
                pNew = newScalars.index(before: pNew)
            }
        }

        let suffixOldStartByte = oldText.utf8.distance(from: oldText.startIndex, to: sOld)
        let totalShift = newText.utf8.count - oldText.utf8.count
        if let maxChangedSuffixOldByte = latestSuffixExceptionDifference(
            oldExceptions: oldExceptions,
            newExceptions: newExceptions,
            fromOldByte: suffixOldStartByte,
            shift: totalShift
        ) {
            while oldText.utf8.distance(from: oldText.startIndex, to: sOld) <= maxChangedSuffixOldByte,
                  sOld < oldScalars.endIndex {
                sOld = oldScalars.index(after: sOld)
                sNew = newScalars.index(after: sNew)
            }
        }

        let byteStart = oldText.utf8.distance(from: oldText.startIndex, to: pOld)
        let oldByteEnd = oldText.utf8.distance(from: oldText.startIndex, to: sOld)
        let newByteEnd = newText.utf8.distance(from: newText.startIndex, to: sNew)
        let removed = oldExceptions.filter { $0.offset >= byteStart && $0.offset < oldByteEnd }
        let added = newExceptions.filter { $0.offset >= byteStart && $0.offset < newByteEnd }
        let utf16Loc = oldText.utf16.distance(from: oldText.startIndex, to: pOld)
        let delta = EolExceptionDelta(
            byteStart: byteStart,
            oldByteEnd: oldByteEnd,
            newByteEnd: newByteEnd,
            removed: removed,
            added: added
        )
        return (
            actionName,
            utf16Loc,
            String(oldText[pOld..<sOld]),
            String(newText[pNew..<sNew]),
            delta
        )
    }

    private func earliestPrefixExceptionDifference(
        oldExceptions: [EolException],
        newExceptions: [EolException],
        belowByte limit: Int
    ) -> Int? {
        let oldPrefix = oldExceptions.filter { $0.offset < limit }
        let newPrefix = newExceptions.filter { $0.offset < limit }
        let shared = min(oldPrefix.count, newPrefix.count)
        for idx in 0..<shared where oldPrefix[idx] != newPrefix[idx] {
            return min(oldPrefix[idx].offset, newPrefix[idx].offset)
        }
        if oldPrefix.count > shared {
            return oldPrefix[shared].offset
        }
        if newPrefix.count > shared {
            return newPrefix[shared].offset
        }
        return nil
    }

    private func latestSuffixExceptionDifference(
        oldExceptions: [EolException],
        newExceptions: [EolException],
        fromOldByte oldFloor: Int,
        shift: Int
    ) -> Int? {
        let oldSuffix = oldExceptions.filter { $0.offset >= oldFloor }
        let newSuffixShifted = newExceptions
            .filter { $0.offset >= oldFloor + shift }
            .map { EolException(offset: $0.offset - shift, eol: $0.eol) }
        if oldSuffix == newSuffixShifted {
            return nil
        }
        var oldIdx = oldSuffix.count - 1
        var newIdx = newSuffixShifted.count - 1
        while oldIdx >= 0 && newIdx >= 0 && oldSuffix[oldIdx] == newSuffixShifted[newIdx] {
            oldIdx -= 1
            newIdx -= 1
        }
        var maxOffset = -1
        if oldIdx >= 0 {
            maxOffset = max(maxOffset, oldSuffix[oldIdx].offset)
        }
        if newIdx >= 0 {
            maxOffset = max(maxOffset, newSuffixShifted[newIdx].offset)
        }
        return maxOffset >= oldFloor ? maxOffset : nil
    }

    @discardableResult
    func setEncoding(_ newEncoding: String) -> Bool {
        guard lossless, newEncoding != encoding else {
            return false
        }
        guard !exceedsSaveLimit(
            candidateText: text,
            encoding: newEncoding,
            eol: eol,
            exceptions: exceptions
        ) else {
            return false
        }
        encoding = newEncoding
        eolEpoch &+= 1
        latestBulkEdit = nil
        revision &+= 1
        return true
    }

    @discardableResult
    func setEol(_ newEol: String) -> Bool {
        guard lossless, (newEol != eol || !exceptions.isEmpty) else {
            return false
        }
        guard !exceedsSaveLimit(
            candidateText: text,
            encoding: encoding,
            eol: newEol,
            exceptions: []
        ) else {
            return false
        }
        exceptions = []
        eol = newEol
        eolEpoch &+= 1
        revision &+= 1
        return true
    }

    /// Converts character encoding to UTF-8 while keeping existing line breaks and initial lossy-decode lock.
    func convertToUtf8PreservingEols() -> Bool {
        guard !openedLossy else {
            return false
        }
        guard !exceedsSaveLimit(
            candidateText: text,
            encoding: "UTF-8",
            eol: eol,
            exceptions: exceptions
        ) else {
            return false
        }
        encoding = "UTF-8"
        lossless = true
        eolEpoch &+= 1
        latestBulkEdit = nil
        lastError = nil
        lastErrorWasLossy = false
        lastErrorWasDirectoryNotWritable = false
        revision &+= 1
        return true
    }

    /// Unlocks overwriting a document that decoded lossily after explicit user confirmation.
    @discardableResult
    func confirmLossyDecodeOverwriteToUtf8() -> Bool {
        guard !exceedsSaveLimit(
            candidateText: text,
            encoding: "UTF-8",
            eol: eol,
            exceptions: exceptions
        ) else {
            return false
        }
        encoding = "UTF-8"
        lossless = true
        openedLossy = false
        eolEpoch &+= 1
        latestBulkEdit = nil
        lastError = nil
        lastErrorWasLossy = false
        lastErrorWasDirectoryNotWritable = false
        revision &+= 1
        return true
    }

    func applyLoaded(_ decoded: DecodedDocument, loadGeneration: UInt64 = 0) {
        text = decoded.text
        cachedNewlineCount = Self.countNewlines(in: decoded.text.utf8)
        encoding = decoded.encoding
        eol = decoded.eol
        exceptions = decoded.exceptions
        lossless = decoded.lossless
        openedLossy = !decoded.lossless
        syncedLoadGeneration = loadGeneration
        eolEpoch &+= 1
        latestBulkEdit = nil
        lastError = nil
        lastErrorWasLossy = false
        lastErrorWasDirectoryNotWritable = false
        revision &+= 1
    }
}

/// `UIDocument` subclass routing reads and writes exclusively through `safe_save` bound identity checks.
class TesseraBoundDocument: UIDocument, @unchecked Sendable {
    private let state = LockedDocumentState()
    @MainActor private var cachedModel: TesseraDocumentModel?

    @MainActor
    var model: TesseraDocumentModel {
        if let cachedModel {
            return cachedModel
        }
        let loaded = state.readLoadedState()
        let created = TesseraDocumentModel(snapshot: loaded.snapshot, loadGeneration: loaded.generation)
        created.isDocumentEditingDisabled = documentState.contains(.editingDisabled)
        cachedModel = created
        return created
    }

    @MainActor
    func refreshDocumentState() {
        model.isDocumentEditingDisabled = documentState.contains(.editingDisabled)
    }

    /// Runs a detached full-document background operation only when no previous job on this document
    /// is still executing, preventing stacked regex/line jobs if a sheet is dismissed and reopened.
    @MainActor
    func runBoundedBackgroundOperation<T: Sendable>(
        _ work: @escaping @Sendable () throws -> T
    ) async throws -> T? {
        guard !model.isBackgroundOperationRunning else {
            return nil
        }
        model.isBackgroundOperationRunning = true
        defer { model.isBackgroundOperationRunning = false }
        return try await Task.detached(priority: .userInitiated) {
            try work()
        }.value
    }

    @MainActor
    private var isMutationBlocked: Bool {
        let disabled = documentState.contains(.editingDisabled)
        if model.isDocumentEditingDisabled != disabled {
            model.isDocumentEditingDisabled = disabled
        }
        return model.isClosing || disabled
    }

    @MainActor
    func syncFromState() {
        let loaded = state.readLoadedState()
        if loaded.generation != model.syncedLoadGeneration {
            model.applyLoaded(loaded.snapshot.asDecoded, loadGeneration: loaded.generation)
        }
        if let drained = state.drainError() {
            model.lastError = drained.message
            model.lastErrorWasLossy = drained.wasLossy
            model.lastErrorWasDirectoryNotWritable = drained.wasDirectoryNotWritable
        }
        refreshDocumentState()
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
        guard !isMutationBlocked, !syncIfReloaded() else {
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
    func applyMultiRangeCanvasEdit(
        ranges: [(location: Int, length: Int)],
        replacement: String,
        preserveBreaks: Bool = false,
        expectedLoadGeneration: UInt64? = nil
    ) -> MultiRangeEditResult {
        if let expectedLoadGeneration, expectedLoadGeneration != state.currentLoadGeneration() {
            syncFromState()
            return .rejected
        }
        guard !isMutationBlocked, !syncIfReloaded() else {
            return .rejected
        }
        let expectedGen = model.syncedLoadGeneration
        let outcome = model.applyUtf16MultiRangeEdit(
            ranges: ranges,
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
        guard !isMutationBlocked, !syncIfReloaded() else {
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
    func applyUndoDelta(
        location: Int,
        replaceLength: Int,
        fragment: String,
        exceptionDelta: EolExceptionDelta,
        expectedLoadGeneration: UInt64,
        expectedEolEpoch: UInt64
    ) -> UInt64? {
        guard !isMutationBlocked,
              expectedLoadGeneration == state.currentLoadGeneration(),
              !syncIfReloaded(),
              model.eolEpoch == expectedEolEpoch else {
            return nil
        }
        guard model.applyDeltaEdit(
            location: location,
            replaceLength: replaceLength,
            fragment: fragment,
            exceptionDelta: exceptionDelta
        ), commitSnapshotIfCurrent(expectedLoadGeneration) else {
            return nil
        }
        updateChangeCount(.done)
        return model.revision
    }

    @MainActor
    @discardableResult
    func applyBatchUndoDelta(
        segments: [BatchUndoSegment],
        expectedLoadGeneration: UInt64,
        expectedEolEpoch: UInt64
    ) -> UInt64? {
        guard !isMutationBlocked,
              expectedLoadGeneration == state.currentLoadGeneration(),
              !syncIfReloaded(),
              model.eolEpoch == expectedEolEpoch else {
            return nil
        }
        guard model.applyBatchDeltaEdits(segments),
              commitSnapshotIfCurrent(expectedLoadGeneration) else {
            return nil
        }
        updateChangeCount(.done)
        return model.revision
    }

    @MainActor
    @discardableResult
    func restoreSnapshot(
        text: String,
        exceptions: [EolException],
        expectedLoadGeneration: UInt64
    ) -> Bool {
        guard !isMutationBlocked,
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
    func clearBulkEditIfMatching(_ id: UInt64) {
        model.clearBulkEditIfMatching(id)
    }

    @MainActor
    @discardableResult
    func applyReplaceAll(
        text: String,
        exceptions: [EolException],
        expectedRevision: UInt64,
        actionName: String = "Replace All"
    ) -> ReplaceApplyStatus {
        guard !isMutationBlocked, !syncIfReloaded(),
              model.revision == expectedRevision,
              model.lossless else {
            return .staleRevision
        }
        guard !text.utf8.elementsEqual(model.text.utf8) || exceptions != model.exceptions else {
            return .unchanged
        }
        let expectedGen = model.syncedLoadGeneration
        guard model.applyTextAndExceptions(
            text: text,
            exceptions: exceptions,
            recordBulkActionName: actionName
        ), commitSnapshotIfCurrent(expectedGen) else {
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
        applyReplaceAll(
            text: text,
            exceptions: exceptions,
            expectedRevision: expectedRevision,
            actionName: "Line Operation"
        )
    }

    @MainActor
    @discardableResult
    func updateEncoding(_ newEncoding: String) -> Bool {
        guard !isMutationBlocked, !syncIfReloaded() else {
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
        guard !isMutationBlocked, !syncIfReloaded() else {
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
        guard !isMutationBlocked, !syncIfReloaded() else {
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
    @discardableResult
    func confirmLossyDecodeOverwriteToUtf8(expectedLoadGeneration: UInt64? = nil) -> Bool {
        if let expectedLoadGeneration,
           expectedLoadGeneration != state.currentLoadGeneration()
           || expectedLoadGeneration != model.syncedLoadGeneration {
            syncFromState()
            model.lastError = "The file reloaded from disk. Review the updated contents and confirm again before overwriting."
            model.lastErrorWasLossy = false
            return false
        }
        guard !isMutationBlocked, !syncIfReloaded() else {
            return false
        }
        let expectedGen = model.syncedLoadGeneration
        guard model.confirmLossyDecodeOverwriteToUtf8(), commitSnapshotIfCurrent(expectedGen) else {
            return false
        }
        updateChangeCount(.done)
        return true
    }

    @MainActor
    func acceptsRecovery(for version: TesseraDocumentModel.Version) -> Bool {
        guard !model.isClosing else { return false }
        guard !syncIfReloaded(), model.version == version else {
            model.lastError = "Document changed. Review the current text before trying again."
            model.lastErrorWasLossy = false
            model.lastErrorWasDirectoryNotWritable = false
            return false
        }
        return true
    }

    @MainActor
    func allowLossySaveOnce(for version: TesseraDocumentModel.Version) -> Bool {
        guard acceptsRecovery(for: version),
              state.requestLossySaveOnce(for: version.loadGeneration) else { return false }
        model.lastError = nil
        model.lastErrorWasLossy = false
        model.lastErrorWasDirectoryNotWritable = false
        return true
    }

    enum CloseResult { case closed, saveFailed, keptOpen }

    /// A discard applies only to the snapshot approved in the alert or exported by the picker.
    @MainActor
    func closeForEditor(discarding version: TesseraDocumentModel.Version? = nil) async -> CloseResult {
        guard !model.isClosing else { return .keptOpen }
        if let version, !acceptsRecovery(for: version) { return .keptOpen }
        model.isClosing = true
        let wasDirty = hasUnsavedChanges
        if version != nil {
            updateChangeCount(.cleared)
        } else if wasDirty && model.lossless {
            let saved = await withCheckedContinuation { done in
                save(to: fileURL, for: .forOverwriting) { done.resume(returning: $0) }
            }
            syncFromState()
            guard saved else {
                model.isClosing = false
                return .saveFailed
            }
        }

        let closed = await withCheckedContinuation { done in
            close { done.resume(returning: $0) }
        }
        syncFromState()
        if closed { return .closed }
        model.isClosing = false
        if wasDirty, let version, model.version == version {
            updateChangeCount(.done)
        }
        model.lastError = "Unable to close the document. Your text is still open."
        model.lastErrorWasLossy = false
        model.lastErrorWasDirectoryNotWritable = false
        return .keptOpen
    }

    @MainActor
    func exportCopy(
        to url: URL,
        convertToUtf8: Bool,
        allowLossy: Bool,
        encodingOverride: String? = nil
    ) throws {
        let current = model.snapshot
        let targetEncoding = encodingOverride ?? (convertToUtf8 ? "UTF-8" : current.encoding)
        let effectiveAllowLossy = (encodingOverride != nil || convertToUtf8) ? false : allowLossy
        _ = try TesseraCoreBridge.writeBound(
            url: url,
            binding: nil,
            text: current.text,
            encoding: targetEncoding,
            eol: current.eol,
            exceptions: current.exceptions,
            allowLossy: effectiveAllowLossy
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
        do {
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
        } catch TesseraCoreError.directoryNotWritable {
            throw TesseraCoreError.directoryNotWritable(
                "This folder does not allow creating a temporary staging file for safe atomic save. Use “Save a Copy…” to save your changes elsewhere."
            )
        }
    }

    nonisolated override func handleError(_ error: Error, userInteractionPermitted: Bool) {
        state.recordError(error)
        let ref = WeakDocumentRef(self)
        Task { @MainActor in
            ref.document?.syncFromState()
        }
        super.handleError(error, userInteractionPermitted: userInteractionPermitted)
    }
}
