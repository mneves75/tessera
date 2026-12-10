import Foundation

extension String {
    /// Checks raw UTF-8/UTF-16 code units rather than Character graphemes because Swift treats `\r\n` as a single `Character`.
    var containsCarriageReturnCodeUnit: Bool {
        utf8.contains(0x0D)
    }

    /// Normalizes `\r\n` and `\r` scalars into `\n` at scalar boundaries so CRLF is never split or skipped.
    var normalizedToLF: String {
        guard containsCarriageReturnCodeUnit else {
            return self
        }
        var out = String()
        out.reserveCapacity(utf8.count)
        var sawCR = false
        for scalar in unicodeScalars {
            if scalar.value == 0x0D {
                out.append("\n")
                sawCR = true
            } else if scalar.value == 0x0A && sawCR {
                sawCR = false
            } else {
                sawCR = false
                out.unicodeScalars.append(scalar)
            }
        }
        return out
    }
}

struct EolException: Sendable, Equatable {
    let offset: Int
    let eol: String
}

struct DecodedDocument: Sendable, Equatable {
    let text: String
    let encoding: String
    let eol: String
    let exceptions: [EolException]
    let lossless: Bool
}

struct BoundReadResult: Sendable {
    let decoded: DecodedDocument
    let binding: SafeSaveBinding
}

struct RegexMatch: Sendable, Equatable, Identifiable {
    let index: Int
    let utf16Start: Int
    let utf16End: Int
    let byteStart: Int
    let byteEnd: Int

    var id: Int { index }
}

struct SearchResult: Sendable, Equatable {
    let matches: [RegexMatch]
    let truncated: Bool
}

struct ReplaceResult: Sendable, Equatable {
    let text: String
    let exceptions: [EolException]
    let count: Int
    let truncated: Bool
}

struct TransformResult: Sendable, Equatable {
    let text: String
    let exceptions: [EolException]
}

struct RangeEditResult: Sendable, Equatable {
    let widenBefore: Int
    let widenAfter: Int
    let text: String
    let exceptions: [EolException]
}

struct MultiRangeEditInput: Encodable, Sendable, Equatable {
    let byteStart: Int
    let byteEnd: Int
    let replacement: String
    let preserveBreaks: Bool
}

struct MultiRangeSegment: Sendable, Equatable {
    let byteStart: Int
    let byteEnd: Int
    let text: String
    let localExceptions: [EolException]
}

struct MultiRangeReconcileResult: Sendable, Equatable {
    let segments: [MultiRangeSegment]
    let exceptions: [EolException]
}

struct TextStats: Sendable, Equatable {
    let lines: Int
    let words: Int
    let chars: Int
    let bytes: Int
}

/// Owns an opaque `safe_save::FileBinding` (`TesseraBoundFile *`) across read and write calls.
final class SafeSaveBinding: @unchecked Sendable {
    private let lock = NSLock()
    private var raw: OpaquePointer?

    init(raw: OpaquePointer?) {
        self.raw = raw
    }

    deinit {
        lock.lock()
        let ptr = raw
        raw = nil
        lock.unlock()
        if let ptr {
            tessera_ios_binding_free(ptr)
        }
    }

    func withRawPointer<R>(_ body: (inout OpaquePointer?) throws -> R) rethrows -> R {
        lock.lock()
        defer { lock.unlock() }
        return try body(&raw)
    }
}

enum TesseraCoreError: LocalizedError, Sendable {
    case coreFailure(String)
    case lossyEncoding(String)
    case directoryNotWritable(String)
    case malformedResponse

    var errorDescription: String? {
        switch self {
        case .coreFailure(let message),
             .lossyEncoding(let message),
             .directoryNotWritable(let message):
            return message
        case .malformedResponse:
            return "Invalid response from Tessera native core."
        }
    }
}

private struct DecodeEnvelope: Decodable {
    let ok: Bool
    let text: String?
    let encoding: String?
    let eol: String?
    let exceptions: [RawException]?
    let lossless: Bool?
    let error: String?

    struct RawException: Decodable {
        let offset: Int
        let eol: String

        init(from decoder: Decoder) throws {
            var container = try decoder.unkeyedContainer()
            offset = try container.decode(Int.self)
            eol = try container.decode(String.self)
        }
    }
}

private struct WriteEnvelope: Decodable {
    let ok: Bool
    let lossyEncoding: Bool?
    let directoryNotWritable: Bool?
    let error: String?
}

private struct StatusEnvelope: Decodable {
    let ok: Bool
    let error: String?
}

private struct ReconcileEnvelope: Decodable {
    let ok: Bool
    let exceptions: [DecodeEnvelope.RawException]?
    let error: String?
}

private struct SearchEnvelope: Decodable {
    struct Item: Decodable {
        let utf16Start: Int
        let utf16End: Int
        let byteStart: Int
        let byteEnd: Int
    }

    let ok: Bool
    let matches: [Item]
    let truncated: Bool
    let error: String?
}

private struct ReplaceEnvelope: Decodable {
    let ok: Bool
    let text: String?
    let exceptions: [DecodeEnvelope.RawException]?
    let count: Int
    let truncated: Bool
    let error: String?
}

private struct TransformEnvelope: Decodable {
    let ok: Bool
    let text: String?
    let exceptions: [DecodeEnvelope.RawException]?
    let error: String?
}

private struct RangeEditEnvelope: Decodable {
    let ok: Bool
    let widenBefore: Int
    let widenAfter: Int
    let text: String?
    let exceptions: [DecodeEnvelope.RawException]?
    let error: String?

    enum CodingKeys: String, CodingKey {
        case ok
        case widenBefore = "widen_before"
        case widenAfter = "widen_after"
        case text
        case exceptions
        case error
    }
}

private struct MultiRangeEditEnvelope: Decodable {
    struct SegmentItem: Decodable {
        let byteStart: Int
        let byteEnd: Int
        let text: String
        let localExceptions: [DecodeEnvelope.RawException]
    }

    let ok: Bool
    let segments: [SegmentItem]
    let exceptions: [DecodeEnvelope.RawException]?
    let error: String?
}

private struct StatsEnvelope: Decodable {
    let lines: Int
    let words: Int
    let chars: Int
    let bytes: Int
}

enum TesseraCoreBridge {
    static let supportedEncodings: [String] = [
        "UTF-8",
        "UTF-8 BOM",
        "UTF-16 LE",
        "UTF-16 BE",
        "UTF-16 LE No BOM",
        "UTF-16 BE No BOM",
        "Windows-1252",
    ]

    static let supportedEols: [String] = ["LF", "CRLF", "CR"]

    static func formatPickerEncodings(including current: String) -> [String] {
        guard !current.isEmpty, !supportedEncodings.contains(current) else {
            return supportedEncodings
        }
        return supportedEncodings + [current]
    }

    static func decode(data: Data) throws -> DecodedDocument {
        let jsonData: Data = try data.withUnsafeBytes { rawBuffer in
            let ptr = rawBuffer.bindMemory(to: UInt8.self).baseAddress
            let cJson = tessera_ios_decode_json(ptr, rawBuffer.count)
            return try takeOwnedJsonData(cJson)
        }
        return try parseDecodedEnvelope(jsonData)
    }

    static func readBound(url: URL) throws -> BoundReadResult {
        let path = url.path(percentEncoded: false)
        var rawPtr: OpaquePointer?
        let jsonData: Data = try withUtf8Bytes(path) { pathPtr, pathLen in
            let cJson = tessera_ios_read_bound_json(pathPtr, pathLen, &rawPtr)
            return try takeOwnedJsonData(cJson)
        }
        let binding = SafeSaveBinding(raw: rawPtr)
        let decoded = try parseDecodedEnvelope(jsonData)
        return BoundReadResult(decoded: decoded, binding: binding)
    }

    static func writeBound(
        url: URL,
        binding: SafeSaveBinding?,
        text: String,
        encoding: String,
        eol: String,
        exceptions: [EolException] = [],
        allowLossy: Bool = false
    ) throws -> SafeSaveBinding {
        let path = url.path(percentEncoded: false)
        let exceptionsJson = try encodeExceptionsJson(exceptions)

        func invokeWrite(_ rawSlot: inout OpaquePointer?) throws -> Data {
            try withUtf8Bytes(path) { pathPtr, pathLen in
                try withUtf8Bytes(text) { textPtr, textLen in
                    try encoding.withCString { cEncoding in
                        try eol.withCString { cEol in
                            return try withOptionalCString(exceptionsJson) { cExc in
                                let cJson = tessera_ios_write_bound_json(
                                    pathPtr,
                                    pathLen,
                                    &rawSlot,
                                    textPtr,
                                    textLen,
                                    cEncoding,
                                    cEol,
                                    cExc,
                                    allowLossy
                                )
                                return try takeOwnedJsonData(cJson)
                            }
                        }
                    }
                }
            }
        }

        let targetBinding: SafeSaveBinding
        let jsonData: Data
        if let binding {
            targetBinding = binding
            jsonData = try binding.withRawPointer { rawSlot in
                try invokeWrite(&rawSlot)
            }
        } else {
            var newRaw: OpaquePointer?
            jsonData = try invokeWrite(&newRaw)
            targetBinding = SafeSaveBinding(raw: newRaw)
        }

        let response = try JSONDecoder().decode(WriteEnvelope.self, from: jsonData)
        guard response.ok else {
            let message = response.error ?? "Failed to write bound document."
            if response.lossyEncoding == true {
                throw TesseraCoreError.lossyEncoding(message)
            }
            if response.directoryNotWritable == true {
                throw TesseraCoreError.directoryNotWritable(message)
            }
            throw TesseraCoreError.coreFailure(message)
        }
        return targetBinding
    }

    static func verifyBound(url: URL, binding: SafeSaveBinding?) throws {
        let path = url.path(percentEncoded: false)
        let invokeVerify: (OpaquePointer?) throws -> Data = { raw in
            try withUtf8Bytes(path) { pathPtr, pathLen in
                let cJson = tessera_ios_verify_bound_json(pathPtr, pathLen, raw)
                return try takeOwnedJsonData(cJson)
            }
        }
        let jsonData: Data
        if let binding {
            jsonData = try binding.withRawPointer { rawSlot in
                try invokeVerify(rawSlot)
            }
        } else {
            jsonData = try invokeVerify(nil)
        }
        let response = try JSONDecoder().decode(StatusEnvelope.self, from: jsonData)
        guard response.ok else {
            throw TesseraCoreError.coreFailure(
                response.error ?? "Document changed on disk; save aborted."
            )
        }
    }

    static func captureBinding(url: URL, requireFile: Bool) throws -> SafeSaveBinding {
        let path = url.path(percentEncoded: false)
        var rawPtr: OpaquePointer?
        let jsonData: Data = try withUtf8Bytes(path) { pathPtr, pathLen in
            let cJson = tessera_ios_capture_binding_json(pathPtr, pathLen, requireFile, &rawPtr)
            return try takeOwnedJsonData(cJson)
        }
        let binding = SafeSaveBinding(raw: rawPtr)
        let response = try JSONDecoder().decode(StatusEnvelope.self, from: jsonData)
        guard response.ok else {
            throw TesseraCoreError.coreFailure(
                response.error ?? "Failed to bind destination file."
            )
        }
        return binding
    }

    static func reconcileExceptions(
        from oldText: String,
        to newText: String,
        exceptions: [EolException]
    ) throws -> [EolException] {
        guard !exceptions.isEmpty, !oldText.utf8.elementsEqual(newText.utf8) else {
            return exceptions
        }
        let exceptionsJson = try encodeExceptionsJson(exceptions)
        let jsonData: Data = try withUtf8Bytes(oldText) { oldPtr, oldLen in
            try withUtf8Bytes(newText) { newPtr, newLen in
                try withOptionalCString(exceptionsJson) { cExc in
                    let cJson = tessera_ios_reconcile_exceptions_json(
                        oldPtr,
                        oldLen,
                        newPtr,
                        newLen,
                        cExc
                    )
                    return try takeOwnedJsonData(cJson)
                }
            }
        }
        let response = try JSONDecoder().decode(ReconcileEnvelope.self, from: jsonData)
        guard response.ok else {
            throw TesseraCoreError.coreFailure(
                response.error ?? "Failed to reconcile line endings."
            )
        }
        return (response.exceptions ?? []).map { EolException(offset: $0.offset, eol: $0.eol) }
    }

    static func encode(
        text: String,
        encoding: String,
        eol: String,
        exceptions: [EolException] = []
    ) throws -> Data {
        let exceptionsJson = try encodeExceptionsJson(exceptions)

        var outLen: Int = 0
        let ptr: UnsafeMutablePointer<UInt8>? = withUtf8Bytes(text) { textPtr, textLen in
            encoding.withCString { cEncoding in
                eol.withCString { cEol in
                    withOptionalCString(exceptionsJson) { cExc in
                        tessera_ios_encode(textPtr, textLen, cEncoding, cEol, cExc, &outLen)
                    }
                }
            }
        }
        guard let ptr else {
            throw TesseraCoreError.coreFailure("Failed to encode document as \(encoding) (\(eol)).")
        }
        defer {
            tessera_ios_bytes_free(ptr, outLen)
        }
        return Data(bytes: ptr, count: outLen)
    }

    static func regexSearch(
        text: String,
        pattern: String,
        matchCase: Bool,
        dotMatchesNewline: Bool,
        eol: String = "LF",
        exceptions: [EolException] = []
    ) throws -> SearchResult {
        let exceptionsJson = try encodeExceptionsJson(exceptions)
        let jsonData: Data = try withUtf8Bytes(text) { textPtr, textLen in
            try withUtf8Bytes(pattern) { patPtr, patLen in
                try eol.withCString { cEol in
                    try withOptionalCString(exceptionsJson) { cExc in
                        let cJson = tessera_ios_regex_search_json(
                            textPtr,
                            textLen,
                            patPtr,
                            patLen,
                            cEol,
                            cExc,
                            matchCase,
                            dotMatchesNewline
                        )
                        return try takeOwnedJsonData(cJson)
                    }
                }
            }
        }
        let response = try JSONDecoder().decode(SearchEnvelope.self, from: jsonData)
        guard response.ok else {
            throw TesseraCoreError.coreFailure(response.error ?? "Invalid regular expression.")
        }
        let matches = response.matches.enumerated().map { index, item in
            RegexMatch(
                index: index,
                utf16Start: item.utf16Start,
                utf16End: item.utf16End,
                byteStart: item.byteStart,
                byteEnd: item.byteEnd
            )
        }
        return SearchResult(matches: matches, truncated: response.truncated)
    }

    static func regexReplaceAll(
        text: String,
        pattern: String,
        replacement: String,
        matchCase: Bool,
        dotMatchesNewline: Bool,
        encoding: String = "UTF-8",
        eol: String = "LF",
        exceptions: [EolException] = []
    ) throws -> ReplaceResult {
        let exceptionsJson = try encodeExceptionsJson(exceptions)
        let jsonData: Data = try withUtf8Bytes(text) { textPtr, textLen in
            try withUtf8Bytes(pattern) { patPtr, patLen in
                try withUtf8Bytes(replacement) { repPtr, repLen in
                    try encoding.withCString { cEncoding in
                        try eol.withCString { cEol in
                            try withOptionalCString(exceptionsJson) { cExc in
                                let cJson = tessera_ios_regex_replace_json(
                                    textPtr,
                                    textLen,
                                    patPtr,
                                    patLen,
                                    repPtr,
                                    repLen,
                                    cEncoding,
                                    cEol,
                                    cExc,
                                    matchCase,
                                    dotMatchesNewline
                                )
                                return try takeOwnedJsonData(cJson)
                            }
                        }
                    }
                }
            }
        }
        let response = try JSONDecoder().decode(ReplaceEnvelope.self, from: jsonData)
        guard response.ok, let updated = response.text else {
            throw TesseraCoreError.coreFailure(response.error ?? "Regex replace failed.")
        }
        let updatedExceptions = (response.exceptions ?? []).map {
            EolException(offset: $0.offset, eol: $0.eol)
        }
        return ReplaceResult(
            text: updated,
            exceptions: updatedExceptions,
            count: response.count,
            truncated: response.truncated
        )
    }

    static func transformLines(
        text: String,
        operation: String,
        encoding: String = "UTF-8",
        eol: String = "LF",
        exceptions: [EolException] = []
    ) throws -> TransformResult {
        let exceptionsJson = try encodeExceptionsJson(exceptions)
        let jsonData: Data = try withUtf8Bytes(text) { textPtr, textLen in
            try operation.withCString { cOp in
                try encoding.withCString { cEncoding in
                    try eol.withCString { cEol in
                        try withOptionalCString(exceptionsJson) { cExc in
                            let cJson = tessera_ios_transform_lines_json(
                                textPtr,
                                textLen,
                                cOp,
                                cEncoding,
                                cEol,
                                cExc
                            )
                            return try takeOwnedJsonData(cJson)
                        }
                    }
                }
            }
        }
        return try decodeTransformResult(jsonData, fallbackError: "Line transform failed.")
    }

    static func reconcileRangeEdit(
        byteStart: Int,
        byteEnd: Int,
        replacement: String,
        eol: String = "LF",
        exceptions: [EolException] = [],
        preserveBreaks: Bool = false,
        hasBreakBefore: Bool = false,
        hasBreakAfter: Bool = false
    ) throws -> RangeEditResult {
        guard byteStart >= 0, byteEnd >= byteStart else {
            throw TesseraCoreError.coreFailure("Invalid UTF-8 byte edit range.")
        }
        let exceptionsJson = try encodeExceptionsJson(exceptions)
        let jsonData: Data = try withUtf8Bytes(replacement) { repPtr, repLen in
            try eol.withCString { cEol in
                try withOptionalCString(exceptionsJson) { cExc in
                    let cJson = tessera_ios_reconcile_range_edit_json(
                        byteStart,
                        byteEnd,
                        repPtr,
                        repLen,
                        cEol,
                        cExc,
                        preserveBreaks,
                        hasBreakBefore,
                        hasBreakAfter
                    )
                    return try takeOwnedJsonData(cJson)
                }
            }
        }
        let response = try JSONDecoder().decode(RangeEditEnvelope.self, from: jsonData)
        guard response.ok, let updated = response.text else {
            throw TesseraCoreError.coreFailure(response.error ?? "Edit reconciliation failed.")
        }
        let updatedExceptions = (response.exceptions ?? []).map {
            EolException(offset: $0.offset, eol: $0.eol)
        }
        return RangeEditResult(
            widenBefore: response.widenBefore,
            widenAfter: response.widenAfter,
            text: updated,
            exceptions: updatedExceptions
        )
    }

    static func reconcileMultiRangeEdit(
        text: String,
        eol: String = "LF",
        exceptions: [EolException] = [],
        edits: [MultiRangeEditInput]
    ) throws -> MultiRangeReconcileResult {
        guard !edits.isEmpty else {
            return MultiRangeReconcileResult(segments: [], exceptions: exceptions)
        }
        let exceptionsJson = try encodeExceptionsJson(exceptions)
        let editsData = try JSONEncoder().encode(edits)
        guard let editsJson = String(data: editsData, encoding: .utf8) else {
            throw TesseraCoreError.malformedResponse
        }
        let jsonData: Data = try withUtf8Bytes(text) { textPtr, textLen in
            try eol.withCString { cEol in
                try withOptionalCString(exceptionsJson) { cExc in
                    try editsJson.withCString { cEdits in
                        let cJson = tessera_ios_reconcile_multi_range_edit_json(
                            textPtr,
                            textLen,
                            cEol,
                            cExc,
                            cEdits
                        )
                        return try takeOwnedJsonData(cJson)
                    }
                }
            }
        }
        let response = try JSONDecoder().decode(MultiRangeEditEnvelope.self, from: jsonData)
        guard response.ok else {
            throw TesseraCoreError.coreFailure(
                response.error ?? "Multi-range edit reconciliation failed."
            )
        }
        let segments = response.segments.map { seg in
            MultiRangeSegment(
                byteStart: seg.byteStart,
                byteEnd: seg.byteEnd,
                text: seg.text,
                localExceptions: seg.localExceptions.map { EolException(offset: $0.offset, eol: $0.eol) }
            )
        }
        let updatedExceptions = (response.exceptions ?? []).map {
            EolException(offset: $0.offset, eol: $0.eol)
        }
        return MultiRangeReconcileResult(segments: segments, exceptions: updatedExceptions)
    }

    private static func decodeTransformResult(
        _ jsonData: Data,
        fallbackError: String
    ) throws -> TransformResult {
        let response = try JSONDecoder().decode(TransformEnvelope.self, from: jsonData)
        guard response.ok, let updated = response.text else {
            throw TesseraCoreError.coreFailure(response.error ?? fallbackError)
        }
        let updatedExceptions = (response.exceptions ?? []).map {
            EolException(offset: $0.offset, eol: $0.eol)
        }
        return TransformResult(text: updated, exceptions: updatedExceptions)
    }

    static func stats(for text: String) -> TextStats {
        let jsonData: Data? = withUtf8Bytes(text) { textPtr, textLen in
            let cJson = tessera_ios_text_stats_json(textPtr, textLen)
            return try? takeOwnedJsonData(cJson)
        }
        guard let jsonData,
              let parsed = try? JSONDecoder().decode(StatsEnvelope.self, from: jsonData) else {
            return TextStats(lines: 1, words: 0, chars: text.count, bytes: text.utf8.count)
        }
        return TextStats(
            lines: parsed.lines,
            words: parsed.words,
            chars: parsed.chars,
            bytes: parsed.bytes
        )
    }

    private static func parseDecodedEnvelope(_ jsonData: Data) throws -> DecodedDocument {
        let response = try JSONDecoder().decode(DecodeEnvelope.self, from: jsonData)
        guard response.ok,
              let text = response.text,
              let encoding = response.encoding,
              let eol = response.eol,
              let lossless = response.lossless else {
            throw TesseraCoreError.coreFailure(response.error ?? "Failed to decode document.")
        }
        let exceptions = (response.exceptions ?? []).map {
            EolException(offset: $0.offset, eol: $0.eol)
        }
        return DecodedDocument(
            text: text,
            encoding: encoding,
            eol: eol,
            exceptions: exceptions,
            lossless: lossless
        )
    }

    private static func encodeExceptionsJson(_ exceptions: [EolException]) throws -> String? {
        guard !exceptions.isEmpty else {
            return nil
        }
        let payload: [[Any]] = exceptions.map { [$0.offset, $0.eol] }
        let data = try JSONSerialization.data(withJSONObject: payload)
        return String(data: data, encoding: .utf8)
    }

    private static func withOptionalCString<R>(
        _ string: String?,
        _ body: (UnsafePointer<CChar>?) throws -> R
    ) rethrows -> R {
        guard let string else {
            return try body(nil)
        }
        return try string.withCString { ptr in
            try body(ptr)
        }
    }

    private static func withUtf8Bytes<R>(
        _ string: String,
        _ body: (UnsafePointer<UInt8>?, Int) throws -> R
    ) rethrows -> R {
        let utf8 = Array(string.utf8)
        if utf8.isEmpty {
            return try body(nil, 0)
        }
        return try utf8.withUnsafeBufferPointer { buffer in
            try body(buffer.baseAddress, buffer.count)
        }
    }

    private static func takeOwnedJsonData(_ cString: UnsafeMutablePointer<CChar>?) throws -> Data {
        guard let cString else {
            throw TesseraCoreError.malformedResponse
        }
        defer {
            tessera_ios_string_free(cString)
        }
        let json = String(cString: cString)
        guard let data = json.data(using: .utf8) else {
            throw TesseraCoreError.malformedResponse
        }
        return data
    }
}
