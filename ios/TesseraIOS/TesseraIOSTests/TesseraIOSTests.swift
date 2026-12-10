import XCTest
@testable import TesseraIOS

final class TesseraIOSTests: XCTestCase {
    func testEncodeDecodeRoundTripUTF16CRLF() throws {
        let source = "alpha\nbeta\ngamma"
        let bytes = try TesseraCoreBridge.encode(
            text: source,
            encoding: "UTF-16 LE",
            eol: "CRLF"
        )
        let decoded = try TesseraCoreBridge.decode(data: bytes)
        XCTAssertEqual(decoded.text, source)
        XCTAssertEqual(decoded.encoding, "UTF-16 LE")
        XCTAssertEqual(decoded.eol, "CRLF")
        XCTAssertTrue(decoded.lossless)
    }

    func testEmbeddedNulAndMixedEolRoundTripWithoutTruncation() throws {
        let raw = Data([0xEF, 0xBB, 0xBF]) + Data("abc\0def\r\nghi\njkl\r".utf8)
        let decoded = try TesseraCoreBridge.decode(data: raw)
        XCTAssertEqual(decoded.text, "abc\0def\nghi\njkl\n")
        XCTAssertTrue(decoded.lossless)
        let reencoded = try TesseraCoreBridge.encode(
            text: decoded.text,
            encoding: decoded.encoding,
            eol: decoded.eol,
            exceptions: decoded.exceptions
        )
        XCTAssertEqual(reencoded, raw)
    }

    @MainActor
    func testMixedEolPreservedAcrossOrdinaryEdit() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let fileURL = dir.appendingPathComponent("mixed.txt")
        let initial = Data("alpha\r\nbeta\ngamma\rdelta".utf8)
        try initial.write(to: fileURL)

        let doc = TesseraBoundDocument(fileURL: fileURL)
        try doc.read(from: fileURL)
        doc.syncFromState()
        XCTAssertEqual(doc.model.eol, "CRLF")
        XCTAssertTrue(doc.updateText("alphaXYZ\nbeta\ngamma\ndelta"))

        let snapshot = try doc.contents(forType: "public.plain-text")
        try doc.writeContents(snapshot, andAttributes: nil, safelyTo: fileURL, for: .forOverwriting)

        let saved = try Data(contentsOf: fileURL)
        XCTAssertEqual(saved, Data("alphaXYZ\r\nbeta\ngamma\rdelta".utf8))
    }

    @MainActor
    func testSafeSaveBoundWriteDetectsExternalReplacement() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let fileURL = dir.appendingPathComponent("bound.txt")
        try Data("original\n".utf8).write(to: fileURL)

        let doc = TesseraBoundDocument(fileURL: fileURL)
        try doc.read(from: fileURL)
        doc.syncFromState()
        XCTAssertTrue(doc.updateText("first save\n"))
        let firstSnapshot = try doc.contents(forType: "public.plain-text")
        try doc.writeContents(firstSnapshot, andAttributes: nil, safelyTo: fileURL, for: .forOverwriting)
        XCTAssertEqual(try Data(contentsOf: fileURL), Data("first save\n".utf8))

        // Replace file with a different inode behind the document's back.
        let replacementURL = dir.appendingPathComponent("replacement.txt")
        try Data("external-writer\n".utf8).write(to: replacementURL)
        _ = try FileManager.default.replaceItemAt(fileURL, withItemAt: replacementURL)

        XCTAssertTrue(doc.updateText("second save should fail\n"))
        let secondSnapshot = try doc.contents(forType: "public.plain-text")
        XCTAssertThrowsError(
            try doc.writeContents(
                secondSnapshot,
                andAttributes: nil,
                safelyTo: fileURL,
                for: .forOverwriting
            )
        )
        XCTAssertEqual(try Data(contentsOf: fileURL), Data("external-writer\n".utf8))
    }

    func testReplaceAllZeroWidthLookaheadMatchesOnce() throws {
        let result = try TesseraCoreBridge.regexReplaceAll(
            text: "a",
            pattern: "(?=a)",
            replacement: "x",
            matchCase: true,
            dotMatchesNewline: false
        )
        XCTAssertFalse(result.truncated)
        XCTAssertEqual(result.count, 1)
        XCTAssertEqual(result.text, "xa")
    }

    func testBoostRegexSearchAndReplacePreserveEmbeddedNul() throws {
        let text = "item-10\0item-25\n"
        let search = try TesseraCoreBridge.regexSearch(
            text: text,
            pattern: #"item-(\d+)"#,
            matchCase: true,
            dotMatchesNewline: false
        )
        XCTAssertFalse(search.truncated)
        XCTAssertEqual(search.matches.count, 2)
        XCTAssertEqual(search.matches[0].utf16Start, 0)
        XCTAssertEqual(search.matches[0].utf16End, 7)

        let replaced = try TesseraCoreBridge.regexReplaceAll(
            text: text,
            pattern: #"item-(\d+)"#,
            replacement: #"#$1"#,
            matchCase: true,
            dotMatchesNewline: false
        )
        XCTAssertFalse(replaced.truncated)
        XCTAssertEqual(replaced.count, 2)
        XCTAssertEqual(replaced.text, "#10\0#25\n")
    }

    func testLineOperationsMatchNotepadParity() throws {
        let sorted = try TesseraCoreBridge.transformLines(
            text: "zeta\nalpha\nbeta\n",
            operation: "sort_asc"
        )
        XCTAssertEqual(sorted, "alpha\nbeta\nzeta\n")

        let trimmed = try TesseraCoreBridge.transformLines(
            text: "one  \ntwo\t\n",
            operation: "trim_trailing"
        )
        XCTAssertEqual(trimmed, "one\ntwo\n")
    }

    @MainActor
    func testLossyDecodeBlocksMutationsAndOverwrite() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let fileURL = dir.appendingPathComponent("lossy.txt")
        try Data("ok\n".utf8).write(to: fileURL)

        let doc = TesseraBoundDocument(fileURL: fileURL)
        doc.applyDecoded(DecodedDocument(
            text: "bad\u{FFFD}byte",
            encoding: "Windows-1252",
            eol: "LF",
            exceptions: [],
            lossless: false
        ))

        XCTAssertFalse(doc.updateText("mutated"))
        XCTAssertFalse(doc.updateEncoding("UTF-8 BOM"))
        XCTAssertFalse(doc.updateEol("CRLF"))
        XCTAssertEqual(doc.model.text, "bad\u{FFFD}byte")
        XCTAssertThrowsError(try doc.contents(forType: "public.plain-text"))

        doc.convertToUtf8()
        XCTAssertTrue(doc.model.lossless)
        XCTAssertEqual(doc.model.encoding, "UTF-8")
        XCTAssertTrue(doc.updateText("clean utf8\n"))
        let snapshot = try doc.contents(forType: "public.plain-text")
        try doc.writeContents(snapshot, andAttributes: nil, safelyTo: fileURL, for: .forOverwriting)
        XCTAssertEqual(try Data(contentsOf: fileURL), Data("clean utf8\n".utf8))
    }

    func testFormatPickerIncludesDetectedCodePage() {
        XCTAssertTrue(TesseraCoreBridge.supportedEncodings.contains("Windows-1252"))
        XCTAssertTrue(TesseraCoreBridge.supportedEncodings.contains("UTF-16 LE No BOM"))
        XCTAssertTrue(TesseraCoreBridge.supportedEncodings.contains("UTF-16 BE No BOM"))
        let custom = TesseraCoreBridge.formatPickerEncodings(including: "cp932")
        XCTAssertTrue(custom.contains("cp932"))
        XCTAssertEqual(
            TesseraCoreBridge.formatPickerEncodings(including: "Windows-1252").count,
            TesseraCoreBridge.supportedEncodings.count
        )
    }
}
