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
    func testReplaceAllUsesRealEolsAndPreservesUntouchedMixedEols() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let fileURL = dir.appendingPathComponent("replace-mixed.txt")
        try Data("x\r\nkeep\nx\r\n".utf8).write(to: fileURL)

        let doc = TesseraBoundDocument(fileURL: fileURL)
        try doc.read(from: fileURL)
        doc.syncFromState()

        let crlfSearch = try TesseraCoreBridge.regexSearch(
            text: doc.model.text,
            pattern: #"keep\n"#,
            matchCase: true,
            dotMatchesNewline: false,
            eol: doc.model.eol,
            exceptions: doc.model.exceptions
        )
        XCTAssertEqual(crlfSearch.matches.count, 1)

        let startRevision = doc.model.revision
        let replaced = try TesseraCoreBridge.regexReplaceAll(
            text: doc.model.text,
            pattern: "x",
            replacement: "Y",
            matchCase: true,
            dotMatchesNewline: false,
            eol: doc.model.eol,
            exceptions: doc.model.exceptions
        )
        XCTAssertTrue(
            doc.applyReplaceAll(
                text: replaced.text,
                exceptions: replaced.exceptions,
                expectedRevision: startRevision
            )
        )

        let snapshot = try doc.contents(forType: "public.plain-text")
        try doc.writeContents(snapshot, andAttributes: nil, safelyTo: fileURL, for: .forOverwriting)
        XCTAssertEqual(try Data(contentsOf: fileURL), Data("Y\r\nkeep\nY\r\n".utf8))
    }

    @MainActor
    func testStaleReplaceAllRevisionIsRejected() throws {
        let doc = TesseraBoundDocument(fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("stale.txt"))
        doc.applyDecoded(DecodedDocument(
            text: "one two\n",
            encoding: "UTF-8",
            eol: "LF",
            exceptions: [],
            lossless: true
        ))
        let staleRevision = doc.model.revision
        XCTAssertTrue(doc.updateText("user edit happened\n"))
        XCTAssertFalse(
            doc.applyReplaceAll(
                text: "stale replace\n",
                exceptions: [],
                expectedRevision: staleRevision
            )
        )
        XCTAssertEqual(doc.model.text, "user edit happened\n")
    }

    @MainActor
    func testTrimTrailingPreservesMixedLineEndings() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let fileURL = dir.appendingPathComponent("trim-mixed.txt")
        try Data("a \r\nb\nc ".utf8).write(to: fileURL)

        let doc = TesseraBoundDocument(fileURL: fileURL)
        try doc.read(from: fileURL)
        doc.syncFromState()
        let rev = doc.model.revision

        let transformed = try TesseraCoreBridge.transformLines(
            text: doc.model.text,
            operation: "trim_trailing",
            eol: doc.model.eol,
            exceptions: doc.model.exceptions
        )
        XCTAssertTrue(
            doc.applyLineTransform(
                text: transformed.text,
                exceptions: transformed.exceptions,
                expectedRevision: rev
            )
        )

        let snapshot = try doc.contents(forType: "public.plain-text")
        try doc.writeContents(snapshot, andAttributes: nil, safelyTo: fileURL, for: .forOverwriting)
        XCTAssertEqual(try Data(contentsOf: fileURL), Data("a\r\nb\nc".utf8))
    }

    @MainActor
    func testMixedDocumentCanNormalizeToCurrentEolMode() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let fileURL = dir.appendingPathComponent("normalize.txt")
        try Data("one\r\ntwo\nthree\r".utf8).write(to: fileURL)

        let doc = TesseraBoundDocument(fileURL: fileURL)
        try doc.read(from: fileURL)
        doc.syncFromState()
        XCTAssertEqual(doc.model.eol, "CRLF")
        XCTAssertFalse(doc.model.exceptions.isEmpty)

        XCTAssertTrue(doc.normalizeLineEndings())
        XCTAssertTrue(doc.model.exceptions.isEmpty)
        let snapshot = try doc.contents(forType: "public.plain-text")
        try doc.writeContents(snapshot, andAttributes: nil, safelyTo: fileURL, for: .forOverwriting)
        XCTAssertEqual(try Data(contentsOf: fileURL), Data("one\r\ntwo\r\nthree\r\n".utf8))
    }

    @MainActor
    func testConvertToUtf8PreservesMixedLineEndings() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let fileURL = dir.appendingPathComponent("convert-mixed.txt")
        try Data("café\r\nplain\nend\r".utf8).write(to: fileURL)

        let doc = TesseraBoundDocument(fileURL: fileURL)
        try doc.read(from: fileURL)
        doc.syncFromState()
        XCTAssertTrue(doc.updateEncoding("Windows-1252"))
        XCTAssertTrue(doc.updateText("hello 😀\nplain\nend\n"))
        XCTAssertFalse(doc.model.exceptions.isEmpty)

        XCTAssertTrue(doc.convertToUtf8())
        let snapshot = try doc.contents(forType: "public.plain-text")
        try doc.writeContents(snapshot, andAttributes: nil, safelyTo: fileURL, for: .forOverwriting)
        XCTAssertEqual(try Data(contentsOf: fileURL), Data("hello 😀\r\nplain\nend\r".utf8))
    }

    @MainActor
    func testNormalizationOnlyUtf8EditMarksDirtyAndReconciles() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let fileURL = dir.appendingPathComponent("unicode.txt")
        let nfc = Data("\u{00E9}\r\ntail\n".utf8)
        try nfc.write(to: fileURL)

        let doc = TesseraBoundDocument(fileURL: fileURL)
        try doc.read(from: fileURL)
        doc.syncFromState()

        let nfdText = "e\u{0301}\ntail\n"
        XCTAssertTrue(doc.updateText(nfdText))
        let snapshot = try doc.contents(forType: "public.plain-text")
        try doc.writeContents(snapshot, andAttributes: nil, safelyTo: fileURL, for: .forOverwriting)
        XCTAssertEqual(try Data(contentsOf: fileURL), Data("e\u{0301}\r\ntail\n".utf8))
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

    @MainActor
    func testLossyEncodingAndExportCopyRefusedUntilConfirmed() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let fileURL = dir.appendingPathComponent("cp1252.txt")
        try Data("hello\n".utf8).write(to: fileURL)

        let doc = TesseraBoundDocument(fileURL: fileURL)
        try doc.read(from: fileURL)
        doc.syncFromState()
        XCTAssertTrue(doc.updateEncoding("Windows-1252"))
        XCTAssertTrue(doc.updateText("hello 😀\n"))

        let snapshot = try doc.contents(forType: "public.plain-text")
        XCTAssertThrowsError(
            try doc.writeContents(snapshot, andAttributes: nil, safelyTo: fileURL, for: .forOverwriting)
        ) { error in
            guard case TesseraCoreError.lossyEncoding = error else {
                XCTFail("Expected TesseraCoreError.lossyEncoding, got \(error)")
                return
            }
        }
        XCTAssertEqual(try Data(contentsOf: fileURL), Data("hello\n".utf8))

        let copyURL = dir.appendingPathComponent("copy.txt")
        XCTAssertThrowsError(
            try doc.exportCopy(to: copyURL, convertToUtf8: false, allowLossy: false)
        ) { error in
            guard case TesseraCoreError.lossyEncoding = error else {
                XCTFail("Expected TesseraCoreError.lossyEncoding on copy, got \(error)")
                return
            }
        }
        try doc.exportCopy(to: copyURL, convertToUtf8: true, allowLossy: false)
        XCTAssertEqual(try Data(contentsOf: copyURL), Data("hello 😀\n".utf8))

        doc.allowLossySaveOnce()
        try doc.writeContents(snapshot, andAttributes: nil, safelyTo: fileURL, for: .forOverwriting)
        XCTAssertEqual(try Data(contentsOf: fileURL), Data("hello ?\n".utf8))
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
        XCTAssertEqual(sorted.text, "alpha\nbeta\nzeta\n")

        let trimmed = try TesseraCoreBridge.transformLines(
            text: "one  \ntwo\t\n",
            operation: "trim_trailing"
        )
        XCTAssertEqual(trimmed.text, "one\ntwo\n")
    }

    @MainActor
    func testLossyDecodeRequiresExplicitConfirmAndPreservesOriginalOnCopy() throws {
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
        XCTAssertFalse(doc.convertToUtf8())
        XCTAssertTrue(doc.model.openedLossy)
        XCTAssertEqual(doc.model.text, "bad\u{FFFD}byte")
        XCTAssertThrowsError(try doc.contents(forType: "public.plain-text"))

        let copyURL = dir.appendingPathComponent("lossy-copy.txt")
        try doc.exportCopy(to: copyURL, convertToUtf8: true, allowLossy: false)
        XCTAssertEqual(try Data(contentsOf: copyURL), Data("bad\u{FFFD}byte".utf8))
        XCTAssertEqual(try Data(contentsOf: fileURL), Data("ok\n".utf8))

        doc.confirmLossyDecodeOverwriteToUtf8()
        XCTAssertTrue(doc.model.lossless)
        XCTAssertFalse(doc.model.openedLossy)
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
