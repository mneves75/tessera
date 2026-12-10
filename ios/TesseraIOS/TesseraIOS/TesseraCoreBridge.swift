import Foundation

struct DecodedDocument: Sendable, Equatable {
    let text: String
    let encoding: String
    let eol: String
    let lossless: Bool
}

struct RegexMatch: Sendable, Equatable, Identifiable {
    let utf16Start: Int
    let utf16End: Int
    let byteStart: Int
    let byteEnd: Int

    var id: Int { byteStart }
}

struct TextStats: Sendable, Equatable {
    let lines: Int
    let words: Int
    let chars: Int
    let bytes: Int
}

enum TesseraCoreError: LocalizedError, Sendable {
    case coreFailure(String)
    case malformedResponse

    var errorDescription: String? {
        switch self {
        case .coreFailure(let message):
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
    let lossless: Bool?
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
    let error: String?
}

private struct ReplaceEnvelope: Decodable {
    let ok: Bool
    let text: String?
    let count: Int
    let error: String?
}

private struct TransformEnvelope: Decodable {
    let ok: Bool
    let text: String?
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
        "Windows-1252",
    ]

    static let supportedEols: [String] = ["LF", "CRLF", "CR"]

    static func decode(data: Data) throws -> DecodedDocument {
        let jsonData: Data = try data.withUnsafeBytes { rawBuffer in
            let ptr = rawBuffer.bindMemory(to: UInt8.self).baseAddress
            let cJson = tessera_ios_decode_json(ptr, rawBuffer.count)
            return try takeOwnedJsonData(cJson)
        }
        let response = try JSONDecoder().decode(DecodeEnvelope.self, from: jsonData)
        guard response.ok,
              let text = response.text,
              let encoding = response.encoding,
              let eol = response.eol,
              let lossless = response.lossless else {
            throw TesseraCoreError.coreFailure(response.error ?? "Failed to decode document.")
        }
        return DecodedDocument(text: text, encoding: encoding, eol: eol, lossless: lossless)
    }

    static func encode(text: String, encoding: String, eol: String) throws -> Data {
        var outLen: Int = 0
        let ptr: UnsafeMutablePointer<UInt8>? = text.withCString { cText in
            encoding.withCString { cEncoding in
                eol.withCString { cEol in
                    tessera_ios_encode(cText, cEncoding, cEol, &outLen)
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
        dotMatchesNewline: Bool
    ) throws -> [RegexMatch] {
        let jsonData: Data = try text.withCString { cText in
            try pattern.withCString { cPattern in
                let cJson = tessera_ios_regex_search_json(
                    cText,
                    cPattern,
                    matchCase,
                    dotMatchesNewline
                )
                return try takeOwnedJsonData(cJson)
            }
        }
        let response = try JSONDecoder().decode(SearchEnvelope.self, from: jsonData)
        guard response.ok else {
            throw TesseraCoreError.coreFailure(response.error ?? "Invalid regular expression.")
        }
        return response.matches.map {
            RegexMatch(
                utf16Start: $0.utf16Start,
                utf16End: $0.utf16End,
                byteStart: $0.byteStart,
                byteEnd: $0.byteEnd
            )
        }
    }

    static func regexReplaceAll(
        text: String,
        pattern: String,
        replacement: String,
        matchCase: Bool,
        dotMatchesNewline: Bool
    ) throws -> (text: String, count: Int) {
        let jsonData: Data = try text.withCString { cText in
            try pattern.withCString { cPattern in
                try replacement.withCString { cReplacement in
                    let cJson = tessera_ios_regex_replace_json(
                        cText,
                        cPattern,
                        cReplacement,
                        matchCase,
                        dotMatchesNewline
                    )
                    return try takeOwnedJsonData(cJson)
                }
            }
        }
        let response = try JSONDecoder().decode(ReplaceEnvelope.self, from: jsonData)
        guard response.ok, let updated = response.text else {
            throw TesseraCoreError.coreFailure(response.error ?? "Regex replace failed.")
        }
        return (updated, response.count)
    }

    static func transformLines(text: String, operation: String) throws -> String {
        let jsonData: Data = try text.withCString { cText in
            try operation.withCString { cOp in
                let cJson = tessera_ios_transform_lines_json(cText, cOp)
                return try takeOwnedJsonData(cJson)
            }
        }
        let response = try JSONDecoder().decode(TransformEnvelope.self, from: jsonData)
        guard response.ok, let updated = response.text else {
            throw TesseraCoreError.coreFailure(response.error ?? "Line transform failed.")
        }
        return updated
    }

    static func stats(for text: String) -> TextStats {
        let jsonData: Data? = text.withCString { cText in
            let cJson = tessera_ios_text_stats_json(cText)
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
